//! Operational host placement and deployment/template-scoped attribute application.
use super::{scoped_read::ensure_whole_environment, validation};
use crate::{
    error::{AppError, AppResult},
    middleware::rbac::{require_permission, Permission},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};
use axum::{
    extract::{Extension, Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgConnection;
use uuid::Uuid;
mod moves;
pub use moves::*;

const CONTEXT: &str = include_str!("host_pool/context.sql");
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/orgs/{org_id}/cmdb/host-pool", get(inventory))
        .route(
            "/api/v1/orgs/{org_id}/cmdb/host-pool/directories",
            post(put_directory),
        )
        .route(
            "/api/v1/orgs/{org_id}/cmdb/host-pool/directories/{id}",
            axum::routing::delete(delete_directory),
        )
        .route("/api/v1/orgs/{org_id}/cmdb/host-pool/rules", post(put_rule))
        .route(
            "/api/v1/orgs/{org_id}/cmdb/host-pool/rules/{id}",
            axum::routing::delete(delete_rule),
        )
        .route(
            "/api/v1/orgs/{org_id}/cmdb/host-pool/preview",
            post(preview),
        )
        .route("/api/v1/orgs/{org_id}/cmdb/host-pool/apply", post(apply))
}
async fn write_access(s: &AppState, org: Uuid, actor: Uuid) -> AppResult<()> {
    ensure_whole_environment(&s.db, actor, org).await?;
    require_permission(&s.db, actor, org, Permission::ManageCmdb).await
}
struct AuditTarget<'a> {
    kind: &'a str,
    id: Uuid,
    ci: Option<Uuid>,
    name: &'a str,
}
async fn audit(
    db: &mut PgConnection,
    org: Uuid,
    actor: Uuid,
    target: AuditTarget<'_>,
    action: &str,
    details: Value,
) -> AppResult<()> {
    sqlx::query("INSERT INTO ci_audit_logs(ci_id,organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes)
        VALUES($1,$2,$3,$4,'user',$5,$6,$7,$8)")
        .bind(target.ci)
        .bind(org)
        .bind(actor)
        .bind(action)
        .bind(target.kind)
        .bind(target.id.to_string())
        .bind(target.name)
        .bind(details)
        .execute(db)
        .await?;
    Ok(())
}
fn problem(message: &str) -> AppError {
    AppError::Validation(message.into())
}
fn missing() -> AppError {
    AppError::NotFound("Host-pool record unavailable in this environment".into())
}
fn sql_conflict(err: sqlx::Error) -> AppError {
    if err
        .as_database_error()
        .is_some_and(|e| e.is_unique_violation() || e.is_foreign_key_violation())
    {
        AppError::Conflict("Record is in use or already exists".into())
    } else {
        err.into()
    }
}
#[derive(Deserialize)]
pub struct InventoryQuery {
    stage: Option<String>,
    directory: Option<Uuid>,
    business: Option<Uuid>,
    deployment: Option<Uuid>,
    ci_type_id: Option<Uuid>,
    template: Option<Uuid>,
    search: Option<String>,
    #[serde(flatten)]
    page: PageQuery,
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/host-pool",params(("org_id"=Uuid,Path,description="Environment"),("stage"=Option<String>,Query,description="public, idle, deployed or legacy"),("directory"=Option<Uuid>,Query,description="Public directory"),("business"=Option<Uuid>,Query,description="Business idle pool"),("deployment"=Option<Uuid>,Query,description="Placed or explicitly bound deployment"),("ci_type_id"=Option<Uuid>,Query,description="Host model"),("template"=Option<Uuid>,Query,description="Currently active template at the deployment"),("search"=Option<String>,Query,description="Host name or resource ID"),("page"=Option<i64>,Query,description="Page number"),("per_page"=Option<i64>,Query,description="Page size")),tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Environment host-pool directories, placements, rules and available destinations")))]
pub async fn inventory(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    ensure_whole_environment(&s.db, actor, org).await?;
    let writable = match require_permission(&s.db, actor, org, Permission::ManageCmdb).await {
        Ok(()) => true,
        Err(AppError::Forbidden(_)) => false,
        Err(e) => return Err(e),
    };
    let b = q.page.resolve(30, 200);
    if q.stage
        .as_deref()
        .is_some_and(|v| !["public", "idle", "deployed", "legacy"].contains(&v))
    {
        return Err(problem("Unknown pool stage"));
    }
    let sql=format!("{CONTEXT}, matches AS (SELECT id,name,ci_type_id,stage,directory_id,business_id,deployment_id,cloud_resource_id,version FROM hosts h WHERE
       ($2::text IS NULL OR stage=$2) AND ($3::uuid IS NULL OR directory_id=$3) AND ($4::uuid IS NULL OR business_id=$4) AND ($5::uuid IS NULL OR deployment_id=$5 OR EXISTS (SELECT 1 FROM service_cis b JOIN modules m ON m.id=b.service_id WHERE m.id=$5 AND b.ci_id=h.id))
       AND ($9::uuid IS NULL OR h.ci_type_id=$9)
       AND ($10::uuid IS NULL OR EXISTS(SELECT FROM modules m WHERE m.template_id=$10 AND
           (m.id=h.deployment_id OR EXISTS(SELECT FROM service_cis b WHERE b.ci_id=h.id AND b.service_id=m.id))))
       AND ($6::text='' OR strpos(lower(name),lower($6))>0 OR strpos(lower(cloud_resource_id),lower($6))>0 OR id::text=$6)),
       page AS (SELECT * FROM matches ORDER BY lower(name),id LIMIT $7 OFFSET $8)
      SELECT (SELECT count(*) FROM matches),jsonb_build_object(
       'items',coalesce((SELECT jsonb_agg(to_jsonb(p) ORDER BY lower(name),id) FROM page p),'[]'),
       'stages',coalesce((SELECT jsonb_object_agg(stage,n) FROM (SELECT stage,count(*) n FROM hosts GROUP BY stage) g),'{{}}'),
       'directories',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY lower(name),id) FROM cmdb_host_directories WHERE organization_id=$1),'[]'),
       'businesses',coalesce((SELECT jsonb_agg(to_jsonb(x) ORDER BY lower(name),id) FROM biz x),'[]'),
       'deployments',coalesce((SELECT jsonb_agg(to_jsonb(x) ORDER BY lower(name),id) FROM modules x WHERE business_id IS NOT NULL),'[]'),
       'templates',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY lower(name),id) FROM service_templates WHERE organization_id=$1 AND deleted_at IS NULL),'[]'),
       'host_types',coalesce((SELECT jsonb_agg(to_jsonb(x) ORDER BY name,id) FROM host_types x),'[]'),
       'rules',coalesce((SELECT jsonb_agg(to_jsonb(r)-'organization_id' ORDER BY id) FROM cmdb_host_attribute_rules r WHERE r.organization_id=$1),'[]'))");
    let (count, mut data): (i64, Value) = sqlx::query_as(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(q.stage)
        .bind(q.directory)
        .bind(q.business)
        .bind(q.deployment)
        .bind(q.search.as_deref().unwrap_or("").trim())
        .bind(b.limit)
        .bind(b.offset)
        .bind(q.ci_type_id)
        .bind(q.template)
        .fetch_one(&s.db)
        .await?;
    data["writable"] = json!(writable);
    Ok(Json(json!({"data":data,"meta":page_meta_json(count,&b)})))
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct DirectoryInput {
    id: Option<Uuid>,
    name: String,
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/host-pool/directories",params(("org_id"=Uuid,Path,description="Environment")),request_body=DirectoryInput,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Create or rename a public pool directory")))]
pub async fn put_directory(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<DirectoryInput>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    write_access(&s, org, actor).await?;
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 160 {
        return Err(problem("Directory name must be 1–160 characters"));
    }
    let mut tx = s.db.begin().await?;
    let id = if let Some(id) = b.id {
        sqlx::query_scalar::<_,Uuid>("UPDATE cmdb_host_directories SET name=$3 WHERE organization_id=$1 AND id=$2 RETURNING id").bind(org).bind(id).bind(name).fetch_optional(&mut *tx).await.map_err(sql_conflict)?.ok_or_else(missing)?
    } else {
        sqlx::query_scalar(
            "INSERT INTO cmdb_host_directories(organization_id,name) VALUES($1,$2) RETURNING id",
        )
        .bind(org)
        .bind(name)
        .fetch_one(&mut *tx)
        .await
        .map_err(sql_conflict)?
    };
    audit(
        &mut tx,
        org,
        actor,
        AuditTarget {
            kind: "host_directory",
            id,
            ci: None,
            name,
        },
        if b.id.is_some() { "update" } else { "create" },
        json!({"name":name}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id}})))
}
#[utoipa::path(delete,path="/api/v1/orgs/{org_id}/cmdb/host-pool/directories/{id}",params(("org_id"=Uuid,Path,description="Environment"),("id"=Uuid,Path,description="Record")),tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Remove an empty directory")))]
pub async fn delete_directory(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    write_access(&s, org, actor).await?;
    let mut tx = s.db.begin().await?;
    // Archived CIs no longer occupy a directory. Their previous ownership is retained in the audit trail.
    sqlx::query("UPDATE cmdb_host_placements p SET directory_id=NULL,version=p.version+1 FROM cis c
        WHERE c.id=p.ci_id AND c.organization_id=$1 AND c.deleted_at IS NOT NULL AND p.organization_id=$1 AND p.directory_id=$2")
        .bind(org).bind(id).execute(&mut *tx).await?;
    let name: String = sqlx::query_scalar(
        "DELETE FROM cmdb_host_directories WHERE organization_id=$1 AND id=$2 RETURNING name",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(sql_conflict)?
    .ok_or_else(missing)?;
    audit(
        &mut tx,
        org,
        actor,
        AuditTarget {
            kind: "host_directory",
            id,
            ci: None,
            name: &name,
        },
        "delete",
        json!({"name":name}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id}})))
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct RuleInput {
    ci_type_id: Uuid,
    deployment_id: Option<Uuid>,
    template_id: Option<Uuid>,
    attributes: Value,
    expected_revision: Option<i64>,
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/host-pool/rules",params(("org_id"=Uuid,Path,description="Environment")),request_body=RuleInput,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Configure automatic host attributes for an environment deployment or service template")))]
pub async fn put_rule(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<RuleInput>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    write_access(&s, org, actor).await?;
    let attrs = b
        .attributes
        .as_object()
        .filter(|a| !a.is_empty() && a.len() <= 64 && a.values().all(|v| !v.is_null()))
        .ok_or_else(|| problem("Use 1–64 non-null attributes"))?;
    if b.deployment_id.is_some() == b.template_id.is_some() {
        return Err(problem("Choose a deployment or a service template"));
    }
    let mut tx = s.db.begin().await?;
    let sql=format!("{CONTEXT} SELECT EXISTS(SELECT FROM host_types WHERE id=$2) AND (EXISTS(SELECT FROM modules WHERE id=$3 AND business_id IS NOT NULL)
   OR EXISTS(SELECT FROM service_templates WHERE organization_id=$1 AND id=$4 AND deleted_at IS NULL))");
    if !sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(b.ci_type_id)
        .bind(b.deployment_id)
        .bind(b.template_id)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(missing());
    }
    let defs = validation::load_attr_defs_on(&mut tx, b.ci_type_id).await?;
    if attrs.keys().any(|k| !defs.iter().any(|d| d.name == *k)) {
        return Err(problem("Use attributes defined on the selected host model"));
    }
    if let Err(errors) = validation::validate_meta_update(&defs, &json!({}), &b.attributes) {
        return Err(problem(
            &errors
                .iter()
                .map(|x| format!("{}: {}", x.attribute, x.message))
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }
    let expected = b.expected_revision.unwrap_or(0);
    let id = if expected == 0 {
        sqlx::query_scalar::<_,Uuid>("INSERT INTO cmdb_host_attribute_rules(organization_id,ci_type_id,deployment_id,template_id,attributes) VALUES($1,$2,$3,$4,$5) RETURNING id").bind(org).bind(b.ci_type_id).bind(b.deployment_id).bind(b.template_id).bind(&b.attributes).fetch_one(&mut *tx).await.map_err(sql_conflict)?
    } else {
        sqlx::query_scalar("UPDATE cmdb_host_attribute_rules SET attributes=$5,revision=revision+1 WHERE organization_id=$1 AND ci_type_id=$2 AND deployment_id IS NOT DISTINCT FROM $3 AND template_id IS NOT DISTINCT FROM $4 AND revision=$6 RETURNING id").bind(org).bind(b.ci_type_id).bind(b.deployment_id).bind(b.template_id).bind(&b.attributes).bind(expected).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::Conflict("Rule changed. Reload before saving".into()))?
    };
    audit(
        &mut tx,
        org,
        actor,
        AuditTarget {
            kind: "host_attribute_rule",
            id,
            ci: None,
            name: "",
        },
        "update",
        json!({"attributes":b.attributes,"deployment":b.deployment_id,"template":b.template_id}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id,"revision":expected+1}})))
}
#[derive(Deserialize)]
pub struct RuleRevision {
    revision: i64,
}
#[utoipa::path(delete,path="/api/v1/orgs/{org_id}/cmdb/host-pool/rules/{id}",params(("org_id"=Uuid,Path,description="Environment"),("id"=Uuid,Path,description="Record"),("revision"=i64,Query,description="Reviewed revision to delete")),tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Remove the reviewed rule revision")))]
pub async fn delete_rule(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Query(r): Query<RuleRevision>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    write_access(&s, org, actor).await?;
    let mut tx = s.db.begin().await?;
    let old:Value=sqlx::query_scalar("DELETE FROM cmdb_host_attribute_rules r WHERE organization_id=$1 AND id=$2 AND revision=$3 RETURNING to_jsonb(r)").bind(org).bind(id).bind(r.revision).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::Conflict("Rule changed or unavailable".into()))?;
    audit(
        &mut tx,
        org,
        actor,
        AuditTarget {
            kind: "host_attribute_rule",
            id,
            ci: None,
            name: "",
        },
        "delete",
        old,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id}})))
}
