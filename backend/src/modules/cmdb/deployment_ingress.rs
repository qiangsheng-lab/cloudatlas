use crate::{
    error::{AppError, AppResult},
    middleware::rbac::{require_permission, Permission},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::{
    extract::{Extension, Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

#[derive(Deserialize, utoipa::ToSchema)]
pub struct IngressChange {
    pub owner_id: Option<Uuid>,
    pub ingress_ids: Vec<Uuid>,
    pub expected: String,
}

async fn snapshot(tx: &mut Transaction<'_, Postgres>, org: Uuid, id: Uuid) -> AppResult<Value> {
    let v:Value=sqlx::query_scalar("WITH current AS (
      SELECT d.owner_id, coalesce((SELECT jsonb_agg(jsonb_build_object('id',c.id,'name',coalesce(nullif(c.display_name,''),c.name)) ORDER BY c.id)
      FROM service_cis b JOIN cis c ON c.id=b.ci_id AND c.organization_id=d.organization_id AND c.deleted_at IS NULL JOIN ci_types t ON t.id=c.ci_type_id AND t.is_builtin AND t.name='cloud_lb' WHERE b.service_id=d.id AND b.role='ingress'),'[]') AS entries
      FROM services d WHERE d.id=$2 AND organization_id=$1 AND deleted_at IS NULL)
      SELECT jsonb_build_object('owner_id',owner_id,'entries',entries,'version',md5(jsonb_build_array(owner_id,entries)::text)) FROM current")
      .bind(org).bind(id).fetch_optional(&mut **tx).await?.ok_or_else(||AppError::NotFound("Deployment".into()))?;
    Ok(v)
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/services/{id}/ingress",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Deployment entry points and owner")))]
pub async fn get(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = super::scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let current = snapshot(&mut tx, org, id).await?;
    Ok(Json(json!({"data":current})))
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/services/{id}/ingress",request_body=IngressChange,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Updated owner and ingress bindings"),(status=409,description="Deployment changed or conflicting existing binding")))]
pub async fn update(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(body): Json<IngressChange>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    super::scoped_read::ensure_whole_environment(&s.db, actor, org).await?;
    require_permission(&s.db, actor, org, Permission::ManageCmdb).await?;
    if body.ingress_ids.len() > 200 {
        return Err(AppError::Validation("At most 200 entry points".into()));
    }
    let mut tx = s.db.begin().await?;
    sqlx::query("SELECT id FROM services WHERE id=$1 AND organization_id=$2 AND deleted_at IS NULL FOR UPDATE").bind(id).bind(org).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::NotFound("Deployment".into()))?;
    // Existing single-CI detach operations lock the binding without touching its parent.
    // Lock these too, then read the version in a fresh READ COMMITTED statement.
    sqlx::query("SELECT id FROM service_cis WHERE service_id=$1 ORDER BY ci_id FOR UPDATE")
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    let before = snapshot(&mut tx, org, id).await?;
    if before["version"].as_str() != Some(body.expected.as_str()) {
        return Err(AppError::Conflict(
            "Refresh the deployment before saving".into(),
        ));
    }
    if let Some(owner) = body.owner_id {
        sqlx::query("SELECT m.user_id FROM organization_members m JOIN users u ON m.user_id=u.id WHERE m.organization_id=$1 AND m.user_id=$2 AND u.is_active AND u.deleted_at IS NULL FOR SHARE OF m,u").bind(org).bind(owner).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::Validation("Choose an active environment member".into()))?;
    }
    let valid:Vec<Uuid>=sqlx::query_scalar("SELECT c.id FROM cis c JOIN ci_types t ON t.id=c.ci_type_id WHERE c.organization_id=$1 AND c.id=ANY($2) AND c.deleted_at IS NULL AND t.is_builtin AND t.name='cloud_lb' ORDER BY c.id FOR SHARE OF c").bind(org).bind(&body.ingress_ids).fetch_all(&mut *tx).await?;
    if valid.len() != body.ingress_ids.len() {
        return Err(AppError::Validation(
            "Choose distinct load balancers from this environment".into(),
        ));
    }
    sqlx::query(
        "DELETE FROM service_cis b USING cis c,ci_types t WHERE b.service_id=$1 AND b.role='ingress' AND b.ci_id=c.id AND t.id=c.ci_type_id AND t.is_builtin AND t.name='cloud_lb' AND NOT(b.ci_id=ANY($2))",
    )
    .bind(id)
    .bind(&valid)
    .execute(&mut *tx)
    .await?;
    let linked=sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) SELECT $1,ci,'ingress' FROM unnest($2::uuid[]) ci ON CONFLICT(service_id,ci_id) DO UPDATE SET role='ingress' WHERE service_cis.role='ingress'").bind(id).bind(&valid).execute(&mut *tx).await?.rows_affected();
    if linked != valid.len() as u64 {
        return Err(AppError::Conflict(
            "An entry point already has a different binding role".into(),
        ));
    }
    sqlx::query("UPDATE services SET owner_id=$1,updated_at=now() WHERE id=$2 AND owner_id IS DISTINCT FROM $1").bind(body.owner_id).bind(id).execute(&mut *tx).await?;
    let after = snapshot(&mut tx, org, id).await?;
    if before != after {
        sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes) SELECT $1,$2,'update','user','service',id::text,name,$4 FROM services WHERE id=$3").bind(org).bind(actor).bind(id).bind(json!({"before":before,"after":after})).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"data":after})))
}
