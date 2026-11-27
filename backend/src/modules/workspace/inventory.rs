//! The workspace directory exposes only inventory visible through an existing resource
//! permission or an authorized business deployment. Finance and operations use their own routes.
use super::*;
use crate::utils::pagination::{page_meta_json, PageQuery};
use axum::extract::Query;
use sqlx::{postgres::PgArguments, query::QueryAs};

#[derive(serde::Deserialize, Default)]
pub struct InventoryFilter {
    product_id: Option<Uuid>,
    service_id: Option<Uuid>,
    bk_set_env: Option<String>,
    cloud_account_id: Option<Uuid>,
    ci_type_id: Option<Uuid>,
    ci_id: Option<Uuid>,
    focus_ci: Option<Uuid>,
    #[serde(default)]
    q: String,
    #[serde(flatten)]
    page: PageQuery,
}

impl InventoryFilter {
    fn bind<'a, T>(
        &'a self,
        sql: &'a str,
        w: Uuid,
        u: Uuid,
    ) -> AppResult<QueryAs<'a, Postgres, T, PgArguments>>
    where
        T: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow>,
    {
        let environment = self
            .bk_set_env
            .as_deref()
            .map(|value| {
                value
                    .parse::<i16>()
                    .ok()
                    .filter(|n| (1..=3).contains(n))
                    .ok_or_else(|| AppError::Validation("Unknown Set environment".into()))
            })
            .transpose()?;
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(w)
            .bind(u)
            .bind(self.product_id)
            .bind(self.service_id)
            .bind(environment)
            .bind(self.cloud_account_id)
            .bind(self.ci_type_id)
            .bind(self.q.trim())
            .bind(self.ci_id))
    }
}
const ASSETS: &str = include_str!("inventory_assets.sql");
const LINKS: &str = include_str!("inventory_links.sql");

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/inventory",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Authorized workspace CIs filtered by business, service, Set environment and source")))]
pub async fn inventory(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<InventoryFilter>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let page = f.page.resolve(25, 100);
    let sql=format!("{ASSETS} SELECT count(*),coalesce((SELECT jsonb_agg(to_jsonb(p)-'inventory_access' ORDER BY lower(name),id)
        FROM (SELECT * FROM assets ORDER BY lower(name),id LIMIT $10 OFFSET $11) p),'[]') FROM assets");
    let (total, rows): (i64, Value) = f
        .bind(&sql, w, u)?
        .bind(page.limit)
        .bind(page.offset)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(
        json!({"data":rows,"meta":page_meta_json(total,&page)}),
    ))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/relationships",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Workspace graph of recorded service and CI relationships")))]
pub async fn relationships(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<InventoryFilter>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let sql=format!("{ASSETS}{LINKS}, nodes AS (SELECT type_id id,type_key name,type_name display_name,is_builtin,classification,count(*) ci_count FROM assets a WHERE ($10::uuid IS NULL OR a.id=$10 OR EXISTS (SELECT FROM links l WHERE l.source_id=a.id OR l.target_id=a.id)) GROUP BY 1,2,3,4,5),
        groups AS (SELECT channel,relation,kind,label,directed,source,target,count(*) AS count FROM links GROUP BY 1,2,3,4,5,6,7)
        SELECT jsonb_build_object('services',(SELECT count(DISTINCT source_id) FROM links WHERE channel='service'),'nodes',coalesce((SELECT jsonb_agg(to_jsonb(n) ORDER BY n.name,n.id) FROM nodes n),'[]'),
        'groups',coalesce((SELECT jsonb_agg(to_jsonb(g) ORDER BY g.count DESC,g.channel,g.relation,g.source,g.target) FROM groups g),'[]'))");
    let (data,): (Value,) = f
        .bind(&sql, w, u)?
        .bind(f.focus_ci)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(json!({"data":data})))
}

#[derive(serde::Deserialize)]
pub struct PairFilter {
    #[serde(flatten)]
    inventory: InventoryFilter,
    channel: String,
    relation: String,
    source: String,
    target: String,
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/relationships/instances",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Visible endpoints of a recorded workspace relationship group")))]
pub async fn pairs(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<PairFilter>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let page = f.inventory.page.resolve(25, 100);
    let sql=format!("{ASSETS}{LINKS}, matches AS (SELECT source_id,source_name,target_id,target_name FROM links WHERE (channel,relation,source,target)=($11,$12,$13,$14))
        SELECT count(*),coalesce((SELECT jsonb_agg(to_jsonb(p) ORDER BY source_name,source_id,target_name,target_id)
        FROM (SELECT * FROM matches ORDER BY source_name,source_id,target_name,target_id LIMIT $15 OFFSET $16)p),'[]') FROM matches");
    let (total, rows): (i64, Value) = f
        .inventory
        .bind(&sql, w, u)?
        .bind(f.inventory.focus_ci)
        .bind(f.channel)
        .bind(f.relation)
        .bind(f.source)
        .bind(f.target)
        .bind(page.limit)
        .bind(page.offset)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(
        json!({"data":rows,"meta":page_meta_json(total,&page)}),
    ))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/management-scopes",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Member organizations and readable source accounts for a local operation")))]
pub async fn management_scopes(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let rows:Vec<Value>=sqlx::query_scalar("WITH accounts AS MATERIALIZED (SELECT a.organization_id,a.name FROM workspace_accounts($1,$2) v JOIN cloud_accounts a ON a.id=v.account_id)
        SELECT jsonb_build_object('id',o.id,'name',o.name,'accounts',coalesce((SELECT jsonb_agg(a.name ORDER BY a.name) FROM accounts a WHERE a.organization_id=o.id),'[]'))
        FROM workspace_storage_orgs($1) s JOIN organization_members m ON (m.organization_id,m.user_id)=(s.org_id,$2) JOIN organizations o ON o.id=s.org_id ORDER BY o.name,o.id")
        .bind(w).bind(u).fetch_all(&mut *tx).await?;
    Ok(Json(json!({"data":rows})))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/search",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Search authorized workspace configuration items and logical services")))]
pub async fn search(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<InventoryFilter>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    if f.q.trim().chars().count() < 2 {
        return Ok(Json(json!({"data":{"cis":[],"services":[]}})));
    }
    let sql=format!("{ASSETS}, matches AS (
        SELECT s.id,s.name FROM workspace_catalog_access($1,$2) v JOIN workspace_catalog_services s ON (s.id,s.workspace_id)=(v.service_id,$1)
        LEFT JOIN workspace_applications a ON (a.id,a.workspace_id)=(s.application_id,$1) LEFT JOIN workspace_products p ON (p.id,p.workspace_id)=(a.product_id,$1)
        WHERE strpos(lower(concat_ws(' ',s.name,s.code,a.name,p.name)),lower($8))>0 ORDER BY lower(s.name),s.id LIMIT 12)
        SELECT jsonb_build_object('cis',coalesce((SELECT jsonb_agg(to_jsonb(c) ORDER BY lower(name),id) FROM (SELECT id,name FROM assets ORDER BY lower(name),id LIMIT 12)c),'[]'),
        'services',coalesce((SELECT jsonb_agg(to_jsonb(m) ORDER BY lower(name),id) FROM matches m),'[]'))");
    let (data,): (Value,) = f.bind(&sql, w, u)?.fetch_one(&mut *tx).await?;
    Ok(Json(json!({"data":data})))
}
