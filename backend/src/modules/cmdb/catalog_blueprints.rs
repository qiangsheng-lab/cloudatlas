//! Custom directory levels overlay the shared catalog. Cluster revisions pin real deployment templates.
use super::{catalog, scoped_read, template_revisions::writer};
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::{
    extract::{Extension, Path, State},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

mod cluster;
pub use cluster::*;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/orgs/{org_id}/catalog/hierarchy",
            get(hierarchy).put(save_hierarchy),
        )
        .route(
            "/api/v1/orgs/{org_id}/cmdb/cluster-templates",
            get(templates).post(create_template),
        )
        .route(
            "/api/v1/orgs/{org_id}/cmdb/cluster-templates/{id}/revisions",
            get(revisions).post(publish),
        )
        .route(
            "/api/v1/orgs/{org_id}/cmdb/cluster-templates/{id}/revisions/{revision}/preview",
            post(preview),
        )
        .route(
            "/api/v1/orgs/{org_id}/cmdb/cluster-templates/{id}/revisions/{revision}/apply",
            post(apply),
        )
}
fn invalid(s: &str) -> AppError {
    AppError::Validation(s.into())
}
fn absent() -> AppError {
    AppError::NotFound("Record unavailable in this environment".into())
}
fn conflict(s: &str) -> AppError {
    AppError::Conflict(s.into())
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && s == s.trim()
        && s.chars().count() <= 160
        && !s.chars().any(char::is_control)
}
struct AuditTarget<'a> {
    kind: &'a str,
    id: Uuid,
    name: &'a str,
}
async fn audit(
    conn: &mut PgConnection,
    org: Uuid,
    user: Uuid,
    target: AuditTarget<'_>,
    action: &str,
    changes: Value,
) -> AppResult<()> {
    sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,source,operation,resource_type,resource_id,resource_name,field_changes) VALUES($1,$2,'user',$3,$4,$5,$6,$7)")
        .bind(org)
        .bind(user)
        .bind(action)
        .bind(target.kind)
        .bind(target.id.to_string())
        .bind(target.name)
        .bind(changes)
        .execute(conn)
        .await?;
    Ok(())
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Level {
    id: Uuid,
    name: String,
    boundary: String,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Node {
    id: Uuid,
    name: String,
    level_id: Uuid,
    anchor_id: Uuid,
    parent_id: Option<Uuid>,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Placement {
    node_id: Uuid,
    child_id: Uuid,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Hierarchy {
    version: i64,
    levels: Vec<Level>,
    nodes: Vec<Node>,
    placements: Vec<Placement>,
}

pub(super) async fn read_layout(conn: &mut PgConnection, ws: Uuid) -> AppResult<Value> {
    let data=sqlx::query_scalar("SELECT jsonb_build_object('version',coalesce(h.version,0),'levels',coalesce((SELECT jsonb_agg(l ORDER BY ord) FROM jsonb_array_elements(h.layout->'levels') WITH ORDINALITY ls(l,ord)
 WHERE current_schema()<>'cmdb_scoped' OR EXISTS(SELECT FROM cmdb_catalog_nodes n WHERE n.workspace_id=$1 AND n.level_id=(l->>'id')::uuid)),'[]'),
 'nodes',coalesce((SELECT jsonb_agg(to_jsonb(n)-'workspace_id' ORDER BY n.name,n.id) FROM cmdb_catalog_nodes n WHERE n.workspace_id=$1),'[]'),
 'placements',coalesce((SELECT jsonb_agg(jsonb_build_object('node_id',node_id,'child_id',child_id) ORDER BY child_id) FROM cmdb_catalog_placements WHERE workspace_id=$1),'[]'))
 FROM (SELECT $1::uuid AS workspace_id) w LEFT JOIN cmdb_catalog_hierarchies h USING(workspace_id)").bind(ws).fetch_one(conn).await?;
    Ok(data)
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/catalog/hierarchy",params(("org_id"=Uuid,Path,description="Environment organization")),tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Visible configurable catalog levels, nodes and placements")))]
pub async fn hierarchy(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let ws = sqlx::query_scalar(
        "SELECT workspace_id FROM workspace_environments WHERE organization_id=$1",
    )
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(absent)?;
    Ok(Json(json!({"data":read_layout(&mut tx,ws).await?})))
}
async fn validate_layout(conn: &mut PgConnection, ws: Uuid, b: &Hierarchy) -> AppResult<()> {
    if b.levels.len() > 24 || b.nodes.len() > 1000 || b.placements.len() > 5000 {
        return Err(invalid("Catalog hierarchy limit exceeded"));
    }
    let mut levels = HashMap::new();
    let mut previous = HashMap::new();
    let mut names = HashSet::new();
    for l in &b.levels {
        if !matches!(
            l.boundary.as_str(),
            "team_product" | "product_application" | "application_service"
        ) || !valid_name(&l.name)
            || !names.insert((&l.boundary, l.name.to_lowercase()))
            || levels
                .insert(
                    l.id,
                    (&l.boundary, previous.insert(l.boundary.clone(), l.id)),
                )
                .is_some()
        {
            return Err(invalid("Invalid or duplicate level"));
        }
    }
    let refs:Vec<(Uuid,String)>=sqlx::query_as("SELECT id,'team_product' FROM workspace_teams WHERE workspace_id=$1 UNION ALL SELECT id,'product_application' FROM workspace_products WHERE workspace_id=$1 UNION ALL SELECT id,'application_service' FROM workspace_applications WHERE workspace_id=$1").bind(ws).fetch_all(&mut *conn).await?;
    let anchors: HashSet<_> = refs.into_iter().collect();
    let nodes: HashMap<_, _> = b.nodes.iter().map(|n| (n.id, n)).collect();
    if nodes.len() != b.nodes.len() {
        return Err(invalid("Duplicate directory node"));
    }
    let mut names = HashSet::new();
    for n in &b.nodes {
        let (boundary, prior) = levels
            .get(&n.level_id)
            .ok_or_else(|| invalid("Unknown level"))?;
        if !valid_name(&n.name)
            || !names.insert((n.anchor_id, n.parent_id, n.name.to_lowercase()))
            || !anchors.contains(&(n.anchor_id, (*boundary).clone()))
        {
            return Err(invalid(
                "Invalid or duplicate node or missing canonical parent",
            ));
        }
        let parent = n.parent_id.and_then(|p| nodes.get(&p));
        if n.parent_id.is_some() != parent.is_some()
            || parent.map(|p| p.level_id) != *prior
            || parent.is_some_and(|p| p.anchor_id != n.anchor_id)
        {
            return Err(invalid(
                "Node parents must belong to the preceding level under the same catalog parent",
            ));
        }
    }
    let edges: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT anchor_id,child_id,boundary FROM cmdb_catalog_edges WHERE workspace_id=$1",
    )
    .bind(ws)
    .fetch_all(conn)
    .await?;
    let edges: HashSet<_> = edges.into_iter().collect();
    let mut placed = HashSet::new();
    for p in &b.placements {
        let n = nodes
            .get(&p.node_id)
            .ok_or_else(|| invalid("Unknown placement node"))?;
        let (boundary, _) = levels
            .get(&n.level_id)
            .ok_or_else(|| invalid("Missing level"))?;
        if !placed.insert((boundary, p.child_id))
            || !edges.contains(&(n.anchor_id, p.child_id, (*boundary).clone()))
        {
            return Err(invalid(
                "A catalog child can appear once and must retain its canonical parent",
            ));
        }
    }
    Ok(())
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/catalog/hierarchy",params(("org_id"=Uuid,Path,description="Environment organization")),tag="cmdb",security(("bearer_auth"=[])),request_body=Hierarchy,responses((status=200,description="Saved workspace catalog overlay"),(status=409,description="Version changed")))]
pub async fn save_hierarchy(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<Hierarchy>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    writer(&s.db, org, u).await?;
    let ws = catalog::editor(&s.db, org, u).await?;
    let mut tx = s.db.begin().await?;
    sqlx::query("SELECT id FROM business_workspaces WHERE id=$1 FOR UPDATE")
        .bind(ws)
        .execute(&mut *tx)
        .await?;
    let current: Option<i64> =
        sqlx::query_scalar("SELECT version FROM cmdb_catalog_hierarchies WHERE workspace_id=$1")
            .bind(ws)
            .fetch_optional(&mut *tx)
            .await?;
    if current.unwrap_or(0) != b.version {
        return Err(conflict("Directory layout changed; refresh before saving"));
    }
    validate_layout(&mut tx, ws, &b).await?;
    let version = b.version + 1;
    sqlx::query("INSERT INTO cmdb_catalog_hierarchies(workspace_id,version,layout) VALUES($1,$2,$3) ON CONFLICT(workspace_id) DO UPDATE SET version=excluded.version,layout=excluded.layout,updated_at=now()").bind(ws).bind(version).bind(json!(b)).execute(&mut *tx).await?;
    audit(
        &mut tx,
        org,
        u,
        AuditTarget {
            kind: "catalog_hierarchy",
            id: ws,
            name: "Catalog hierarchy",
        },
        "update",
        json!({"version":version,"levels":b.levels.len(),"nodes":b.nodes.len(),"placements":b.placements.len()}),
    )
    .await?;
    let data = read_layout(&mut tx, ws).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":data})))
}
