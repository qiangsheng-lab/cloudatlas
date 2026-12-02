use super::*;
use crate::utils::pagination::{page_meta_json, PageQuery};
use axum::extract::Query;
use serde::Deserialize;

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/topology",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Business products, logical services and authorized deployments across the workspace")))]
pub async fn tree(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let data: Value = sqlx::query_scalar(include_str!("tree.sql"))
        .bind(w)
        .bind(u)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(json!({"data":data})))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/topology/services/{id}/gateway-paths",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Declared inner gateway paths with scoped deployment and ingress evidence"),(status=404,description="Service outside scope")))]
pub async fn gateway_paths(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let data: Value = sqlx::query_scalar(include_str!("gateway_paths.sql"))
        .bind(w)
        .bind(u)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(missing)?;
    Ok(Json(json!({"data":data})))
}

#[derive(sqlx::FromRow)]
struct DeploymentAccess {
    org_id: Uuid,
    product_id: Option<Uuid>,
    local_read: bool,
}
async fn find_deployment(
    db: &mut PgConnection,
    w: Uuid,
    u: Uuid,
    id: Uuid,
) -> AppResult<DeploymentAccess> {
    sqlx::query_as("SELECT org_id,product_id,local_read FROM workspace_deployment_access($1,$2) WHERE deployment_id=$3")
        .bind(w).bind(u).bind(id).fetch_optional(db).await?.ok_or_else(missing)
}
async fn manager(db: &mut PgConnection, w: Uuid, u: Uuid, id: Uuid) -> AppResult<DeploymentAccess> {
    let access = find_deployment(db, w, u, id).await?;
    if !access.local_read
        || !sqlx::query_scalar::<_, bool>("SELECT workspace_environment_manager($1,$2,true)")
            .bind(access.org_id)
            .bind(u)
            .fetch_one(db)
            .await?
    {
        return Err(AppError::Forbidden(
            "Deployment management permission required".into(),
        ));
    }
    Ok(access)
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/topology/deployments/{id}",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Deployment ingress, owner and management capabilities")))]
pub async fn deployment(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let a = find_deployment(&mut tx, w, u, id).await?;
    let items:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('item',i.item,'kind',i.kind,'name',i.label,'state',i.state,
        'basis',i.basis,'registered',i.registered,'decided_at',i.decided_at,'routes',(SELECT coalesce(jsonb_agg(DISTINCT jsonb_build_object(
        'ingress',r->>'ingress','host',r->>'host','path',r->>'path','backend',r->>'backend')),'[]') FROM jsonb_array_elements(i.evidence->'routes') r))
        FROM cmdb_ownership_snapshot($1) i ORDER BY CASE i.kind WHEN 'internal' THEN 1 WHEN 'external' THEN 2 ELSE 3 END,i.item")
        .bind(id).fetch_all(&mut *tx).await?;
    let can_manage: bool = sqlx::query_scalar("SELECT workspace_environment_manager($1,$2,true)")
        .bind(a.org_id)
        .bind(u)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(
        json!({"data":{"items":items,"local_org":a.local_read.then_some(a.org_id),"can_manage":can_manage,"product_id":a.product_id}}),
    ))
}
#[derive(Deserialize)]
pub struct DependencyFilter {
    #[serde(flatten)]
    page: PageQuery,
    hops: Option<String>,
    search: Option<String>,
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/topology/deployments/{id}/dependencies",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Bound CIs and downstream evidence limited to this deployment")))]
pub async fn dependencies(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<DependencyFilter>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let d = find_deployment(&mut tx, w, u, id).await?;
    let hops = q
        .hops
        .as_deref()
        .unwrap_or("2")
        .parse::<i32>()
        .ok()
        .filter(|n| (0..=4).contains(n))
        .ok_or_else(|| AppError::Validation("Select 0–4 hops".into()))?;
    let bounds = q.page.resolve(25, 100);
    let (total, rows): (i64, Value) = sqlx::query_as(include_str!("dependencies.sql"))
        .bind(w)
        .bind(u)
        .bind(id)
        .bind(d.org_id)
        .bind(hops)
        .bind(q.search.unwrap_or_default())
        .bind(bounds.limit)
        .bind(bounds.offset)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(
        json!({"data":rows,"meta":page_meta_json(total,&bounds)}),
    ))
}

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSetMapping {
    pub name: String,
    pub module_key: String,
    pub bk_set_env: i16,
    pub expected_set_id: Option<Uuid>,
}
#[utoipa::path(put,path="/api/v1/workspaces/{ws}/topology/deployments/{id}/set",request_body=WorkspaceSetMapping,tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Explicitly map a business Set and module to this deployment")))]
pub async fn assign_set(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<WorkspaceSetMapping>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    let d = manager(&mut tx, w, u, id).await?;
    if b.name.trim().is_empty()
        || b.name.trim().chars().count() > 160
        || b.module_key.trim().is_empty()
        || b.module_key.trim().chars().count() > 160
        || !(1..=3).contains(&b.bk_set_env)
    {
        return Err(AppError::Validation(
            "Choose a business Set, environment and module".into(),
        ));
    }
    let product = d
        .product_id
        .ok_or_else(|| AppError::Validation("Assign this service to a business first".into()))?;
    let set: Uuid = sqlx::query_scalar("SELECT workspace_assign_set($1,$2,$3,$4,$5,$6,$7)")
        .bind(d.org_id)
        .bind(product)
        .bind(id)
        .bind(b.name.trim())
        .bind(b.bk_set_env)
        .bind(b.module_key.trim())
        .bind(b.expected_set_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(
            |e| match e.as_database_error().and_then(|d| d.code()).as_deref() {
                Some("23505" | "23514" | "40001") => AppError::Conflict(
                    "Set or module changed or conflicts with an existing mapping".into(),
                ),
                _ => e.into(),
            },
        )?;
    audit(
        &mut tx,
        w,
        u,
        "deployment",
        id,
        "assign_set",
        json!({"set":set,"module":b.module_key,"environment":b.bk_set_env}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"set_id":set}})))
}
#[derive(Deserialize)]
pub struct ExpectedSet {
    expected_set_id: Uuid,
}
#[utoipa::path(delete,path="/api/v1/workspaces/{ws}/topology/deployments/{id}/set",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Detach an explicitly managed Set mapping")))]
pub async fn unassign_set(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<ExpectedSet>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    let d = manager(&mut tx, w, u, id).await?;
    let n=sqlx::query("DELETE FROM cmdb_cluster_slots m USING cmdb_cluster_instances s WHERE s.id=m.instance_id AND s.revision_id IS NULL AND m.organization_id=$1 AND m.deployment_id=$2 AND m.instance_id=$3")
        .bind(d.org_id).bind(id).bind(q.expected_set_id).execute(&mut *tx).await?.rows_affected();
    if n != 1 {
        return Err(AppError::Conflict(
            "Refresh the Set binding or manage it through its template".into(),
        ));
    }
    audit(
        &mut tx,
        w,
        u,
        "deployment",
        id,
        "detach_set",
        json!({"set":q.expected_set_id}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id}})))
}
async fn change_asset(
    s: AppState,
    c: Claims,
    ids: (Uuid, Uuid, Uuid),
    attach: bool,
) -> AppResult<Json<Value>> {
    let (w, id, ci) = ids;
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    manager(&mut tx, w, u, id).await?;
    if attach {
        let ok:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM cis c JOIN cloud_accounts a ON a.id=c.cloud_account_id AND a.organization_id=c.organization_id
          JOIN workspace_accounts($1,$2) v ON v.account_id=a.id AND v.can_manage WHERE c.id=$3 AND c.deleted_at IS NULL AND a.workspace_id=$1)")
          .bind(w).bind(u).bind(ci).fetch_one(&mut *tx).await?;
        if !ok {
            return Err(missing());
        }
    }
    let n=if attach{sqlx::query("INSERT INTO workspace_deployment_assets(workspace_id,deployment_id,ci_id,created_by) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(w).bind(id).bind(ci).bind(u).execute(&mut *tx).await?}
    else{sqlx::query("DELETE FROM workspace_deployment_assets WHERE workspace_id=$1 AND deployment_id=$2 AND ci_id=$3").bind(w).bind(id).bind(ci).execute(&mut *tx).await?}.rows_affected();
    if n > 0 {
        audit(
            &mut tx,
            w,
            u,
            "deployment",
            id,
            if attach { "bind_ci" } else { "unbind_ci" },
            json!({"ci":ci}),
        )
        .await?
    }
    tx.commit().await?;
    Ok(Json(json!({"data":{"changed":n>0}})))
}
#[utoipa::path(put,path="/api/v1/workspaces/{ws}/topology/deployments/{id}/assets/{ci}",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Explicitly bind an authorized account asset to this deployment")))]
pub async fn bind_asset(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(ids): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    change_asset(s, c, ids, true).await
}
#[utoipa::path(delete,path="/api/v1/workspaces/{ws}/topology/deployments/{id}/assets/{ci}",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Remove an explicit workspace CI binding")))]
pub async fn unbind_asset(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(ids): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    change_asset(s, c, ids, false).await
}

#[derive(Deserialize)]
pub struct AssetSearch {
    search: String,
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/topology/deployments/{id}/asset-options",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Find assets from accounts this deployment maintainer also manages")))]
pub async fn asset_options(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<AssetSearch>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    manager(&mut tx, w, u, id).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',c.id,'name',coalesce(nullif(c.display_name,''),c.name),'source_account',a.name,'resource_id',c.cloud_resource_id)
      FROM workspace_accounts($1,$2) v JOIN cloud_accounts a ON a.id=v.account_id JOIN cis c ON c.cloud_account_id=a.id AND c.organization_id=a.organization_id
      WHERE v.can_manage AND c.deleted_at IS NULL AND $3<>'' AND strpos(lower(concat_ws(' ',c.name,c.display_name,c.cloud_resource_id,c.id::text)),lower($3))>0
      ORDER BY lower(c.name),c.id LIMIT 40").bind(w).bind(u).bind(q.search.trim()).fetch_all(&mut *tx).await?;
    Ok(Json(json!({"data":rows})))
}
