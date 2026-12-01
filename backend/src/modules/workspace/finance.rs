//! Account-authorized financial queries. Each report uses one authorization snapshot and one currency.
use super::*;
use crate::modules::billing::aws_cur::invoice_evidence;
use crate::modules::expense::{commitments, handlers::forecast_series};
use crate::utils::pagination::{page_meta_json, PageQuery};
use axum::{
    body::Body,
    extract::Query,
    http::header,
    response::{IntoResponse, Response},
};
use chrono::{Days, NaiveDate, Utc};
use futures_util::TryStreamExt;
use sqlx::{postgres::PgArguments, query::QueryScalar, Row};

#[derive(sqlx::FromRow, serde::Serialize)]
pub(super) struct ExpenseAccount {
    id: Uuid,
    name: String,
    provider: String,
    currency: String,
    #[serde(skip)]
    org_id: Uuid,
}

async fn readable(db: &mut PgConnection, w: Uuid, user: Uuid) -> AppResult<Vec<ExpenseAccount>> {
    Ok(sqlx::query_as(
        "SELECT s.id,s.name,s.currency,s.org_id,a.provider::text
           FROM workspace_expense_accounts($1,$2) s
           JOIN cloud_accounts a ON (a.id,a.organization_id)=(s.id,s.org_id)
           ORDER BY lower(s.name),s.id",
    )
    .bind(w)
    .bind(user)
    .fetch_all(db)
    .await?)
}

/// Rightsizing uses USD estimates for every cluster. Billing currencies do not partition this report.
pub(crate) async fn rightsizing_clusters(
    state: &AppState,
    workspace: Uuid,
    user: Uuid,
) -> AppResult<(Transaction<'static, Postgres>, Vec<Uuid>)> {
    let mut tx = transaction(state, workspace, user, false).await?;
    let accounts: Vec<Uuid> = readable(&mut tx, workspace, user)
        .await?
        .into_iter()
        .map(|a| a.id)
        .collect();
    let local = resource_costs::local_sources(&mut tx, workspace, user).await?;
    if accounts.is_empty() && local.is_empty() {
        return Err(AppError::Forbidden(
            "Financial read access required for rightsizing".into(),
        ));
    }
    let clusters = sqlx::query_scalar(
        "SELECT c.id FROM k8s_clusters c
         JOIN cloud_accounts a ON (a.id,a.organization_id)=(c.cloud_account_id,c.organization_id)
         WHERE a.workspace_id=$1 AND a.id=ANY($2)
         UNION ALL
         SELECT c.id FROM k8s_clusters c WHERE c.cloud_account_id IS NULL AND c.organization_id=ANY($3)",
    )
    .bind(workspace)
    .bind(&accounts)
    .bind(&local)
    .fetch_all(&mut *tx)
    .await?;
    Ok((tx, clusters))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/expense-accounts",tag="expenses",security(("bearer_auth"=[])),responses((status=200,description="Cloud accounts with financial read access")))]
pub async fn accounts(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    Ok(Json(json!({"data":readable(&mut tx,w,user).await?})))
}

pub(super) struct Scope {
    pub ids: Vec<Uuid>,
    pub currency: String,
}
impl Scope {
    pub async fn load(
        db: &mut PgConnection,
        w: Uuid,
        user: Uuid,
        account: Option<Uuid>,
        currency: Option<&str>,
    ) -> AppResult<Self> {
        let all = readable(db, w, user).await?;
        let eligible: Vec<_> = all
            .iter()
            .filter(|a| account.is_none_or(|id| a.id == id))
            .collect();
        let first = eligible.first().ok_or_else(|| {
            AppError::Forbidden("Financial read access required for this account".into())
        })?;
        let currency = currency.unwrap_or(&first.currency);
        let ids: Vec<_> = eligible
            .iter()
            .filter(|a| a.currency == currency)
            .map(|a| a.id)
            .collect();
        if ids.is_empty() {
            return Err(AppError::Validation(
                "Select a reporting currency available for these accounts".into(),
            ));
        }
        Ok(Self {
            ids,
            currency: currency.to_owned(),
        })
    }
}
#[derive(Default, serde::Deserialize)]
pub struct Filter {
    pub cloud_account_id: Option<Uuid>,
    pub currency: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    pub resource_type: Option<String>,
    pub cloud_region: Option<String>,
    pub pool_id: Option<Uuid>,
    pub days: Option<i64>,
    pub basis: Option<String>,
    pub month: Option<String>,
    #[serde(flatten)]
    pub page: PageQuery,
}
impl Filter {
    fn period(&self) -> AppResult<(NaiveDate, NaiveDate)> {
        let end = self.end_date.unwrap_or_else(|| Utc::now().date_naive());
        let start = self
            .start_date
            .or_else(|| end.checked_sub_days(Days::new(29)))
            .ok_or_else(|| AppError::Validation("Invalid period".into()))?;
        if start > end {
            return Err(AppError::Validation(
                "Start date must precede end date".into(),
            ));
        }
        Ok((start, end))
    }
}
// Account UUIDs come exclusively from Scope::load. Match the stored organization as well
// as the account, including for historical data that predates composite source constraints.
const LEDGER:&str="WITH ledger AS NOT MATERIALIZED (
    SELECT e.*,a.name AS account_name FROM expenses e JOIN cloud_accounts a ON (a.id,a.organization_id)=(e.cloud_account_id,e.organization_id)
    WHERE a.id=ANY($1) AND e.currency=$2 AND e.date BETWEEN $3 AND $4
      AND ($5::text IS NULL OR e.resource_type::text=$5) AND ($6::text IS NULL OR coalesce(e.cloud_region,'global')=$6)
      AND ($7::uuid IS NULL OR e.pool_id=$7)
)";
struct Ledger<'a> {
    scope: Scope,
    filter: &'a Filter,
    start: NaiveDate,
    end: NaiveDate,
}
impl<'a> Ledger<'a> {
    async fn new(
        db: &mut PgConnection,
        w: Uuid,
        user: Uuid,
        filter: &'a Filter,
    ) -> AppResult<Self> {
        let (start, end) = filter.period()?;
        let scope = Scope::load(
            db,
            w,
            user,
            filter.cloud_account_id,
            filter.currency.as_deref(),
        )
        .await?;
        Ok(Self {
            scope,
            filter,
            start,
            end,
        })
    }
    fn query<'q>(&'q self, sql: &'q str) -> QueryScalar<'q, Postgres, Value, PgArguments> {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(&self.scope.ids)
            .bind(&self.scope.currency)
            .bind(self.start)
            .bind(self.end)
            .bind(&self.filter.resource_type)
            .bind(&self.filter.cloud_region)
            .bind(self.filter.pool_id)
    }
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/expenses",tag="expenses",security(("bearer_auth"=[])),responses((status=200,description="Workspace expense rows and matched count")))]
pub async fn list(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<Filter>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let l = Ledger::new(&mut tx, w, user, &f).await?;
    let page = f.page.resolve(50, 200);
    let sql=format!("{LEDGER}, page AS (SELECT * FROM ledger ORDER BY date DESC,cost DESC,id LIMIT $8 OFFSET $9)
       SELECT jsonb_build_object('items',coalesce((SELECT jsonb_agg(to_jsonb(p) ORDER BY date DESC,cost DESC,id) FROM page p),'[]'),
                                 'total',(SELECT count(*) FROM ledger))");
    let mut v = l
        .query(&sql)
        .bind(page.limit)
        .bind(page.offset)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(
        json!({"data":v["items"].take(),"meta":page_meta_json(v["total"].as_i64().unwrap_or_default(),&page)}),
    ))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/expenses/{report}",tag="expenses",security(("bearer_auth"=[])),responses((status=200,description="Account-filtered workspace financial analysis")))]
pub async fn report(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, report)): Path<(Uuid, String)>,
    Query(f): Query<Filter>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    if report == "cur-invoices" {
        let account_id = f
            .cloud_account_id
            .ok_or_else(|| AppError::Validation("Select the source AWS account".into()))?;
        let month = f.month.as_deref().ok_or_else(|| {
            AppError::Validation("Select a billing month in YYYY-MM format".into())
        })?;
        let account = readable(&mut tx, w, user)
            .await?
            .into_iter()
            .find(|account| account.id == account_id)
            .ok_or_else(|| {
                AppError::Forbidden("Financial read access required for this account".into())
            })?;
        let result = invoice_evidence(&mut tx, account.org_id, account.id, month).await?;
        return Ok(Json(json!({"data":result})));
    }
    let mut l = Ledger::new(&mut tx, w, user, &f).await?;
    if report == "ri-coverage" {
        let dimension_filtered =
            f.resource_type.is_some() || f.cloud_region.is_some() || f.pool_id.is_some();
        return Ok(Json(
            commitments::report(
                &mut tx,
                &l.scope.ids,
                l.start,
                l.end,
                dimension_filtered,
                f.basis.as_deref(),
            )
            .await?,
        ));
    }
    if report == "anomalies" {
        let baseline = l
            .end
            .checked_sub_days(Days::new(29))
            .ok_or_else(|| AppError::Validation("Invalid comparison period".into()))?;
        let scan_days = f.days.unwrap_or(14).clamp(1, 30) as u64;
        let scan_start = l.start.max(
            l.end
                .checked_sub_days(Days::new(scan_days - 1))
                .unwrap_or(baseline),
        );
        l.start = baseline;
        let sql = format!("{LEDGER} {}", include_str!("expense_anomalies.sql"));
        let anomalies = l.query(&sql).bind(scan_start).fetch_one(&mut *tx).await?;
        return Ok(Json(json!({"anomalies":anomalies})));
    }
    let statement = match report.as_str() {
        "summary"=>"SELECT jsonb_build_object('total_cost',coalesce(sum(cost),0),'resource_count',count(DISTINCT (cloud_account_id,cloud_resource_id)),'currency',$2::text) FROM ledger",
        "trend"|"forecast"=>"SELECT coalesce(jsonb_agg(to_jsonb(s) ORDER BY date),'[]') FROM (SELECT date,sum(cost) cost FROM ledger GROUP BY date) s",
        "by-service"=>"SELECT coalesce(jsonb_agg(to_jsonb(s) ORDER BY cost DESC,service_name),'[]') FROM (SELECT coalesce(service_name,'Unknown') service_name,sum(cost) cost FROM ledger GROUP BY 1) s",
        "by-region"=>"SELECT coalesce(jsonb_agg(to_jsonb(s) ORDER BY cost DESC,region),'[]') FROM (SELECT coalesce(cloud_region,'global') region,sum(cost) cost FROM ledger GROUP BY 1) s",
        "by-cloud"=>"SELECT coalesce(jsonb_agg(to_jsonb(s) ORDER BY cost DESC,cloud_account_id),'[]') FROM (SELECT cloud_account_id,account_name,sum(cost) cost FROM ledger GROUP BY 1,2) s",
        "by-pool"=>"SELECT coalesce(jsonb_agg(to_jsonb(s) ORDER BY cost DESC,pool_id),'[]') FROM (SELECT e.pool_id,p.name pool_name,sum(e.cost) cost FROM ledger e LEFT JOIN pools p ON (p.id,p.organization_id)=(e.pool_id,e.organization_id) GROUP BY 1,2) s",
        "top-resources"=>"SELECT coalesce(jsonb_agg(to_jsonb(s) ORDER BY total_cost DESC,cloud_account_id,cloud_resource_id),'[]') FROM
          (SELECT e.cloud_account_id,e.cloud_resource_id,max(e.resource_name) resource_name,max(e.resource_type::text) resource_type,sum(e.cost) total_cost,max(p.name) pool_name
           FROM ledger e LEFT JOIN pools p ON (p.id,p.organization_id)=(e.pool_id,e.organization_id) GROUP BY 1,2 ORDER BY total_cost DESC,1,2 LIMIT 10) s",
        "by-tag-breakdown"=> include_str!("expense_tags.sql"),
        _=>return Err(missing()),
    };
    let sql = format!("{LEDGER} {statement}");
    let data = l.query(&sql).fetch_one(&mut *tx).await?;
    if report == "forecast" {
        let points: Vec<crate::modules::expense::dto::TrendPoint> =
            serde_json::from_value(data).map_err(|e| AppError::Internal(e.into()))?;
        return Ok(Json(forecast_series(
            points.into_iter().map(|p| (p.date, p.cost)).collect(),
            f.days.unwrap_or(30).clamp(1, 90),
        )));
    }
    Ok(Json(json!({"data":data,"currency":l.scope.currency})))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/expenses/resources/{resource_id}/history",tag="expenses",security(("bearer_auth"=[])),responses((status=200,description="History of one account resource")))]
pub async fn history(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, r)): Path<(Uuid, String)>,
    Query(f): Query<Filter>,
) -> AppResult<Json<Value>> {
    if f.cloud_account_id.is_none() {
        return Err(AppError::Validation(
            "Select the resource's source account".into(),
        ));
    }
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let mut l = Ledger::new(&mut tx, w, user, &f).await?;
    let current = l.start;
    let days = (l.end - current).num_days() + 1;
    l.start = current
        .checked_sub_days(Days::new(days as u64))
        .ok_or_else(|| AppError::Validation("Invalid comparison period".into()))?;
    let sql=format!("{LEDGER}, lines AS (SELECT * FROM ledger WHERE cloud_resource_id=$8), daily AS
     (SELECT date,sum(cost) cost FROM lines WHERE date >= $9 GROUP BY date), totals AS (SELECT coalesce(sum(cost) FILTER(WHERE date >= $9),0) cur,
     coalesce(sum(cost) FILTER(WHERE date < $9),0) prev FROM lines)
     SELECT jsonb_build_object('resource',(SELECT jsonb_build_object('resource_name',e.resource_name,'resource_type',e.resource_type,'cloud_region',e.cloud_region,'service_name',e.service_name,'tags',e.tags,'pool_name',p.name)
       FROM lines e LEFT JOIN pools p ON (p.id,p.organization_id)=(e.pool_id,e.organization_id) ORDER BY e.date DESC,e.id LIMIT 1),
     'daily',coalesce((SELECT jsonb_agg(to_jsonb(d) ORDER BY date) FROM daily d),'[]'),'summary',jsonb_build_object('current_cost',cur,'prev_cost',prev,'delta_pct',coalesce((cur-prev)*100/nullif(prev,0),0),'period_days',$10::bigint)) FROM totals");
    Ok(Json(
        l.query(&sql)
            .bind(r)
            .bind(current)
            .bind(days)
            .fetch_one(&mut *tx)
            .await?,
    ))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/expenses/export",tag="expenses",security(("bearer_auth"=[])),responses((status=200,description="Export filtered workspace expenses as CSV")))]
pub async fn export(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(f): Query<Filter>,
) -> AppResult<Response> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let l = Ledger::new(&mut tx, w, user, &f).await?;
    let sql=format!("{LEDGER} SELECT date::text,cloud_resource_id,coalesce(resource_name,''),resource_type::text,coalesce(service_name,''),coalesce(cloud_region,''),cost::text,currency,coalesce(pool_id::text,''),cloud_account_id::text,account_name FROM ledger ORDER BY date DESC,cost DESC,id");
    let mut rows = sqlx::query(sqlx::AssertSqlSafe(&*sql))
        .bind(&l.scope.ids)
        .bind(&l.scope.currency)
        .bind(l.start)
        .bind(l.end)
        .bind(&f.resource_type)
        .bind(&f.cloud_region)
        .bind(f.pool_id)
        .fetch(&mut *tx);
    let mut csv = csv::Writer::from_writer(Vec::new());
    csv.write_record([
        "date",
        "cloud_resource_id",
        "resource_name",
        "resource_type",
        "service_name",
        "cloud_region",
        "cost",
        "currency",
        "pool_id",
        "cloud_account_id",
        "account_name",
    ])
    .map_err(|e| AppError::Internal(e.into()))?;
    while let Some(row) = rows.try_next().await? {
        let fields = (0..11)
            .map(|i| row.try_get::<String, _>(i))
            .collect::<Result<Vec<_>, _>>()?;
        csv.write_record(fields)
            .map_err(|e| AppError::Internal(e.into()))?;
    }
    let bytes = csv
        .into_inner()
        .map_err(|e| AppError::Internal(e.into_error().into()))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"expenses.csv\"",
            ),
        ],
        Body::from(bytes),
    )
        .into_response())
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/data-flow",tag="expenses",security(("bearer_auth"=[])),responses((status=200,description="Collection coverage per visible connection and spend per financially authorized account")))]
pub async fn data_flow(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT account_id FROM workspace_accounts($1,$2)")
        .bind(w)
        .bind(user)
        .fetch_all(&mut *tx)
        .await?;
    let financial_ids: Vec<_> = readable(&mut tx, w, user)
        .await?
        .into_iter()
        .map(|a| a.id)
        .collect();
    let rows = crate::modules::expense::reporting::flow_accounts(
        &mut tx,
        &ids,
        &financial_ids,
        Some((w, user)),
    )
    .await?;
    Ok(Json(
        json!({"data":{"accounts":rows,"period_days":30,"as_of":Utc::now()}}),
    ))
}
