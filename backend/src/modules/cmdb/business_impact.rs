use axum::extract::{Extension, Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    dependency_perspective::{bound_traversal, traversal_arcs, traversal_error, SUBJECTS},
    relationship_overview::INDEXED_LINKS,
};
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};

#[derive(Deserialize)]
pub struct BusinessImpactQuery {
    network_mode: Option<String>,
    direction: Option<String>,
    hops: Option<i32>,
    group: Option<String>,
    distance: Option<String>,
    service_id: Option<Uuid>,
    search: Option<String>,
    #[serde(flatten)]
    pagination: PageQuery,
}

#[utoipa::path(get, path = "/api/v1/orgs/{org_id}/cis/{ci_id}/business-impact",
    params(("org_id" = Uuid, Path, description = "Environment"), ("ci_id" = Uuid, Path, description = "Configuration item"),
           ("network_mode" = Option<String>, Query, description = "raw (default) or forwarding"),
           ("direction" = Option<String>, Query, description = "Traversal semantics from a service: downstream, upstream or both"),
           ("hops" = Option<i32>, Query, description = "Maximum CI hops, 0–4"), ("distance" = Option<String>, Query, description = "all, direct or indirect"),
           ("group" = Option<String>, Query, description = "service or deployment"), ("service_id" = Option<Uuid>, Query, description = "Restrict deployments to a logical service"),
           ("search" = Option<String>, Query, description = "Deployment or catalog name"), ("page" = Option<i64>, Query, description = "Page number"),
           ("per_page" = Option<i64>, Query, description = "Page size")),
    responses((status = 200, description = "Reachable services and deployments and their shortest evidence paths"), (status = 404, description = "CI missing from the selected environment")),
    security(("bearer_auth" = [])), tag = "cmdb")]
pub async fn business_impact(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, ci)): Path<(Uuid, Uuid)>,
    Query(q): Query<BusinessImpactQuery>,
) -> AppResult<Json<Value>> {
    super::analytics_handlers::ensure_org_member(&state.db, org, claims.user_id()?).await?;
    let mut tx = super::scoped_read::begin(&state.db, org, claims.user_id()?).await?;
    bound_traversal(&mut tx).await?;
    let direction = q.direction.as_deref().unwrap_or("downstream");
    let hops = q.hops.unwrap_or(2);
    let group = q.group.as_deref().unwrap_or("service");
    let distance = q.distance.as_deref().unwrap_or("all");
    if !(0..=4).contains(&hops)
        || !matches!(direction, "downstream" | "upstream" | "both")
        || !matches!(group, "service" | "deployment")
        || !matches!(distance, "all" | "direct" | "indirect")
        || (q.service_id.is_some() && group != "deployment")
    {
        return Err(AppError::Validation(
            "Invalid business impact filters".into(),
        ));
    }
    let bounds = q.pagination.resolve(20, 100);
    let impact = include_str!("business_impact.sql");
    let arcs = traversal_arcs(q.network_mode.as_deref(), true)?;
    let sql = format!("{INDEXED_LINKS}, {SUBJECTS}, {arcs}, {impact}");
    let (total, data): (i64, Value) = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(org)
        .bind("service")
        .bind(ci)
        .bind(direction)
        .bind(hops)
        .bind(group)
        .bind(distance)
        .bind(q.service_id)
        .bind(q.search.as_deref().unwrap_or("").trim())
        .bind(bounds.limit)
        .bind(bounds.offset)
        .fetch_optional(&mut *tx)
        .await
        .map_err(traversal_error)?
        .ok_or_else(|| AppError::NotFound("Configuration item".into()))?;
    Ok(Json(
        json!({"data":data, "meta":page_meta_json(total,&bounds)}),
    ))
}
