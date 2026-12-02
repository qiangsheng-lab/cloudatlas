use super::{finance::Scope, *};
use crate::modules::{
    recommendation::{dto::RecommendationListQuery, handlers as findings},
    resources::handlers::{self, ResourceQuery},
};
use axum::extract::Query;

#[derive(serde::Deserialize)]
pub struct AccountFilter {
    cloud_account_id: Option<Uuid>,
    currency: Option<String>,
}

pub(super) async fn local_sources(db: &mut PgConnection, w: Uuid, u: Uuid) -> AppResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT org.organization_id FROM workspace_organizations org
        JOIN organization_members m ON m.organization_id=org.organization_id AND m.user_id=$2
        WHERE org.workspace_id=$1 AND NOT EXISTS(SELECT FROM cmdb_business_readers b
            WHERE (b.organization_id,b.user_id)=(org.organization_id,$2))",
    )
    .bind(w)
    .bind(u)
    .fetch_all(db)
    .await?)
}

fn project(row: &mut Value, local: &[Uuid], resource: bool) {
    let member = row["organization_id"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .is_some_and(|id| local.contains(&id));
    row["local_access"] = json!(member);
    if !member {
        if let Some(uses) = row.get_mut("project_uses").and_then(Value::as_array_mut) {
            for usage in uses {
                if let Some(object) = usage.as_object_mut() {
                    object.remove("database_names");
                }
            }
        }
        if let Some(object) = row.as_object_mut() {
            if resource {
                for key in [
                    "meta",
                    "tags",
                    "pool_id",
                    "recommendations",
                    "dismissed_recs",
                ] {
                    object.remove(key);
                }
            } else if let Some(details) = object.get_mut("details").and_then(Value::as_object_mut) {
                details.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "resource_name"
                            | "resource_type"
                            | "billing_evidence"
                            | "bill_days"
                            | "confidence"
                            | "currency"
                    )
                });
            }
        }
    }
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/resources",tag="resources",security(("bearer_auth"=[])),responses((status=200,description="Inventory with charge and team evidence for financially readable accounts")))]
pub async fn resources(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<AccountFilter>,
    Query(q): Query<ResourceQuery>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let scope = Scope::load(&mut tx, w, u, f.cloud_account_id, f.currency.as_deref()).await?;
    let local = local_sources(&mut tx, w, u).await?;
    let mut data = handlers::list_scoped(&mut tx, &scope.ids, &scope.currency, q).await?;
    if let Some(rows) = data["data"].as_array_mut() {
        for row in rows {
            project(row, &local, true);
        }
    }
    Ok(Json(data))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/resources/{id}",tag="resources",security(("bearer_auth"=[])),responses((status=200,description="Account-scoped resource and daily matched charges"),(status=404,description="Resource unavailable")))]
pub async fn resource(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Query(f): Query<AccountFilter>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let scope = Scope::load(&mut tx, w, u, f.cloud_account_id, f.currency.as_deref()).await?;
    let local = local_sources(&mut tx, w, u).await?;
    let mut row = handlers::detail_scoped(&mut tx, &scope.ids, &scope.currency, id).await?;
    project(&mut row, &local, true);
    Ok(Json(json!({"data":row})))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/recommendations",tag="recommendations",
    params(("category" = Option<String>, Query, description = "Filter the paged list by all, idle, rightsizing, storage, security, commitment, or other")),
    security(("bearer_auth"=[])),responses((status=200,description="Paged findings with matched total and category counts and amounts for financially readable accounts")))]
pub async fn recommendations(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<AccountFilter>,
    Query(q): Query<RecommendationListQuery>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let scope = Scope::load(&mut tx, w, u, f.cloud_account_id, f.currency.as_deref()).await?;
    let local = local_sources(&mut tx, w, u).await?;
    let mut data =
        findings::list_scoped(&mut tx, None, &scope.ids, &scope.currency, q, None).await?;
    if let Some(rows) = data["data"].as_array_mut() {
        for row in rows {
            project(row, &local, false);
        }
    }
    Ok(Json(data))
}
