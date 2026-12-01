use super::{dependency_perspective::SUBJECTS, scoped_read};
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};
use axum::{
    extract::{Extension, Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct ForwardingQuery {
    by: String,
    subject: Uuid,
    #[serde(flatten)]
    pages: PageQuery,
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/network/forwarding",tag="cmdb",security(("bearer_auth"=[])),params(("by"=String,Query,description="service or deployment"),("subject"=Uuid,Query,description="Visible subject")),responses((status=200,description="Configured deployment ingress paths"),(status=404,description="Subject outside scope")))]
pub async fn paths(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<ForwardingQuery>,
) -> AppResult<Json<Value>> {
    if !matches!(q.by.as_str(), "service" | "deployment") {
        return Err(AppError::Validation(
            "Choose a service or deployment".into(),
        ));
    }
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let bounds = q.pages.resolve(12, 100);
    let members = include_str!("network_members_read.sql");
    let sql=format!("WITH {SUBJECTS}, {members}, ingress AS (
       SELECT d.id AS deployment_id,coalesce(nullif(d.display_name,''),d.name) AS deployment_name,
           lb.id AS lb_id,coalesce(nullif(lb.display_name,''),lb.name) AS lb_name
       FROM local_deployments l JOIN services d ON d.id=l.id
       JOIN service_cis b ON b.service_id=d.id AND b.role='ingress'
       JOIN cis lb ON lb.id=b.ci_id AND lb.organization_id=$1 AND lb.deleted_at IS NULL
       JOIN ci_types t ON t.id=lb.ci_type_id AND t.is_builtin AND t.name='cloud_lb'
       WHERE l.subject_id=$3
    ), paths AS (
      SELECT i.*,m.edge_id,m.target_id,m.target_name,
        CASE WHEN current_schema()='cmdb_scoped' THEN 'scoped' WHEN scan.complete IS NULL THEN 'unknown'
          WHEN NOT scan.complete THEN 'partial'
          WHEN EXISTS(SELECT FROM effective_network_members pending WHERE pending.lb_ci_id=i.lb_id AND pending.effective_resolution<>'resolved') THEN 'pending'
          ELSE 'complete' END AS coverage
      FROM ingress i LEFT JOIN ci_network_lb_scans scan ON scan.lb_ci_id=i.lb_id AND scan.organization_id=$1
      LEFT JOIN LATERAL (SELECT DISTINCT n.edge_id,n.target_ci_id AS target_id,n.target_name
        FROM effective_network_members n WHERE n.lb_ci_id=i.lb_id AND n.status='confirmed' AND n.forwarding AND n.effective_resolution='resolved'
        AND EXISTS(SELECT FROM public.cmdb_authorized_routes($1) t WHERE t.deployment_id=i.deployment_id AND t.member_id=n.id)) m ON true
    ) SELECT jsonb_build_object('total',(SELECT count(*) FROM paths),'data',(SELECT coalesce(jsonb_agg(to_jsonb(p)),'[]') FROM
       (SELECT * FROM paths ORDER BY deployment_name,deployment_id,lb_name,lb_id,target_name,edge_id LIMIT $4 OFFSET $5) p))
       WHERE EXISTS(SELECT FROM subjects WHERE id=$3)");
    let r: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(org)
        .bind(&q.by)
        .bind(q.subject)
        .bind(bounds.limit)
        .bind(bounds.offset)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Business scope".into()))?;
    Ok(Json(
        json!({"data":r["data"],"meta":page_meta_json(r["total"].as_i64().unwrap_or_default(),&bounds)}),
    ))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cloud-accounts/{account}/network-evidence",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Per-region coverage, distinct confirmed targets and unresolved reasons")))]
pub async fn account_coverage(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, account)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    use crate::middleware::rbac::{require_permission, Permission};
    scoped_read::ensure_whole_environment(&s.db, c.user_id()?, org).await?;
    require_permission(&s.db, c.user_id()?, org, Permission::ManageCloudAccounts).await?;
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    sqlx::query("SELECT id FROM cloud_accounts WHERE id=$2 AND organization_id=$1 AND provider='alibaba' AND deleted_at IS NULL").bind(org).bind(account).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::NotFound("Cloud account".into()))?;
    let rows:Vec<Value>=sqlx::query_scalar(concat!("WITH ",include_str!("network_members_read.sql"),", history AS (SELECT region,generation,complete,checked_at,checked_lbs,complete_lbs,run_id FROM ci_network_region_runs WHERE organization_id=$1 AND account_id=$2),
      latest AS (SELECT DISTINCT ON(region) * FROM history ORDER BY region,generation DESC),
      scans AS (SELECT l.region,s.lb_ci_id,coalesce(s.complete,false) complete FROM latest l JOIN ci_network_lb_scans s ON s.organization_id=$1 AND s.account_id=$2 AND s.region=l.region AND s.run_id=l.run_id),
      observed AS (SELECT s.region,m.* FROM scans s JOIN effective_network_members m USING(lb_ci_id))
      SELECT jsonb_build_object('region',l.region,'checked',l.checked_lbs,'complete',l.complete_lbs,
      'region_complete',l.complete,'last_complete',(SELECT max(h.checked_at) FROM history h WHERE h.region=l.region AND h.complete),'observed_at',l.checked_at,
      'backends',(SELECT count(DISTINCT target_ci_id) FROM observed o WHERE o.region=l.region AND status='confirmed' AND forwarding AND effective_resolution='resolved'),
      'reasons',coalesce((SELECT jsonb_object_agg(reason,n) FROM (SELECT effective_resolution AS reason,count(*) n FROM observed o WHERE o.region=l.region AND effective_resolution<>'resolved' GROUP BY effective_resolution) r),'{}'))
      FROM latest l ORDER BY l.region")).bind(org).bind(account).fetch_all(&mut *tx).await?;
    Ok(Json(json!({"data":rows})))
}
