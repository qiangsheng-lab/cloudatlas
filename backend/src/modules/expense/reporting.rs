use axum::{
    extract::{Extension, Path, State},
    Json,
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{error::AppResult, modules::auth::service::Claims, state::AppState};

/// Both allocation views reconcile independently to the same 30-day total.
/// Ambiguous ownership stays unallocated rather than charging every owner.
pub async fn showback(db: &sqlx::PgPool, org_id: Uuid) -> AppResult<Value> {
    super::settlement::rolling(db, org_id).await
}

#[utoipa::path(
    get, path = "/api/v1/orgs/{org_id}/data-flow",
    params(("org_id" = Uuid, Path, description = "Organization ID")),
    responses((status = 200, description = "CMDB and FinOps coverage, 30-day billing quality and latest jobs")),
    security(("bearer_auth" = [])), tag = "expenses"
)]
pub async fn data_flow(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    super::handlers::ensure_org_member(&state.db, org_id, claims.user_id()?).await?;
    let currency = crate::modules::billing::fx::org_currency(&state.db, org_id).await;
    let mut db = state.db.acquire().await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM cloud_accounts WHERE organization_id=$1 AND deleted_at IS NULL",
    )
    .bind(org_id)
    .fetch_all(&mut *db)
    .await?;
    let rows = flow_accounts(&mut db, &ids, &ids, None).await?;
    Ok(Json(
        json!({"data":{"accounts":rows,"currency":currency,"period_days":30,"as_of":chrono::Utc::now()}}),
    ))
}

/// Join each account to its own inventory and ledger. The legacy report has local
/// organization access. Workspace readers see the same CIs as the inventory page.
pub(crate) async fn flow_accounts(
    db: &mut sqlx::PgConnection,
    ids: &[Uuid],
    financial_ids: &[Uuid],
    workspace: Option<(Uuid, Uuid)>,
) -> AppResult<Vec<Value>> {
    Ok(sqlx::query_scalar(include_str!("data_flow.sql"))
        .bind(ids)
        .bind(financial_ids)
        .bind(workspace.map(|(w, _)| w))
        .bind(workspace.map(|(_, u)| u))
        .fetch_all(db)
        .await?)
}
