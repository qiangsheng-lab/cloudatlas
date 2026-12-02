//! Workspace directories are authorized by cloud account or business (product).
//! Bound environment credentials keep using the narrower organization API.
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::{
    extract::{Extension, Path, State},
    routing::{get, post, put},
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;
pub mod access;
pub mod accounts;
pub mod collection;
pub mod finance;
pub mod inventory;
pub mod resource_costs;
pub mod storage;
pub mod topology;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/workspaces/{ws}/data-flow", get(finance::data_flow))
        .route(
            "/api/v1/workspaces/{ws}/object-storage",
            get(storage::overview),
        )
        .route(
            "/api/v1/workspaces/{ws}/object-storage/bills",
            get(storage::bills),
        )
        .route(
            "/api/v1/workspaces/{ws}/object-storage/buckets/{id}",
            get(storage::detail),
        )
        .route(
            "/api/v1/workspaces/{ws}/expense-accounts",
            get(finance::accounts),
        )
        .route(
            "/api/v1/workspaces/{ws}/resources",
            get(resource_costs::resources),
        )
        .route(
            "/api/v1/workspaces/{ws}/resources/{id}",
            get(resource_costs::resource),
        )
        .route(
            "/api/v1/workspaces/{ws}/recommendations",
            get(resource_costs::recommendations),
        )
        .route("/api/v1/workspaces/{ws}/expenses", get(finance::list))
        .route(
            "/api/v1/workspaces/{ws}/expenses/export",
            get(finance::export),
        )
        .route(
            "/api/v1/workspaces/{ws}/expenses/resources/{resource_id}/history",
            get(finance::history),
        )
        .route(
            "/api/v1/workspaces/{ws}/expenses/{report}",
            get(finance::report),
        )
        .route(
            "/api/v1/workspaces/{ws}/billing/import",
            post(collection::import),
        )
        .route(
            "/api/v1/workspaces/{ws}/billing/history",
            get(collection::history),
        )
        .route(
            "/api/v1/workspaces/{ws}/collection-jobs",
            get(collection::list_jobs),
        )
        .route(
            "/api/v1/workspaces/{ws}/collection-jobs/{id}",
            get(collection::get_job),
        )
        .route(
            "/api/v1/workspaces/{ws}/collection-jobs/{id}/cancel",
            post(collection::cancel_job),
        )
        .route(
            "/api/v1/workspaces/{ws}/read-members",
            post(access::add_member),
        )
        .route(
            "/api/v1/workspaces/{ws}/topology/deployments/{id}/asset-options",
            get(topology::asset_options),
        )
        .route("/api/v1/workspaces/{ws}/search", get(inventory::search))
        .route(
            "/api/v1/workspaces/{ws}/management-scopes",
            get(inventory::management_scopes),
        )
        .route(
            "/api/v1/workspaces/{ws}/inventory",
            get(inventory::inventory),
        )
        .route(
            "/api/v1/workspaces/{ws}/relationships",
            get(inventory::relationships),
        )
        .route(
            "/api/v1/workspaces/{ws}/relationships/instances",
            get(inventory::pairs),
        )
        .route("/api/v1/workspaces", get(list))
        .route("/api/v1/workspaces/context", get(context))
        .route(
            "/api/v1/workspaces/{ws}/visibility",
            get(access::visibility),
        )
        .route(
            "/api/v1/workspaces/{ws}/read-grants",
            get(access::directory),
        )
        .route(
            "/api/v1/workspaces/{ws}/read-grants/{kind}/{resource}/{recipient}",
            put(access::grant).delete(access::revoke),
        )
        .route(
            "/api/v1/workspaces/{ws}/cloud-accounts",
            get(accounts::list).post(accounts::create),
        )
        .route(
            "/api/v1/workspaces/{ws}/cloud-accounts/{id}",
            get(accounts::detail)
                .put(accounts::update)
                .delete(accounts::remove),
        )
        .route(
            "/api/v1/workspaces/{ws}/cloud-accounts/{id}/test",
            post(accounts::test),
        )
        .route(
            "/api/v1/workspaces/{ws}/cloud-accounts/{id}/sync",
            post(accounts::sync),
        )
        .route(
            "/api/v1/workspaces/{ws}/cloud-accounts/{id}/discovery-profile",
            get(accounts::profile).put(accounts::save_profile),
        )
        .route("/api/v1/workspaces/{ws}/topology", get(topology::tree))
        .route(
            "/api/v1/workspaces/{ws}/topology/services/{id}/gateway-paths",
            get(topology::gateway_paths),
        )
        .route(
            "/api/v1/workspaces/{ws}/topology/deployments/{id}",
            get(topology::deployment),
        )
        .route(
            "/api/v1/workspaces/{ws}/topology/deployments/{id}/dependencies",
            get(topology::dependencies),
        )
        .route(
            "/api/v1/workspaces/{ws}/topology/deployments/{id}/set",
            put(topology::assign_set).delete(topology::unassign_set),
        )
        .route(
            "/api/v1/workspaces/{ws}/topology/deployments/{id}/assets/{ci}",
            put(topology::bind_asset).delete(topology::unbind_asset),
        )
}
pub(super) fn missing() -> AppError {
    AppError::NotFound("Workspace resource".into())
}
pub(super) async fn member(db: &mut PgConnection, w: Uuid, u: Uuid) -> AppResult<()> {
    if !sqlx::query_scalar::<_, bool>("SELECT workspace_member($1,$2)")
        .bind(w)
        .bind(u)
        .fetch_one(db)
        .await?
    {
        return Err(missing());
    }
    Ok(())
}
async fn transaction(
    s: &AppState,
    w: Uuid,
    u: Uuid,
    write: bool,
) -> AppResult<Transaction<'static, Postgres>> {
    let mut tx = s.db.begin().await?;
    let mode = if write {
        "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE"
    } else {
        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"
    };
    sqlx::query(mode).execute(&mut *tx).await?;
    member(&mut tx, w, u).await?;
    Ok(tx)
}
pub(super) async fn audit(
    db: &mut PgConnection,
    w: Uuid,
    u: Uuid,
    kind: &str,
    id: Uuid,
    action: &str,
    details: Value,
) -> AppResult<()> {
    sqlx::query("INSERT INTO workspace_access_audit(workspace_id,actor_id,source,kind,resource_id,action,details) VALUES($1,$2,'user',$3,$4,$5,$6)")
        .bind(w).bind(u).bind(kind).bind(id).bind(action).bind(details).execute(db).await?;
    Ok(())
}
#[utoipa::path(get,path="/api/v1/workspaces",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Active user's workspaces, including directory-only membership")))]
pub async fn list(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
) -> AppResult<Json<Value>> {
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',w.id,'name',w.name) FROM business_workspaces w WHERE workspace_member(w.id,$1) ORDER BY w.name,w.id")
        .bind(c.user_id()?).fetch_all(&s.db).await?;
    Ok(Json(json!({"data":rows})))
}

#[utoipa::path(get,path="/api/v1/workspaces/context",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Workspace selection and the user's authorized operation scopes")))]
pub async fn context(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
) -> AppResult<Json<Value>> {
    // The shell consumes this single snapshot. A directory-only membership never adds
    // an organization for operations or an implicit inventory/finance entitlement.
    let data:Value=sqlx::query_scalar("SELECT jsonb_build_object(
        'workspaces',coalesce((SELECT jsonb_agg(jsonb_build_object('id',w.id,'name',w.name) ORDER BY w.name,w.id) FROM business_workspaces w WHERE workspace_member(w.id,u.id)),'[]'),
        'organizations',coalesce((SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object('id',o.id,'name',o.name,'slug',o.slug,
         'settings',jsonb_build_object('currency',o.settings->>'currency'),'workspace',CASE WHEN w.id IS NOT NULL THEN jsonb_build_object('id',w.id,'name',w.name) END)) ORDER BY o.name,o.id)
         FROM organization_members m JOIN organizations o ON o.id=m.organization_id AND o.deleted_at IS NULL
         LEFT JOIN workspace_organizations scope ON scope.organization_id=o.id LEFT JOIN business_workspaces w ON w.id=scope.workspace_id WHERE m.user_id=u.id),'[]'))
        FROM users u WHERE u.id=$1 AND u.is_active AND u.deleted_at IS NULL")
        .bind(c.user_id()?).fetch_optional(&s.db).await?.ok_or_else(missing)?;
    Ok(Json(json!({"data":data})))
}
