use axum::extract::{Extension, Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    error::AppResult,
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};

macro_rules! scoped_links {
    ($hint:literal) => {
        concat!(
            include_str!("topology_assets.sql"),
            ", links AS ",
            $hint,
            include_str!("topology_links.sql")
        )
    };
}
// The overview reuses all links; point lookups push endpoint predicates into each UNION branch.
pub(super) const LINKS: &str = scoped_links!("");
pub(super) const INDEXED_LINKS: &str = scoped_links!("NOT MATERIALIZED ");

#[utoipa::path(get, path = "/api/v1/orgs/{org_id}/cmdb/relationship-overview",
    params(("org_id" = Uuid, Path, description = "Environment organization")),
    responses((status = 200, description = "All recorded relationship groups and active services in this environment")),
    security(("bearer_auth" = [])), tag = "cmdb")]
pub async fn overview(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let mut tx = super::scoped_read::begin(&state.db, org_id, claims.user_id()?).await?;
    let sql = format!("{LINKS}
        SELECT (SELECT count(*) FROM services WHERE organization_id = $1 AND deleted_at IS NULL),
               (SELECT COALESCE(jsonb_agg(to_jsonb(n) ORDER BY n.name, n.id), '[]'::jsonb)
                FROM (SELECT t.id, t.name, t.display_name, t.is_builtin, cl.name AS classification, count(*) AS ci_count
                      FROM assets a JOIN ci_types t ON t.id = a.ci_type_id
                      LEFT JOIN ci_classifications cl ON cl.id = t.classification_id
                          AND (cl.organization_id IS NULL OR cl.organization_id = $1)
                      GROUP BY t.id, cl.name) n),
               COALESCE(jsonb_agg(to_jsonb(g) ORDER BY g.count DESC, g.channel, g.source, g.target, g.relation), '[]'::jsonb)
        FROM (SELECT channel, relation, kind, label, directed, source, target, count(*) AS count
              FROM links GROUP BY channel, relation, kind, label, directed, source, target) g");
    let (services, nodes, groups): (i64, Value, Value) =
        sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(org_id)
            .fetch_one(&mut *tx)
            .await?;
    Ok(Json(
        json!({ "data": { "services": services, "nodes": nodes, "groups": groups } }),
    ))
}

#[derive(Deserialize)]
pub struct GroupQuery {
    channel: String,
    relation: String,
    source: String,
    target: String,
    #[serde(flatten)]
    pagination: PageQuery,
}

#[utoipa::path(get, path = "/api/v1/orgs/{org_id}/cmdb/relationship-overview/instances",
    params(("org_id" = Uuid, Path, description = "Environment organization"),
           ("channel" = String, Query, description = "Relationship source"),
           ("relation" = String, Query, description = "Definition ID, parent, or service role"),
           ("source" = String, Query, description = "Source type"), ("target" = String, Query, description = "Target type"),
           ("page" = Option<i64>, Query, description = "Page number"), ("per_page" = Option<i64>, Query, description = "Page size")),
    responses((status = 200, description = "Recorded endpoint pairs in the selected group")),
    security(("bearer_auth" = [])), tag = "cmdb")]
pub async fn instances(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Query(q): Query<GroupQuery>,
) -> AppResult<Json<Value>> {
    let mut tx = super::scoped_read::begin(&state.db, org_id, claims.user_id()?).await?;
    let bounds = q.pagination.resolve(10, 100);
    let sql = format!("{LINKS}, matches AS (
            SELECT id, source_id, source_name, target_id, target_name FROM links
            WHERE channel = $2 AND relation = $3 AND source = $4 AND target = $5
        ) SELECT (SELECT count(*) FROM matches),
                 COALESCE(jsonb_agg(to_jsonb(p) ORDER BY p.source_name, p.target_name, p.id), '[]'::jsonb)
          FROM (SELECT * FROM matches ORDER BY source_name, target_name, id LIMIT $6 OFFSET $7) p");
    let (total, pairs): (i64, Value) = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(org_id)
        .bind(q.channel)
        .bind(q.relation)
        .bind(q.source)
        .bind(q.target)
        .bind(bounds.limit)
        .bind(bounds.offset)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(
        json!({ "data": pairs, "meta": page_meta_json(total, &bounds) }),
    ))
}
