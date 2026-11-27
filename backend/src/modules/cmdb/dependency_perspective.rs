use axum::extract::{Extension, Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::relationship_overview::LINKS;
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};

pub(super) const SUBJECTS: &str = include_str!("perspective_subjects.sql");
const ARCS: &str = concat!("arcs AS ", include_str!("perspective_arcs.sql"));
pub(super) const INDEXED_ARCS: &str = concat!(
    "arcs AS NOT MATERIALIZED ",
    include_str!("perspective_arcs.sql")
);
pub(super) fn traversal_arcs(mode: Option<&str>, indexed: bool) -> AppResult<String> {
    let arcs = if indexed { INDEXED_ARCS } else { ARCS };
    match mode.unwrap_or("raw") {
        "raw" => Ok(arcs.to_owned()),
        "forwarding" => Ok(format!("network_links AS NOT MATERIALIZED (
            SELECT l.* FROM links l WHERE l.kind<>'registered_backend' OR
            EXISTS (SELECT FROM ci_network_members m JOIN cis dst ON dst.id=m.target_ci_id AND dst.organization_id=$1
                AND dst.deleted_at IS NULL AND dst.lifecycle_state::text NOT IN ('retired','terminated')
                WHERE m.edge_id=l.id AND m.lb_ci_id=l.source_id AND m.target_ci_id=l.target_id
                  AND m.resolution='resolved' AND m.status='confirmed' AND m.forwarding)
        ), {}",arcs.replace("FROM links","FROM network_links"))),
        _ => Err(AppError::Validation("Unknown network_mode; use raw or forwarding".into())),
    }
}
const DEPENDENCIES: &str = include_str!("perspective_dependencies.sql");

/// Bound the recursive search while preserving a shorter operator-configured server timeout.
pub(super) async fn bound_traversal(db: &mut sqlx::PgConnection) -> AppResult<()> {
    sqlx::query(
        "SELECT set_config('statement_timeout','8000ms',true) FROM pg_settings
        WHERE name='statement_timeout' AND (setting::bigint=0 OR setting::bigint>8000)",
    )
    .execute(db)
    .await?;
    Ok(())
}

pub(super) fn traversal_error(err: sqlx::Error) -> AppError {
    if err
        .as_database_error()
        .is_some_and(|e| e.code().as_deref() == Some("57014"))
    {
        AppError::Structured(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "TOPOLOGY_QUERY_TIMEOUT".into(),
            "The relationship query timed out. Reduce its hop limit and try again.".into(),
            Value::Null,
        )
    } else {
        AppError::Database(err)
    }
}

#[derive(Deserialize)]
pub struct SubjectQuery {
    by: String,
}

fn validate_dimension(by: &str) -> AppResult<()> {
    match by {
        "service" | "application" | "product" | "team" | "deployment" | "set" | "node" => Ok(()),
        _ => Err(AppError::Validation("Unknown perspective dimension".into())),
    }
}

#[utoipa::path(get, path = "/api/v1/orgs/{org_id}/cmdb/relationship-overview/subjects",
    params(("org_id" = Uuid, Path, description = "Environment organization"),
           ("by" = String, Query, description = "service, application, product, team, deployment or set")),
    responses((status = 200, description = "Catalog subjects with active deployment counts for this environment")),
    security(("bearer_auth" = [])), tag = "cmdb")]
pub async fn subjects(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Query(q): Query<SubjectQuery>,
) -> AppResult<Json<Value>> {
    let mut tx = super::scoped_read::begin(&state.db, org_id, claims.user_id()?).await?;
    validate_dimension(&q.by)?;
    let sql = format!(
        "WITH {SUBJECTS}
        SELECT COALESCE(jsonb_agg(to_jsonb(o) ORDER BY lower(o.name), o.id), '[]') FROM (
            SELECT s.id, s.name, s.code, count(d.id) AS deployments FROM subjects s
            LEFT JOIN local_deployments d ON d.subject_id = s.id GROUP BY s.id, s.name, s.code
        ) o"
    );
    let data: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(org_id)
        .bind(q.by)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
pub struct DependencyQuery {
    network_mode: Option<String>,
    by: String,
    subject: Uuid,
    direction: Option<String>,
    hops: Option<i32>,
    ci_type_id: Option<Uuid>,
    distance: Option<String>,
    search: Option<String>,
    #[serde(flatten)]
    pagination: PageQuery,
}

#[utoipa::path(get, path = "/api/v1/orgs/{org_id}/cmdb/relationship-overview/dependencies",
    params(("org_id" = Uuid, Path, description = "Environment organization"),
           ("by" = String, Query, description = "service, application, product, team, deployment or set"),
           ("subject" = Uuid, Query, description = "ID in the selected dimension"),
           ("direction" = Option<String>, Query, description = "downstream (default), upstream or both"),
           ("network_mode" = Option<String>, Query, description = "raw (default) or forwarding"),
           ("hops" = Option<i32>, Query, description = "CI hops after a direct service binding, 0 to 4 (default 2)"),
           ("ci_type_id" = Option<Uuid>, Query, description = "Result CI type"),
           ("distance" = Option<String>, Query, description = "all, direct or indirect"),
           ("search" = Option<String>, Query, description = "CI name or resource identifier"),
           ("page" = Option<i64>, Query, description = "Page number"), ("per_page" = Option<i64>, Query, description = "Page size")),
    responses((status = 200, description = "Scoped relationship groups, unique CI counts, and paginated CIs with one shortest recorded path each"),
              (status = 404, description = "Unknown subject in this scope")),
    security(("bearer_auth" = [])), tag = "cmdb")]
pub async fn dependencies(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Query(q): Query<DependencyQuery>,
) -> AppResult<Json<Value>> {
    let mut tx = super::scoped_read::begin(&state.db, org_id, claims.user_id()?).await?;
    validate_dimension(&q.by)?;
    bound_traversal(&mut tx).await?;
    let direction = q.direction.as_deref().unwrap_or("downstream");
    let hops = q.hops.unwrap_or(2);
    let distance = q.distance.as_deref().unwrap_or("all");
    if !matches!(direction, "upstream" | "downstream" | "both")
        || !(0..=4).contains(&hops)
        || !matches!(distance, "all" | "direct" | "indirect")
    {
        return Err(AppError::Validation(
            "Invalid direction, hop limit or distance filter".into(),
        ));
    }
    let bounds = q.pagination.resolve(12, 100);
    let arcs = traversal_arcs(q.network_mode.as_deref(), false)?;
    let sql = format!("{LINKS}, {SUBJECTS}, {arcs}, {DEPENDENCIES}");
    let (total, data): (i64, Value) = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(org_id)
        .bind(q.by)
        .bind(q.subject)
        .bind(direction)
        .bind(hops)
        .bind(q.ci_type_id)
        .bind(distance)
        .bind(q.search.as_deref().unwrap_or("").trim())
        .bind(bounds.limit)
        .bind(bounds.offset)
        .fetch_optional(&mut *tx)
        .await
        .map_err(traversal_error)?
        .ok_or_else(|| AppError::NotFound("Perspective subject".into()))?;
    Ok(Json(
        json!({ "data": data, "meta": page_meta_json(total, &bounds) }),
    ))
}
