use super::*;
use crate::{
    middleware::rbac::{require_permission, Permission},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};
use axum::{
    extract::{Extension, Path, Query, State},
    Json,
};
use serde::Deserialize;
use sqlx::Row;

async fn authorize(db: &PgPool, claims: &Claims, org: Uuid) -> AppResult<Uuid> {
    let actor = claims.user_id()?;
    require_permission(db, actor, org, Permission::ManageCmdb).await?;
    Ok(actor)
}
#[derive(Deserialize)]
pub struct ReviewQuery {
    status: Option<String>,
    #[serde(flatten)]
    page: PageQuery,
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/reconciliation",responses((status=200,description="Source identity review queue and decisions")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn list_reviews(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<ReviewQuery>,
) -> AppResult<Json<Value>> {
    authorize(&state.db, &claims, org).await?;
    let status = q.status.as_deref().unwrap_or("pending");
    if !matches!(status, "all" | "pending" | "resolved") {
        return Err(invalid("Invalid review status"));
    }
    let page = q.page.resolve(20, 100);
    let (total, data): (i64, Value) = sqlx::query_as(include_str!("reviews.sql"))
        .bind(org)
        .bind(status)
        .bind(page.limit)
        .bind(page.offset)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(
        json!({"data":data,"meta":page_meta_json(total,&page)}),
    ))
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct Decision {
    version: i64,
    action: String,
    ci_id: Option<Uuid>,
    reason: String,
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/reconciliation/{id}/decision",request_body=Decision,responses((status=200,description="Reviewed source binding"),(status=409,description="Review or candidate changed")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn decide(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<Decision>,
) -> AppResult<Json<Value>> {
    let actor = authorize(&state.db, &claims, org).await?;
    let reason = b.reason.trim();
    if reason.is_empty()
        || reason.len() > 2000
        || !matches!(b.action.as_str(), "link" | "create" | "ignore")
        || (b.action == "link") != b.ci_id.is_some()
    {
        return Err(invalid("Provide a valid decision, target and reason"));
    }
    let mut tx = state.db.begin().await?;
    let (model,source,external_id):(Uuid,String,String)=sqlx::query_as("SELECT ci_type_id,source,external_id FROM ci_source_records WHERE id=$1 AND organization_id=$2")
        .bind(id).bind(org).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::NotFound("Review not found".into()))?;
    lock_model(&mut tx, org, model).await?;
    let old = sqlx::query_as::<_, Record>(RECORD)
        .bind(org)
        .bind(model)
        .bind(&source)
        .bind(&external_id)
        .fetch_one(&mut *tx)
        .await?;
    if old.state != "pending" {
        if b.version.checked_add(1) == Some(old.version)
            && old.decision.as_deref() == Some(b.action.as_str())
            && old.decided_by == Some(actor)
            && old.decision_reason.as_deref() == Some(reason)
            && (b.action != "link" || b.ci_id == old.ci_id)
        {
            return Ok(Json(
                json!({"data":{"id":id,"ci_id":old.ci_id,"version":old.version,"status":"resolved"}}),
            ));
        }
        return Err(conflict("This review has already been resolved"));
    }
    if old.version != b.version {
        return Err(conflict("The observation changed; refresh the review"));
    }
    let item = SourceObject {
        org,
        model,
        source,
        external_id,
        observed: serde_json::from_value(old.observation.clone())
            .map_err(|e| AppError::Internal(e.into()))?,
    };
    let current = identify(&mut tx, &item, Some(&old)).await?;
    if old.candidates != current.ids {
        // Persist the new candidate version before returning a conflict; the next
        // list request must show what the reviewer is being asked to approve.
        let pending = Outcome {
            status: "pending",
            ci_id: old.ci_id,
            review_id: Some(id),
            reason: Some(current.reason.unwrap_or("review_required")),
        };
        save_record(
            &mut tx,
            &item,
            Some(&old),
            &pending,
            &current.ids,
            None,
            None,
        )
        .await?;
        tx.commit().await?;
        return Err(conflict("The candidates changed; refresh the review"));
    }
    let out = match b.action.as_str() {
        "ignore" => Outcome {
            status: "ignored",
            ci_id: None,
            reason: None,
            review_id: None,
        },
        "link" if b.ci_id.is_some_and(|v| current.ids.contains(&v)) => {
            apply(&mut tx, &item, b.ci_id, Some(actor), false).await?
        }
        "link" => return Err(conflict("Select a current candidate")),
        _ if current.strong && !current.ids.is_empty() || item.observed.ci_id.is_some() => {
            return Err(conflict("A stable identity already matches a CI"))
        }
        _ => apply(&mut tx, &item, None, Some(actor), false).await?,
    };
    save_record(
        &mut tx,
        &item,
        Some(&old),
        &out,
        &[],
        Some((&b.action, reason)),
        Some(actor),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"data":{"id":id,"version":old.version+1,"ci_id":out.ci_id,"status":"resolved"}}),
    ))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct Authorities {
    fields: Value,
    expected_fields: Option<Value>,
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/ci-types/{type_id}/field-authorities",responses((status=200,description="Per-attribute import authority")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn get_authorities(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, model)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    authorize(&state.db, &claims, org).await?;
    let fields:Value=sqlx::query_scalar("SELECT coalesce(p.fields,'{}') FROM ci_types t LEFT JOIN ci_field_authorities p ON p.ci_type_id=t.id AND p.organization_id=$1
      WHERE t.id=$2 AND (t.organization_id=$1 OR t.organization_id IS NULL) AND t.deleted_at IS NULL")
        .bind(org).bind(model).fetch_optional(&state.db).await?.ok_or_else(||AppError::NotFound("CI type not found".into()))?;
    Ok(Json(json!({"data":{"fields":fields}})))
}

#[utoipa::path(put,path="/api/v1/orgs/{org_id}/ci-types/{type_id}/field-authorities",request_body=Authorities,responses((status=200,description="Update authoritative sources")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn set_authorities(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, model)): Path<(Uuid, Uuid)>,
    Json(b): Json<Authorities>,
) -> AppResult<Json<Value>> {
    let actor = authorize(&state.db, &claims, org).await?;
    let fields = b
        .fields
        .as_object()
        .ok_or_else(|| invalid("fields must be an object"))?;
    if fields.len() > 256 {
        return Err(invalid("Too many field authority rules"));
    }
    let mut tx = state.db.begin().await?;
    lock_model(&mut tx, org, model).await?;
    for (key, value) in fields {
        if !matches!(key.as_str(), "$name" | "$display_name" | "$cloud_region")
            && (key.is_empty()
                || key.chars().count() > 100
                || key.chars().any(char::is_control)
                || key.starts_with('$'))
        {
            return Err(invalid("Invalid field name"));
        }
        let v = value
            .as_str()
            .ok_or_else(|| invalid("Invalid field authority"))?;
        if v == "manual" || v.strip_prefix("csv:").is_some_and(valid_source_name) {
            continue;
        }
        let source = v
            .strip_prefix("external:")
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| invalid("Invalid field authority"))?;
        let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM external_cmdb_configs WHERE id=$1 AND organization_id=$2 AND ci_type_id=$3)")
            .bind(source).bind(org).bind(model).fetch_one(&mut *tx).await?;
        if !exists || v != format!("external:{source}") {
            return Err(invalid("Unknown external source for this CI type"));
        }
    }
    let before:Value=sqlx::query_scalar("SELECT coalesce((SELECT fields FROM ci_field_authorities WHERE organization_id=$1 AND ci_type_id=$2),'{}')")
        .bind(org).bind(model).fetch_one(&mut *tx).await?;
    if b.expected_fields.as_ref().is_some_and(|old| old != &before) {
        return Err(conflict("Field authorities have changed"));
    }
    if before != b.fields {
        sqlx::query("INSERT INTO ci_field_authorities(organization_id,ci_type_id,fields) VALUES($1,$2,$3) ON CONFLICT(organization_id,ci_type_id) DO UPDATE SET fields=excluded.fields")
            .bind(org).bind(model).bind(&b.fields).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,field_changes)
            VALUES($1,$2,'update','user','ci_type',$3,$4)").bind(org).bind(actor).bind(model.to_string()).bind(json!({"field_authorities":{"before":before,"after":b.fields}})).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"data":{"fields":b.fields}})))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cis/{ci_id}/source-evidence",responses((status=200,description="Source observations, field authority and decision history")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn evidence(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, ci)): Path<(Uuid, Uuid)>,
    Query(q): Query<PageQuery>,
) -> AppResult<Json<Value>> {
    authorize(&state.db, &claims, org).await?;
    let page = q.resolve(20, 100);
    let row=sqlx::query("SELECT coalesce((SELECT jsonb_agg(jsonb_build_object('source',source,'external_id',external_id,'observation',observation,'observed_at',observed_at)
        ORDER BY source,external_id) FROM ci_source_records WHERE ci_id=$1 AND organization_id=$2),'[]') AS data,
        coalesce((SELECT jsonb_agg(to_jsonb(f)-'ci_id' ORDER BY field) FROM ci_field_provenance f WHERE ci_id=$1),'[]') AS fields,
        coalesce((SELECT jsonb_agg(to_jsonb(h) ORDER BY h.id DESC) FROM (SELECT s.source,s.external_id,h.id,h.observation,h.action,h.actor,h.reason,h.created_at FROM ci_source_history h
           JOIN ci_source_records s ON s.id=h.record_id WHERE (h.ci_id=$1 OR (h.ci_id IS NULL AND s.ci_id=$1)) AND s.organization_id=$2 ORDER BY h.id DESC LIMIT $3 OFFSET $4) h),'[]') AS history,
        (SELECT count(*) FROM ci_source_history h JOIN ci_source_records s ON s.id=h.record_id WHERE (h.ci_id=$1 OR (h.ci_id IS NULL AND s.ci_id=$1)) AND s.organization_id=$2) AS total
        FROM cis WHERE id=$1 AND organization_id=$2 AND deleted_at IS NULL")
        .bind(ci).bind(org).bind(page.limit).bind(page.offset).fetch_optional(&state.db).await?.ok_or_else(||AppError::NotFound("CI not found".into()))?;
    Ok(Json(
        json!({"data":row.get::<Value,_>("data"),"fields":row.get::<Value,_>("fields"),"history":row.get::<Value,_>("history"),"meta":page_meta_json(row.get("total"),&page)}),
    ))
}
