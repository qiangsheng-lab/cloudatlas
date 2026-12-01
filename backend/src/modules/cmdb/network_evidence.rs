use super::scoped_read;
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
use serde_json::{json, Value};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

#[derive(serde::Deserialize)]
pub struct EvidenceQuery {
    deployment_id: Option<Uuid>,
    #[serde(flatten)]
    pages: PageQuery,
}
async fn report(
    conn: &mut PgConnection,
    org: Uuid,
    ci: Uuid,
    edge: Option<Uuid>,
    q: EvidenceQuery,
) -> AppResult<Json<Value>> {
    let bounds = q.pages.resolve(25, 100);
    if let Some(dep) = q.deployment_id {
        sqlx::query("SELECT d.id FROM services d JOIN service_cis b ON b.service_id=d.id WHERE d.organization_id=$1 AND d.id=$2 AND d.deleted_at IS NULL AND b.role='ingress' AND b.ci_id=$3")
            .bind(org).bind(dep).bind(ci).fetch_optional(&mut *conn).await?.ok_or_else(||AppError::NotFound("Deployment ingress".into()))?;
    }
    let restricted: bool = sqlx::query_scalar("SELECT current_schema()='cmdb_scoped'")
        .fetch_one(&mut *conn)
        .await?;
    let restricted = restricted || q.deployment_id.is_some();
    let row=sqlx::query(concat!("WITH ",include_str!("network_members_read.sql"),", visible AS MATERIALIZED (
          SELECT * FROM effective_network_members WHERE lb_ci_id=$2 AND ($3::uuid IS NULL OR edge_id=$3)
            AND (NOT $4 OR effective_resolution='resolved') AND ($7::uuid IS NULL OR EXISTS(SELECT FROM public.cmdb_authorized_routes($1) t WHERE t.deployment_id=$7 AND t.member_id=effective_network_members.id))
        ), sliced AS (
          SELECT * FROM visible ORDER BY group_id,member_key,id LIMIT $5 OFFSET $6
        ) SELECT (SELECT count(*) FROM visible) total,(SELECT count(*) FROM visible WHERE effective_resolution='resolved') resolved,
            s.complete,s.product,s.observed_at,s.issues,coalesce((SELECT jsonb_agg(
                (to_jsonb(p)-'member_key'-'visible_infra'-'effective_resolution')||jsonb_build_object(
                 'resolution',p.effective_resolution,'forwarding',p.forwarding AND p.effective_resolution='resolved' AND p.status='confirmed',
                 'target_ci_id',CASE WHEN p.effective_resolution='resolved' THEN p.target_ci_id END,
                 'edge_id',CASE WHEN p.effective_resolution='resolved' THEN p.edge_id END,
                 'bindings',CASE WHEN $7::uuid IS NULL THEN p.bindings ELSE (SELECT coalesce(jsonb_agg(b),'[]') FROM jsonb_array_elements(p.bindings) b WHERE EXISTS(SELECT FROM public.cmdb_authorized_routes($1) x WHERE x.deployment_id=$7 AND x.member_id=p.id AND x.rule_id=b->>'rule_id')) END,
                 'target_name',CASE WHEN p.effective_resolution='resolved' THEN p.target_name END,'infra_ci_id',p.visible_infra,
                 'target_id',CASE WHEN NOT $4 THEN p.target_id END,'server_ip',CASE WHEN NOT $4 THEN host(p.server_ip) END,
                 'target_uid',CASE WHEN NOT $4 AND p.effective_resolution='resolved' THEN p.target_uid END,'product',s.product)
                 ORDER BY p.group_id,p.member_key,p.id) FROM sliced p),'[]') data
          FROM cis c JOIN ci_types t ON t.id=c.ci_type_id AND t.name='cloud_lb' AND t.organization_id IS NULL
          LEFT JOIN ci_network_lb_scans s ON s.organization_id=c.organization_id AND s.lb_ci_id=c.id
          WHERE c.organization_id=$1 AND c.id=$2 AND c.deleted_at IS NULL"))
        .bind(org).bind(ci).bind(edge).bind(restricted).bind(bounds.limit).bind(bounds.offset).bind(q.deployment_id).fetch_optional(conn).await?
        .ok_or_else(||AppError::NotFound("Network evidence subject".into()))?;
    let total: i64 = row.get("total");
    let resolved: i64 = row.get("resolved");
    let complete = row.get::<Option<bool>, _>("complete");
    let mut meta = page_meta_json(total, &bounds);
    meta["coverage"] = json!(if restricted {
        "scoped"
    } else {
        match complete {
            Some(true) => "complete",
            Some(false) => "partial",
            None => "unknown",
        }
    });
    meta["product"] = json!(row.get::<Option<String>, _>("product"));
    meta["observed_at"] = json!(row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("observed_at"));
    meta["resolved"] = json!(resolved);
    if !restricted {
        meta["pending"] = json!(total - resolved);
        meta["issues"] = row.get::<Option<Value>, _>("issues").unwrap_or(json!([]));
    }
    Ok(Json(json!({"data":row.get::<Value,_>("data"),"meta":meta})))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cis/{ci_id}/network-evidence",params(("org_id"=Uuid,Path,description="Environment"),("ci_id"=Uuid,Path,description="Load balancer"),("page"=Option<i64>,Query,description="Page"),("per_page"=Option<i64>,Query,description="Page size")),security(("bearer_auth"=[])),responses((status=200,description="Registration observations visible to this viewer")),tag="cmdb")]
pub async fn lb(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, ci)): Path<(Uuid, Uuid)>,
    Query(q): Query<EvidenceQuery>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    report(&mut tx, org, ci, None, q).await
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/network/edges/{edge_id}/evidence",params(("org_id"=Uuid,Path,description="Environment"),("edge_id"=Uuid,Path,description="Registered backend relationship"),("page"=Option<i64>,Query,description="Page"),("per_page"=Option<i64>,Query,description="Page size")),security(("bearer_auth"=[])),responses((status=200,description="Listener and group evidence for a visible edge")) ,tag="cmdb")]
pub async fn edge(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, edge)): Path<(Uuid, Uuid)>,
    Query(q): Query<EvidenceQuery>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let lb:Uuid=sqlx::query_scalar("SELECT e.src_ci_id FROM ci_instance_associations e JOIN cis a ON a.id=e.src_ci_id AND a.organization_id=$1 AND a.deleted_at IS NULL
        JOIN cis b ON b.id=e.dst_ci_id AND b.organization_id=$1 AND b.deleted_at IS NULL AND b.lifecycle_state::text NOT IN ('retired','terminated') JOIN ci_object_associations d ON d.id=e.object_association_id
        JOIN ci_association_kinds k ON k.id=d.association_kind_id AND k.name='registered_backend' AND k.organization_id IS NULL WHERE e.organization_id=$1 AND e.id=$2 AND (d.organization_id IS NULL OR d.organization_id=$1) AND d.src_ci_type_id=a.ci_type_id AND d.dst_ci_type_id=b.ci_type_id")
        .bind(org).bind(edge).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::NotFound("Network edge".into()))?;
    report(&mut tx, org, lb, Some(edge), q).await
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cloud-accounts/{account}/network-evidence/withdraw",params(("org_id"=Uuid,Path,description="Environment"),("account"=Uuid,Path,description="Account with collector disabled")),security(("bearer_auth"=[])),responses((status=200,description="Withdraw the disabled collector's registrations"),(status=409,description="Disable the collector first")),tag="cmdb")]
pub async fn withdraw(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, account)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    scoped_read::ensure_whole_environment(&s.db, actor, org).await?;
    require_permission(&s.db, actor, org, Permission::ManageCloudAccounts).await?;
    let mut tx = s.db.begin().await?;
    let enabled: bool = sqlx::query_scalar(
        "SELECT coalesce(config->'lb_backend_discovery'='true'::jsonb,false) FROM cloud_accounts
      WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL AND provider='alibaba' FOR UPDATE",
    )
    .bind(org)
    .bind(account)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Alibaba Cloud account".into()))?;
    if enabled {
        return Err(AppError::Conflict(
            "Disable backend discovery before withdrawing evidence".into(),
        ));
    }
    sqlx::query("INSERT INTO ci_network_withdrawals VALUES($1,nextval('ci_relation_generation')) ON CONFLICT(account_id) DO UPDATE SET generation=excluded.generation")
        .bind(account).execute(&mut *tx).await?;
    let witnesses:Vec<(Uuid,String)>=sqlx::query_as("SELECT e.id,w.source_key FROM ci_network_lb_scans s
        JOIN ci_instance_associations e ON e.src_ci_id=s.lb_ci_id AND e.organization_id=s.organization_id
        JOIN ci_relation_evidence w ON w.edge_id=e.id AND w.rule='lb_backend_inventory'
            AND w.source_key='aliyun/'||s.account_id||'/'||s.region||'/registrations/'||s.lb_ci_id
        WHERE s.organization_id=$1 AND s.account_id=$2 ORDER BY e.object_association_id,e.id")
        .bind(org).bind(account).fetch_all(&mut *tx).await?;
    let mut removed = 0;
    let mut withdrawn = 0;
    for (id, key) in witnesses {
        let changed: bool = sqlx::query_scalar("SELECT ci_withdraw_relation($1,$2,$3,$4)")
            .bind(org)
            .bind(id)
            .bind(key)
            .bind(actor)
            .fetch_one(&mut *tx)
            .await?;
        if changed {
            withdrawn += 1;
            if !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM ci_instance_associations WHERE id=$1)",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
            {
                removed += 1
            }
        }
    }
    let members=sqlx::query("DELETE FROM ci_network_members m USING ci_network_lb_scans s WHERE m.lb_ci_id=s.lb_ci_id AND s.organization_id=$1 AND s.account_id=$2")
        .bind(org).bind(account).execute(&mut *tx).await?.rows_affected();
    sqlx::query("DELETE FROM ci_relation_scopes WHERE organization_id=$1 AND account_id=$2 AND rule='lb_backend_inventory'")
        .bind(org).bind(account).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM ci_network_lb_scans WHERE organization_id=$1 AND account_id=$2")
        .bind(org)
        .bind(account)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM ci_network_cluster_scans WHERE organization_id=$1 AND account_id=$2")
        .bind(org)
        .bind(account)
        .execute(&mut *tx)
        .await?;
    let counts = json!({"withdrawn_members":members,"withdrawn_witnesses":withdrawn,"removed_edges":removed});
    if members != 0 || withdrawn != 0 {
        sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,field_changes) VALUES($1,$2,'withdraw','user','cloud_account',$3,$4)")
            .bind(org).bind(actor).bind(account.to_string()).bind(&counts).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"data":counts})))
}
