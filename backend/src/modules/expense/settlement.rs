use axum::{
    extract::{Extension, Path, Query, State},
    Json,
};
use chrono::{Datelike, Days, Months, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    middleware::rbac::{require_permission, Permission},
    modules::auth::service::Claims,
    state::AppState,
};

const REPORT: &str = include_str!("showback.sql");
// Keep NUMERIC precision in the issued JSONB document, including amounts whose
// micro-units exceed the precision of an IEEE double.
const ISSUE: &str = concat!(
    "INSERT INTO showback_snapshots(organization_id,month,version,report,closed_by) ",
    "SELECT $1,$2,$5,statement.report,$6 FROM (",
    include_str!("showback.sql"),
    ") statement(report)"
);

#[derive(Deserialize, ToSchema, Default)]
pub struct MonthQuery {
    pub month: Option<String>,
    pub version: Option<i32>,
}

#[derive(Deserialize, ToSchema)]
pub struct AssignmentInput {
    pub service_id: Uuid,
    pub cost_center_id: Option<Uuid>,
    pub effective_from: NaiveDate,
}

#[derive(Deserialize, ToSchema)]
pub struct CloseInput {
    pub expected_version: i32,
}

#[derive(Deserialize, ToSchema)]
pub struct ReopenInput {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Deserialize, ToSchema)]
pub struct AdjustmentInput {
    pub id: Uuid,
    pub expected_version: i32,
    pub posting_date: NaiveDate,
    pub amount: String,
    pub currency: String,
    pub cost_center_id: Option<Uuid>,
    pub reason: String,
    pub reference: String,
    pub related_month: Option<String>,
}

fn month_start(text: &str) -> AppResult<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{text}-01"), "%Y-%m-%d")
        .ok()
        .filter(|d| d.year() >= 1 && d.format("%Y-%m").to_string() == text && text.len() == 7)
        .ok_or_else(|| AppError::Validation("Month must have the form YYYY-MM".into()))
}

fn month_end(start: NaiveDate) -> AppResult<NaiveDate> {
    start
        .checked_add_months(Months::new(1))
        .and_then(|d| d.pred_opt())
        .ok_or_else(|| AppError::Validation("Month is out of range".into()))
}

fn checked_text<'a>(value: &'a str, field: &str) -> AppResult<&'a str> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 1000 {
        return Err(AppError::Validation(format!(
            "{field} must contain 1–1000 characters"
        )));
    }
    Ok(value)
}

pub(crate) async fn writer(db: &sqlx::PgPool, org: Uuid) -> AppResult<Transaction<'_, Postgres>> {
    let mut tx = db.begin().await?;
    // All assignment and settlement decisions serialize per organization. The
    // report itself reads bills, rules and adjustments in one SQL statement.
    sqlx::query("SELECT id FROM organizations WHERE id=$1 FOR UPDATE")
        .bind(org)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Organization not found".into()))?;
    Ok(tx)
}

// The first posted adjustment or issued statement fixes the month's currency.
// Changing the organization's display currency must not erase a reopened ledger.
async fn currency(
    conn: &mut PgConnection,
    org: Uuid,
    month: Option<NaiveDate>,
) -> AppResult<String> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(
          (SELECT report->>'currency' FROM showback_snapshots WHERE organization_id=o.id AND month=$2 AND version=1),
          (SELECT a.currency FROM showback_adjustments a WHERE a.organization_id=o.id AND a.posting_date >= $2
            AND a.posting_date < $2::date + interval '1 month' ORDER BY a.created_at,a.id LIMIT 1),
          o.settings->>'currency','USD') FROM organizations o WHERE o.id=$1",
    )
    .bind(org)
    .bind(month)
    .fetch_one(conn)
    .await?)
}

async fn live(
    conn: &mut PgConnection,
    org: Uuid,
    start: NaiveDate,
    end: NaiveDate,
    month: Option<NaiveDate>,
) -> AppResult<Value> {
    let currency = currency(conn, org, month).await?;
    Ok(sqlx::query_scalar(REPORT)
        .bind(org)
        .bind(start)
        .bind(end)
        .bind(currency)
        .fetch_one(conn)
        .await?)
}

pub async fn rolling(db: &sqlx::PgPool, org: Uuid) -> AppResult<Value> {
    let today = Utc::now().date_naive();
    live(
        &mut *db.acquire().await?,
        org,
        today - Days::new(29),
        today,
        None,
    )
    .await
}

async fn version_state(
    conn: &mut PgConnection,
    org: Uuid,
    month: NaiveDate,
) -> AppResult<(i32, bool)> {
    let latest = sqlx::query_as::<_, (i32, bool)>(
        "SELECT s.version,r.version IS NULL FROM showback_snapshots s LEFT JOIN showback_reopenings r
          USING (organization_id,month,version) WHERE s.organization_id=$1 AND s.month=$2 ORDER BY s.version DESC LIMIT 1")
        .bind(org)
        .bind(month)
        .fetch_optional(conn).await?;
    Ok(latest.unwrap_or((0, false)))
}

async fn check_version(
    conn: &mut PgConnection,
    org: Uuid,
    month: NaiveDate,
    expected: i32,
    require_closed: bool,
) -> AppResult<()> {
    let (version, closed) = version_state(conn, org, month).await?;
    if version != expected || closed != require_closed {
        return Err(AppError::Conflict(
            "The billing period state changed. Reload the report.".into(),
        ));
    }
    Ok(())
}

#[utoipa::path(
    get,
    path="/api/v1/orgs/{org_id}/showback",
    tag="expenses",
    params(("org_id"=Uuid,Path),("month"=Option<String>,Query),("version"=Option<i32>,Query)),
    security(("bearer_auth"=[])),
    responses((status=200,description="Rolling, monthly or versioned allocation report"))
)]
pub async fn report(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<MonthQuery>,
) -> AppResult<Json<Value>> {
    let actor = claims.user_id()?;
    super::handlers::ensure_org_member(&state.db, org, actor).await?;
    let can_manage = match require_permission(&state.db, actor, org, Permission::ManagePools).await
    {
        Ok(()) => true,
        Err(AppError::Forbidden(_)) => false,
        Err(e) => return Err(e),
    };
    let mut tx = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut data = if let Some(month) = q.month {
        let start = month_start(&month)?;
        let (latest, closed) = version_state(&mut tx, org, start).await?;
        let selected = q.version.or(closed.then_some(latest));
        let mut data = if let Some(version) = selected {
            sqlx::query_scalar::<_,Value>("SELECT report FROM showback_snapshots WHERE organization_id=$1 AND month=$2 AND version=$3")
                .bind(org)
        .bind(start)
        .bind(version)
        .fetch_optional(&mut *tx).await?
                .ok_or_else(|| AppError::NotFound("Showback snapshot not found".into()))?
        } else {
            live(&mut tx, org, start, month_end(start)?, Some(start)).await?
        };
        let versions: Value = sqlx::query_scalar("SELECT coalesce(jsonb_agg(jsonb_build_object('version',s.version,'closed_by',s.closed_by,
            'closed_at',s.closed_at,'reopened_at',r.reopened_at,'reopened_by',r.reopened_by,'reopen_reason',r.reason) ORDER BY s.version DESC),'[]') FROM showback_snapshots s
            LEFT JOIN showback_reopenings r USING(organization_id,month,version) WHERE s.organization_id=$1 AND s.month=$2")
            .bind(org)
        .bind(start)
        .fetch_one(&mut *tx).await?;
        data["settlement"] = json!({
            "status": if closed { "closed" } else { "open" },
            "version": selected,
            "latest_version": latest,
            "versions": versions,
        });
        data
    } else {
        if q.version.is_some() {
            return Err(AppError::Validation(
                "Specify a month when selecting a version".into(),
            ));
        }
        let today = Utc::now().date_naive();
        live(&mut tx, org, today - Days::new(29), today, None).await?
    };
    tx.commit().await?;
    data["can_manage"] = json!(can_manage);
    Ok(Json(json!({"data":data})))
}

#[utoipa::path(
    get,
    path="/api/v1/orgs/{org_id}/showback/assignments",
    tag="expenses",
    params(("org_id"=Uuid,Path)),
    security(("bearer_auth"=[])),
    responses((status=200,description="Effective-dated rules and assignable services and cost centers"))
)]
pub async fn assignments(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    require_permission(&state.db, claims.user_id()?, org, Permission::ManagePools).await?;
    let data: Value = sqlx::query_scalar("SELECT jsonb_build_object(
        'services', (SELECT coalesce(jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY name,id),'[]') FROM services WHERE organization_id=$1 AND deleted_at IS NULL),
        'cost_centers',(SELECT coalesce(jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY name,id),'[]') FROM cost_centers WHERE organization_id=$1),
        'assignments',(SELECT coalesce(jsonb_agg((to_jsonb(a)-'organization_id') || jsonb_build_object('service_name',s.name,'cost_center_name',c.name)
          ORDER BY a.effective_from DESC,a.revision DESC),'[]') FROM showback_assignments a JOIN services s ON s.id=a.service_id
          LEFT JOIN cost_centers c ON c.id=a.cost_center_id WHERE a.organization_id=$1))")
        .bind(org)
        .fetch_one(&state.db).await?;
    Ok(Json(json!({"data":data})))
}

pub(super) async fn write_assignment(
    conn: &mut PgConnection,
    org: Uuid,
    actor: Uuid,
    b: &AssignmentInput,
    capability: Option<Uuid>,
) -> AppResult<()> {
    let active = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM services WHERE id=$1 AND organization_id=$2 AND deleted_at IS NULL)",
    )
        .bind(b.service_id)
        .bind(org)
        .fetch_one(&mut *conn).await?;
    if !active {
        return Err(AppError::Validation(
            "Choose an active service in this organization".into(),
        ));
    }
    valid_center(conn, org, b.cost_center_id).await?;
    let previous = sqlx::query_as::<_, (Option<Uuid>, String, Option<Uuid>)>("SELECT cost_center_id,source,source_capability_id FROM showback_assignments
        WHERE organization_id=$1 AND service_id=$2 AND effective_from=$3 ORDER BY revision DESC LIMIT 1")
        .bind(org)
        .bind(b.service_id)
        .bind(b.effective_from)
        .fetch_optional(&mut *conn).await?;
    let source = if capability.is_some() {
        "capability"
    } else {
        "manual"
    };
    if previous == Some((b.cost_center_id, source.to_string(), capability)) {
        return Ok(());
    }
    sqlx::query("INSERT INTO showback_assignments(organization_id,service_id,cost_center_id,effective_from,created_by,source,source_capability_id)
        VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(org)
        .bind(b.service_id)
        .bind(b.cost_center_id)
        .bind(b.effective_from)
        .bind(actor)
        .bind(source)
        .bind(capability)
        .execute(conn).await?;
    Ok(())
}

async fn valid_center(conn: &mut PgConnection, org: Uuid, center: Option<Uuid>) -> AppResult<()> {
    if let Some(id) = center {
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM cost_centers WHERE organization_id=$1 AND id=$2)",
        )
        .bind(org)
        .bind(id)
        .fetch_one(conn)
        .await?;
        if !exists {
            return Err(AppError::Validation(
                "Choose a cost center in this organization".into(),
            ));
        }
    }
    Ok(())
}

#[utoipa::path(
    post,
    path="/api/v1/orgs/{org_id}/showback/assignments",
    tag="expenses",
    request_body=AssignmentInput,
    params(("org_id"=Uuid,Path)),
    security(("bearer_auth"=[])),
    responses((status=200,description="Record a dated allocation rule"))
)]
pub async fn assign(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<AssignmentInput>,
) -> AppResult<Json<Value>> {
    let actor = claims.user_id()?;
    require_permission(&state.db, actor, org, Permission::ManagePools).await?;
    let mut tx = writer(&state.db, org).await?;
    write_assignment(&mut tx, org, actor, &b, None).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"service_id":b.service_id}})))
}

#[utoipa::path(
    post,
    path="/api/v1/orgs/{org_id}/showback/periods/{month}/close",
    tag="expenses",
    request_body=CloseInput,
    params(("org_id"=Uuid,Path),("month"=String,Path)),
    security(("bearer_auth"=[])),
    responses((status=200,description="Issue an immutable monthly report version"),(status=409,description="Period changed"))
)]
pub async fn close(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, month)): Path<(Uuid, String)>,
    Json(b): Json<CloseInput>,
) -> AppResult<Json<Value>> {
    let actor = claims.user_id()?;
    require_permission(&state.db, actor, org, Permission::ManagePools).await?;
    let start = month_start(&month)?;
    let end = month_end(start)?;
    if end >= Utc::now().date_naive() {
        return Err(AppError::Validation(
            "Only a completed calendar month can be closed".into(),
        ));
    }
    let mut tx = writer(&state.db, org).await?;
    check_version(&mut tx, org, start, b.expected_version, false).await?;
    let report_currency = currency(&mut tx, org, Some(start)).await?;
    let version = b.expected_version + 1;
    sqlx::query(ISSUE)
        .bind(org)
        .bind(start)
        .bind(end)
        .bind(report_currency)
        .bind(version)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"version":version}})))
}

#[utoipa::path(
    post,
    path="/api/v1/orgs/{org_id}/showback/periods/{month}/reopen",
    tag="expenses",
    request_body=ReopenInput,
    params(("org_id"=Uuid,Path),("month"=String,Path)),
    security(("bearer_auth"=[])),
    responses((status=200,description="Reopen a period while retaining its issued versions"),(status=409,description="Period changed"))
)]
pub async fn reopen(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, month)): Path<(Uuid, String)>,
    Json(b): Json<ReopenInput>,
) -> AppResult<Json<Value>> {
    let actor = claims.user_id()?;
    require_permission(&state.db, actor, org, Permission::ManagePools).await?;
    let start = month_start(&month)?;
    let reason = checked_text(&b.reason, "reason")?;
    let mut tx = writer(&state.db, org).await?;
    check_version(&mut tx, org, start, b.expected_version, true).await?;
    sqlx::query("INSERT INTO showback_reopenings(organization_id,month,version,reopened_by,reason) VALUES($1,$2,$3,$4,$5)")
        .bind(org)
        .bind(start)
        .bind(b.expected_version)
        .bind(actor)
        .bind(reason)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"status":"open"}})))
}

#[utoipa::path(
    post,
    path="/api/v1/orgs/{org_id}/showback/periods/{month}/adjustments",
    tag="expenses",
    request_body=AdjustmentInput,
    params(("org_id"=Uuid,Path),("month"=String,Path)),
    security(("bearer_auth"=[])),
    responses((status=200,description="Post a signed adjustment or refund to an open month"),(status=409,description="Period closed or adjustment identifier reused"))
)]
pub async fn adjust(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org, month)): Path<(Uuid, String)>,
    Json(b): Json<AdjustmentInput>,
) -> AppResult<Json<Value>> {
    let actor = claims.user_id()?;
    require_permission(&state.db, actor, org, Permission::ManagePools).await?;
    let start = month_start(&month)?;
    let related = b.related_month.as_deref().map(month_start).transpose()?;
    if b.posting_date.with_day(1) != Some(start)
        || b.posting_date > Utc::now().date_naive()
        || related.is_some_and(|d| d > start)
    {
        return Err(AppError::Validation("Choose a posting date in the open month through today and a related month no later than posting".into()));
    }
    let reason = checked_text(&b.reason, "reason")?;
    let reference = checked_text(&b.reference, "reference")?;
    let amount = Decimal::from_str_exact(&b.amount)
        .ok()
        .filter(|n| !n.is_zero() && n.scale() <= 6 && n.abs() < Decimal::from(1_000_000_000_000_i64))
        .ok_or_else(|| AppError::Validation("Amount must be a nonzero signed decimal with up to 12 integer and 6 fractional digits".into()))?;
    let mut tx = writer(&state.db, org).await?;
    let amount = amount.to_string();
    let replay = sqlx::query_scalar::<_, bool>("SELECT (posting_date,amount,currency,cost_center_id,reason,reference,related_month,created_by)
        IS NOT DISTINCT FROM ($3::date,$4::text::numeric,$5::text,$6::uuid,$7::text,$8::text,$9::date,$10::uuid)
        FROM showback_adjustments WHERE organization_id=$1 AND id=$2")
        .bind(org)
        .bind(b.id)
        .bind(b.posting_date)
        .bind(&amount)
        .bind(&b.currency)
        .bind(b.cost_center_id)
        .bind(reason)
        .bind(reference)
        .bind(related)
        .bind(actor)
        .fetch_optional(&mut *tx).await?;
    if replay == Some(false) {
        return Err(AppError::Conflict(
            "Adjustment ID already used for a different request".into(),
        ));
    }
    if replay.is_none() {
        check_version(&mut tx, org, start, b.expected_version, false).await?;
        if currency(&mut tx, org, Some(start)).await? != b.currency {
            return Err(AppError::Validation(
                "Adjustment currency must match the reporting currency".into(),
            ));
        }
        valid_center(&mut tx, org, b.cost_center_id).await?;
        sqlx::query("INSERT INTO showback_adjustments(organization_id,id,posting_date,amount,currency,cost_center_id,reason,reference,related_month,created_by)
            VALUES($1,$2,$3,$4::text::numeric,$5,$6,$7,$8,$9,$10)")
            .bind(org)
        .bind(b.id)
        .bind(b.posting_date)
        .bind(amount)
        .bind(b.currency)
        .bind(b.cost_center_id)
        .bind(reason)
        .bind(reference)
        .bind(related)
        .bind(actor)
            .execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":b.id}})))
}
