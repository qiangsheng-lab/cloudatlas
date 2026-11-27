use super::{analytics_handlers::ensure_org_member, relationship_overview::LINKS};
use crate::{
    error::{AppError, AppResult},
    middleware::rbac::{require_permission, Permission},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};
use axum::{
    extract::{Extension, Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;
mod operations;
mod ownership;
pub use operations::*;
pub use ownership::*;

const QUALITY: &str = include_str!("governance/quality.sql");
const METRICS: &[&str] = &[
    "no_deployment",
    "unmapped",
    "ownership",
    "snapshot_relation",
    "cardinality",
];

#[derive(Deserialize)]
pub struct QualityQuery {
    metric: Option<String>,
    status: Option<String>,
    ci_type_id: Option<Uuid>,
    cloud_account_id: Option<Uuid>,
    region: Option<String>,
    #[serde(flatten)]
    page: PageQuery,
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/quality",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Live environment quality counts")))]
pub async fn quality(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<QualityQuery>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    ensure_org_member(&s.db, org, user).await?;
    let can_edit = match require_permission(&s.db, user, org, Permission::ManageCmdb).await {
        Ok(()) => true,
        Err(AppError::Forbidden(_)) => false,
        Err(err) => return Err(err),
    };
    let sql=format!("{LINKS}{QUALITY} SELECT coalesce(jsonb_object_agg(metric,totals),'{{}}') FROM (SELECT metric,jsonb_build_object('eligible',count(*) FILTER(WHERE status IN ('ok','issue')),'issue',count(*) FILTER(WHERE status='issue'),'unknown',count(*) FILTER(WHERE status='unknown'),'exempt',count(*) FILTER(WHERE status='exempt')) totals FROM quality_rows GROUP BY metric) m");
    let result: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(q.ci_type_id)
        .bind(q.cloud_account_id)
        .bind(q.region)
        .fetch_one(&s.db)
        .await?;
    let rows:Vec<_>=METRICS.iter().map(|m|json!({"metric":m,"counts":result.get(*m).cloned().unwrap_or_else(||json!({"eligible":0,"issue":0,"unknown":0,"exempt":0}))})).collect();
    Ok(Json(
        json!({"data":{"metrics":rows,"can_edit":can_edit,"calculated_at":chrono::Utc::now()}}),
    ))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/quality/items",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Issues using the same predicates as the summary")))]
pub async fn quality_items(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<QualityQuery>,
) -> AppResult<Json<Value>> {
    ensure_org_member(&s.db, org, c.user_id()?).await?;
    let metric = q.metric.as_deref().unwrap_or("ownership");
    let status = q.status.as_deref().unwrap_or("issue");
    if !METRICS.contains(&metric) || !["issue", "unknown", "exempt", "ok"].contains(&status) {
        return Err(AppError::Validation("Unknown metric or status".into()));
    }
    let b = q.page.resolve(20, 200);
    let sql=format!("{LINKS}{QUALITY}, matches AS (SELECT * FROM quality_rows WHERE metric=$5 AND status=$6) SELECT (SELECT count(*) FROM matches),coalesce(jsonb_agg(to_jsonb(m) ORDER BY lower(m.name),m.id),'[]') FROM (SELECT * FROM matches ORDER BY lower(name),id LIMIT $7 OFFSET $8) m");
    let (total, items): (i64, Value) = sqlx::query_as(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(q.ci_type_id)
        .bind(q.cloud_account_id)
        .bind(q.region)
        .bind(metric)
        .bind(status)
        .bind(b.limit)
        .bind(b.offset)
        .fetch_one(&s.db)
        .await?;
    Ok(Json(json!({"data":items,"meta":page_meta_json(total,&b)})))
}

#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Policy {
    ci_type_id: Uuid,
    mode: String,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    ancestor_kinds: Vec<String>,
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/ownership/policies",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Available model policies and roles")))]
pub async fn policies(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    ensure_org_member(&s.db, org, c.user_id()?).await?;
    let rows:Value=sqlx::query_scalar("SELECT coalesce(jsonb_agg(jsonb_build_object('ci_type_id',t.id,'name',t.display_name,'mode',coalesce(p.mode,'unset'),'roles',coalesce(p.roles,'{}'),'ancestor_kinds',coalesce(p.ancestor_kinds,'{}')) ORDER BY t.display_name,t.id),'[]') FROM ci_types t LEFT JOIN cmdb_ownership_policies p ON p.organization_id=$1 AND p.ci_type_id=t.id WHERE t.organization_id=$1 OR t.organization_id IS NULL").bind(org).fetch_one(&s.db).await?;
    Ok(Json(json!({"data":rows})))
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/cmdb/ownership/policies",tag="cmdb",request_body=Policy,security(("bearer_auth"=[])),responses((status=200,description="Configure the model ownership policy")))]
pub async fn set_policy(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(p): Json<Policy>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    require_permission(&s.db, actor, org, Permission::ManageCmdb).await?;
    if !["direct", "inherit", "exempt", "unset"].contains(&p.mode.as_str())
        || (p.mode == "inherit") != (!p.ancestor_kinds.is_empty())
        || p.ancestor_kinds.len() > 4
        || p.roles.len() > 30
        || p.roles
            .iter()
            .chain(p.ancestor_kinds.iter())
            .any(|s| s.trim().is_empty() || s.chars().count() > 100)
    {
        return Err(AppError::Validation(
            "Invalid mode, roles or ancestor path".into(),
        ));
    }
    let mut tx = s.db.begin().await?;
    let name:String=sqlx::query_scalar("SELECT display_name FROM ci_types WHERE id=$2 AND (organization_id IS NULL OR organization_id=$1) FOR SHARE").bind(org).bind(p.ci_type_id).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::NotFound("CI type".into()))?;
    if p.mode == "unset" {
        sqlx::query(
            "DELETE FROM cmdb_ownership_policies WHERE organization_id=$1 AND ci_type_id=$2",
        )
        .bind(org)
        .bind(p.ci_type_id)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("INSERT INTO cmdb_ownership_policies(organization_id,ci_type_id,mode,roles,ancestor_kinds) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (organization_id,ci_type_id) DO UPDATE SET mode=excluded.mode,roles=excluded.roles,ancestor_kinds=excluded.ancestor_kinds").bind(org).bind(p.ci_type_id).bind(&p.mode).bind(&p.roles).bind(&p.ancestor_kinds).execute(&mut *tx).await?;
    }
    sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes) VALUES ($1,$2,'update','user','ownership_policy',$3,$4,$5)").bind(org).bind(actor).bind(p.ci_type_id.to_string()).bind(name).bind(json!(p)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":p})))
}
