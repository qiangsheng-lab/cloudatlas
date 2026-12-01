//! Publish immutable deployment requirements and compare against active direct CI bindings.
use super::scoped_read;
use crate::middleware::rbac::{require_permission, Permission};
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::extract::{Extension, Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Row};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
struct Rule {
    id: Uuid,
    ci_type_id: Uuid,
    ci_type_name: String,
    ci_type_display: String,
    role: Option<String>,
    is_required: bool,
    min_count: i32,
    max_count: Option<i32>,
    default_meta: Value,
}
#[derive(Clone, Deserialize, Serialize)]
struct Binding {
    binding_id: Uuid,
    ci_id: Uuid,
    name: String,
    ci_type_id: Uuid,
    role: Option<String>,
}

fn missing() -> AppError {
    AppError::NotFound("Template revision or deployment not found in this environment".into())
}
pub(super) async fn writer(db: &sqlx::PgPool, org: Uuid, user: Uuid) -> AppResult<()> {
    require_permission(db, user, org, Permission::ManageCmdb).await?;
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM cmdb_business_readers WHERE organization_id=$1 AND user_id=$2)")
        .bind(org).bind(user).fetch_one(db).await? {
        return Err(AppError::Forbidden("Environment-wide template management permission required".into()));
    }
    Ok(())
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/service-templates/{id}/revisions",params(
 ("org_id"=Uuid,Path,description="Environment"),("id"=Uuid,Path,description="Service template")),
 responses((status=200,description="Published revisions, latest first")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn list(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, template)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&state.db, org, claims.user_id()?).await?;
    let rows:Option<Value>=sqlx::query_scalar("SELECT (SELECT COALESCE(jsonb_agg(to_jsonb(r)-'snapshot' ORDER BY revision DESC),'[]') FROM service_template_revisions r
        WHERE r.organization_id=$1 AND r.template_id=$2) FROM service_templates WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL")
        .bind(org).bind(template).fetch_optional(&mut *tx).await?;
    let rows = rows.ok_or_else(missing)?;
    tx.commit().await?;
    let can_manage = match writer(&state.db, org, claims.user_id()?).await {
        Ok(()) => true,
        Err(AppError::Forbidden(_)) => false,
        Err(error) => return Err(error),
    };
    Ok(Json(json!({"data":rows,"can_manage":can_manage})))
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/service-templates/{id}/revisions",params(
 ("org_id"=Uuid,Path,description="Environment"),("id"=Uuid,Path,description="Service template")),
 responses((status=200,description="New revision or identical current publication")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn publish(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, template)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let user = claims.user_id()?;
    writer(&state.db, org, user).await?;
    let mut tx = state.db.begin().await?;
    let header:Value=sqlx::query_scalar("SELECT jsonb_build_object('name',name,'display_name',display_name,'description',description,'service_type',service_type,'tags',tags)
        FROM service_templates WHERE id=$2 AND organization_id=$1 AND deleted_at IS NULL AND is_active FOR UPDATE")
        .bind(org).bind(template).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    let sqlx::types::Json(items):sqlx::types::Json<Vec<Rule>>=sqlx::query_scalar("SELECT COALESCE(jsonb_agg(to_jsonb(i) ORDER BY i.sort_order,i.id),'[]')
        FROM (SELECT i.*,coalesce(t.name,'') AS ci_type_name,coalesce(t.display_name,'') AS ci_type_display FROM service_template_items i
         LEFT JOIN ci_types t ON t.id=i.ci_type_id AND t.deleted_at IS NULL AND (t.organization_id IS NULL OR t.organization_id=$1)
         WHERE i.template_id=$2) i").bind(org).bind(template).fetch_one(&mut *tx).await?;
    let mut keys = HashSet::new();
    if items.iter().any(|x| {
        x.ci_type_name.is_empty()
            || x.min_count < 0
            || x.max_count
                .is_some_and(|max| max < x.min_count.max(i32::from(x.is_required)))
            || !keys.insert((x.ci_type_id, x.role.clone()))
    }) {
        return Err(AppError::Validation(
            "Template items must have unique type/role combinations and valid counts".into(),
        ));
    }
    let mut snapshot = json!({"template":header,"items":items});
    let processes: Value = sqlx::query_scalar(
        "SELECT process_definitions FROM service_templates WHERE organization_id=$1 AND id=$2",
    )
    .bind(org)
    .bind(template)
    .fetch_one(&mut *tx)
    .await?;
    if processes != json!([]) {
        snapshot["processes"] = processes;
    }
    let last=sqlx::query("SELECT id,revision,snapshot FROM service_template_revisions WHERE template_id=$1 AND organization_id=$2 ORDER BY revision DESC LIMIT 1")
        .bind(template).bind(org).fetch_optional(&mut *tx).await?;
    if let Some(r) = last
        .as_ref()
        .filter(|r| r.get::<Value, _>("snapshot") == snapshot)
    {
        return Ok(Json(
            json!({"data":{"id":r.get::<Uuid,_>("id"),"revision":r.get::<i32,_>("revision"),"created":false}}),
        ));
    }
    let version = last.map(|r| r.get::<i32, _>("revision")).unwrap_or(0) + 1;
    let id:Uuid=sqlx::query_scalar("INSERT INTO service_template_revisions(organization_id,template_id,revision,snapshot,published_by)
        VALUES ($1,$2,$3,$4,$5) RETURNING id").bind(org).bind(template).bind(version).bind(snapshot).bind(user).fetch_one(&mut *tx).await?;
    sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes)
        VALUES($1,$2,'publish','user','service_template',$3,$4,$5)").bind(org).bind(user).bind(template.to_string())
        .bind(header["name"].as_str()).bind(json!({"revision_id":id,"revision":version})).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(
        json!({"data":{"id":id,"revision":version,"created":true}}),
    ))
}

pub(super) struct Comparison {
    items: Vec<Rule>,
    bindings: Vec<Binding>,
    pin: Option<Uuid>,
    fingerprint: String,
    deployment: String,
    revision: i32,
}
impl Comparison {
    fn min(item: &Rule, n: i32) -> i32 {
        if item.is_required {
            item.min_count.max(1)
        } else if n > 0 {
            item.min_count
        } else {
            0
        }
    }
    fn matches(rule: &Rule, ci: &Binding) -> bool {
        rule.ci_type_id == ci.ci_type_id && rule.role == ci.role
    }
    pub(super) fn report(&self) -> Value {
        let items:Vec<_>=self.items.iter().map(|r|{
            let matched:Vec<_>=self.bindings.iter().filter(|b|Self::matches(r,b)).collect();
            let count=matched.len() as i32;
            json!({"item":r,"count":count,"bindings":matched,"missing":(Self::min(r,count)-count).max(0),
                "excess":r.max_count.map_or(0, |n|(count-n).max(0))})
        }).collect();
        let extra: Vec<_> = self
            .bindings
            .iter()
            .filter(|b| !self.items.iter().any(|i| Self::matches(i, b)))
            .collect();
        json!({"deployment":self.deployment,"revision":self.revision,"current_revision":self.pin,"items":items,
            "additional_bindings":extra,"fingerprint":self.fingerprint})
    }
}

/// A deployment requested by a cluster has no bindings until an operator binds real CIs.
pub(super) async fn proposed(
    conn: &mut PgConnection,
    org: Uuid,
    revision: Uuid,
    deployment: Uuid,
    name: &str,
) -> AppResult<Value> {
    let (number,sqlx::types::Json(items)):(i32,sqlx::types::Json<Vec<Rule>>)=sqlx::query_as("SELECT revision,snapshot->'items' FROM service_template_revisions WHERE organization_id=$1 AND id=$2")
 .bind(org).bind(revision).fetch_optional(conn).await?.ok_or_else(missing)?;
    let fingerprint = hex::encode(Sha256::digest(
        json!([org, deployment, revision, name])
            .to_string()
            .as_bytes(),
    ));
    Ok(Comparison {
        items,
        bindings: Vec::new(),
        pin: None,
        fingerprint,
        deployment: name.to_owned(),
        revision: number,
    }
    .report())
}

pub(super) async fn compare(
    conn: &mut PgConnection,
    org: Uuid,
    template: Uuid,
    revision: Uuid,
    deployment: Uuid,
) -> AppResult<Comparison> {
    let row=sqlx::query("SELECT r.revision,r.snapshot->'items' items,coalesce(nullif(d.display_name,''),d.name) AS deployment, pin.revision_id AS pin
        FROM service_template_revisions r JOIN service_templates t ON t.id=r.template_id AND t.organization_id=r.organization_id AND t.deleted_at IS NULL
        JOIN services d ON d.organization_id=r.organization_id AND d.id=$4 AND d.deleted_at IS NULL
        LEFT JOIN service_deployment_revisions pin ON pin.deployment_id=d.id AND pin.organization_id=d.organization_id
        WHERE r.organization_id=$1 AND r.template_id=$2 AND r.id=$3")
        .bind(org).bind(template).bind(revision).bind(deployment).fetch_optional(&mut *conn).await?.ok_or_else(missing)?;
    let items = row.get::<sqlx::types::Json<Vec<Rule>>, _>("items").0;
    let pin = row.get::<Option<Uuid>, _>("pin");
    let sqlx::types::Json(bindings):sqlx::types::Json<Vec<Binding>>=sqlx::query_scalar("SELECT coalesce(jsonb_agg(to_jsonb(b) ORDER BY b.binding_id),'[]')
       FROM (SELECT sc.id binding_id,sc.ci_id,sc.role,c.ci_type_id,coalesce(nullif(c.display_name,''),c.name) name FROM service_cis sc
        JOIN cis c ON c.id=sc.ci_id AND c.organization_id=$1 AND c.deleted_at IS NULL WHERE sc.service_id=$2) b")
        .bind(org).bind(deployment).fetch_one(conn).await?;
    let fingerprint = hex::encode(Sha256::digest(
        json!([org, deployment, revision, pin, bindings])
            .to_string()
            .as_bytes(),
    ));
    Ok(Comparison {
        items,
        bindings,
        pin,
        fingerprint,
        deployment: row.get("deployment"),
        revision: row.get("revision"),
    })
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/service-templates/{id}/revisions/{revision}/deployments/{deployment}/diff",params(
 ("org_id"=Uuid,Path,description="Environment"),("id"=Uuid,Path,description="Template"),("revision"=Uuid,Path,description="Published revision"),("deployment"=Uuid,Path,description="Environment deployment")),
 responses((status=200,description="Requirements versus directly bound CIs")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn diff(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, template, rev, dep)): Path<(Uuid, Uuid, Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&state.db, org, claims.user_id()?).await?;
    let mut report = compare(&mut tx, org, template, rev, dep).await?.report();
    report["operation_id"] = json!(Uuid::new_v4());
    Ok(Json(json!({"data":report})))
}

#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct SelectedCi {
    item_id: Uuid,
    ci_id: Uuid,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Apply {
    operation_id: Uuid,
    fingerprint: String,
    #[serde(default)]
    bindings: Vec<SelectedCi>,
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/service-templates/{id}/revisions/{revision}/deployments/{deployment}/apply",params(
 ("org_id"=Uuid,Path,description="Environment"),("id"=Uuid,Path,description="Template"),("revision"=Uuid,Path,description="Published revision"),("deployment"=Uuid,Path,description="Environment deployment")),
 request_body=Apply,responses((status=200,description="Requirements satisfied, revision pinned; safely replayable"),(status=409,description="Bindings changed or requirements unsatisfied")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn apply(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, template, rev, dep)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    Json(body): Json<Apply>,
) -> AppResult<Json<Value>> {
    let user = claims.user_id()?;
    writer(&state.db, org, user).await?;
    if body.bindings.len() > 200 {
        return Err(AppError::Validation("Select at most 200 CIs".into()));
    }
    let mut tx = state.db.begin().await?;
    let request = json!([template, rev, dep, &body]);
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("template/{org}/{}", body.operation_id))
        .execute(&mut *tx)
        .await?;
    if let Some(row)=sqlx::query("SELECT actor,request,response FROM service_template_applications WHERE organization_id=$1 AND operation_id=$2")
      .bind(org).bind(body.operation_id).fetch_optional(&mut *tx).await? {
        if row.get::<Uuid,_>("actor")!=user || row.get::<Value,_>("request")!=request{return Err(AppError::Conflict("Operation ID already used".into()))}
        return Ok(Json(json!({"data":row.get::<Value,_>("response")})))
    }
    sqlx::query("SELECT id FROM service_templates WHERE id=$1 AND organization_id=$2 AND deleted_at IS NULL AND is_active FOR SHARE")
        .bind(template).bind(org).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    sqlx::query("SELECT id FROM services WHERE id=$1 AND organization_id=$2 AND deleted_at IS NULL FOR UPDATE")
        .bind(dep).bind(org).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    sqlx::query(
        "SELECT sc.id FROM service_cis sc JOIN cis c ON c.id=sc.ci_id WHERE sc.service_id=$1
        AND c.organization_id=$2 ORDER BY c.id FOR UPDATE OF sc FOR SHARE OF c",
    )
    .bind(dep)
    .bind(org)
    .fetch_all(&mut *tx)
    .await?;
    let current = compare(&mut tx, org, template, rev, dep).await?;
    if current.fingerprint != body.fingerprint {
        return Err(AppError::Conflict(
            "Deployment bindings changed; refresh the comparison".into(),
        ));
    }
    let mut chosen = HashSet::new();
    for choice in &body.bindings {
        let item = current
            .items
            .iter()
            .find(|i| i.id == choice.item_id)
            .ok_or_else(|| AppError::Validation("Unknown revision item".into()))?;
        if !chosen.insert(choice.ci_id) || current.bindings.iter().any(|b| b.ci_id == choice.ci_id)
        {
            return Err(AppError::Validation(
                "Choose distinct, currently unbound CIs".into(),
            ));
        }
        let found=sqlx::query("SELECT id FROM cis WHERE id=$1 AND organization_id=$2 AND ci_type_id=$3 AND deleted_at IS NULL FOR SHARE")
            .bind(choice.ci_id).bind(org).bind(item.ci_type_id).fetch_optional(&mut *tx).await?;
        if found.is_none() {
            return Err(AppError::Validation(
                "Selected CI is unavailable or has a different type".into(),
            ));
        }
        sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES ($1,$2,$3)")
            .bind(dep)
            .bind(choice.ci_id)
            .bind(&item.role)
            .execute(&mut *tx)
            .await?;
    }
    let after = compare(&mut tx, org, template, rev, dep).await?;
    for item in &after.items {
        let count = after
            .bindings
            .iter()
            .filter(|b| Comparison::matches(item, b))
            .count() as i32;
        if count < Comparison::min(item, count) || item.max_count.is_some_and(|max| count > max) {
            return Err(AppError::ConflictWithDetails(
                "Deployment does not meet the revision's CI counts".into(),
                after.report(),
            ));
        }
    }
    let changed = current.pin != Some(rev) || !body.bindings.is_empty();
    if changed {
        sqlx::query("INSERT INTO service_deployment_revisions(organization_id,deployment_id,revision_id,applied_by)
            VALUES($1,$2,$3,$4) ON CONFLICT(deployment_id) DO UPDATE SET revision_id=excluded.revision_id,
            applied_by=excluded.applied_by,applied_at=now()").bind(org).bind(dep).bind(rev).bind(user).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes)
            VALUES($1,$2,'apply','user','service',$3,$4,$5)").bind(org).bind(user).bind(dep.to_string())
        .bind(&current.deployment).bind(json!({"operation_id":body.operation_id,"template_id":template,"previous_revision":current.pin,"revision_id":rev,"bindings":body.bindings,"deployment_id":dep})).execute(&mut *tx).await?;
    }
    let response = json!({"deployment_id":dep,"revision_id":rev,"added":body.bindings.len(),"changed":changed});
    sqlx::query("INSERT INTO service_template_applications VALUES($1,$2,$3,$4,$5,now())")
        .bind(org)
        .bind(body.operation_id)
        .bind(user)
        .bind(request)
        .bind(&response)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":response})))
}
