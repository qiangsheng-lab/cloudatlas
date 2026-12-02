//! Read-only provider operations follow the account IDs visible in the workspace.
//! Local registration, credential changes and archival retain their existing guards.
use super::*;
use crate::modules::{
    billing::{handlers::ImportRequest, worker},
    cloud::collection::CollectionScope,
    jobs::{self, JobRow, ListJobsQuery},
};
use crate::utils::pagination::{page_meta_json, PageQuery};
use axum::{extract::Query, http::StatusCode};

fn public_issue(job: &JobRow) -> Option<&'static str> {
    if !matches!(job.status.as_str(), "partial" | "failed") {
        return None;
    }
    let message = job
        .error_message
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    Some(if message.contains("exchange rate") {
        "exchangeRate"
    } else if message.contains("forbidden")
        || message.contains("accessdenied")
        || message.contains("unauthorized")
    {
        "access"
    } else if message.contains("accesskey")
        || message.contains("credential")
        || message.contains("signature")
    {
        "credentials"
    } else if message.contains("throttl") || message.contains("ratelimit") {
        "rate"
    } else if job.status == "partial" {
        "partial"
    } else {
        "provider"
    })
}

pub(super) fn job_summary(job: &JobRow, can_cancel: bool) -> Value {
    // Older job messages and arbitrary provider payloads may contain signed URLs.
    // Expose operational counters without passing through raw parameters or errors.
    let mut result = serde_json::Map::new();
    for key in [
        "raw_rows_inserted",
        "days_imported",
        "oss_split_rows",
        "oss_split_days",
    ] {
        if let Some(n) = job.result[key].as_u64() {
            result.insert(key.into(), json!(n));
        }
    }
    if job.result["oss_split_incomplete"] == true {
        result.insert("oss_split_incomplete".into(), json!(true));
    }
    if let Some(source) = job.result["subscription_costs"].as_object() {
        let mut subscription = serde_json::Map::new();
        for key in ["monthly_rows", "order_rows", "order_failed_batches"] {
            if let Some(count) = source.get(key).and_then(Value::as_u64) {
                subscription.insert(key.into(), json!(count));
            }
        }
        let incomplete = ["error", "monthly_error", "order_error"]
            .iter()
            .any(|key| source.get(*key).is_some_and(Value::is_string));
        subscription.insert("incomplete".into(), json!(incomplete));
        result.insert("subscription_costs".into(), Value::Object(subscription));
    }
    if let Some(p) = job.result["provider"]
        .as_str()
        .filter(|s| matches!(*s, "aws" | "alibaba" | "aliyun"))
    {
        result.insert("provider".into(), json!(p));
    }
    if let Some(parts) = job.result["incomplete_sources"].as_array() {
        result.insert("incomplete_source_count".into(), json!(parts.len()));
    }
    let mut params = serde_json::Map::new();
    if let Some(n) = job.params["days"].as_i64() {
        params.insert("days".into(), json!(n));
    }
    if job.job_kind == jobs::KIND_DISCOVERY {
        for key in ["workspace_pool_id", "resource_pool_id"] {
            if let Some(id) = job.params[key]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                params.insert(key.into(), json!(id));
            }
        }
        if let Some(regions) = job.params["regions"].as_array() {
            params.insert(
                "regions".into(),
                json!(regions
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| s.len() <= 64
                        && s.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
                    .collect::<Vec<_>>()),
            );
        }
        if let Some(custom) = job.params["custom_regions"].as_bool() {
            params.insert("custom_regions".into(), json!(custom));
        }
    }
    json!({"id":job.id,"cloud_account_id":job.cloud_account_id,"account_name":job.account_name,"job_kind":job.job_kind,
        "status":job.status,"phase":job.phase,"progress_current":job.progress_current,"progress_total":job.progress_total,
        "params":params,"result":result,"resources_discovered":job.resources_discovered,
        "resources_created":job.resources_created,"resources_updated":job.resources_updated,"resources_deleted":job.resources_deleted,
        "error_message":null,"issue":public_issue(job),"can_cancel":can_cancel,
        "triggered_by":if job.triggered_by==jobs::TRIGGERED_BY_SCHEDULER{"scheduler"}else{"manual"},
        "created_at":job.created_at,"started_at":job.started_at,"completed_at":job.completed_at,"updated_at":job.updated_at})
}

#[utoipa::path(post,path="/api/v1/workspaces/{ws}/billing/import",request_body=ImportRequest,tag="billing",security(("bearer_auth"=[])),responses((status=202,description="Import cloud billing using the selected account"),(status=404,description="Account unavailable"),(status=409,description="Import already running")))]
pub async fn import(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Json(b): Json<ImportRequest>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user = c.user_id()?;
    let job = worker::launch_scoped_import(
        &s,
        CollectionScope::Workspace { workspace: w, user },
        b.cloud_account_id,
        &user.to_string(),
        b.days.unwrap_or(30),
    )
    .await?
    .ok_or_else(|| AppError::Conflict("Import in progress".into()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"data":job_summary(&job,true)})),
    ))
}

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/billing/history",tag="billing",security(("bearer_auth"=[])),responses((status=200,description="Import counts of visible billing accounts")))]
pub async fn history(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(q): Query<PageQuery>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let p = q.resolve(50, 200);
    let (total,rows):(i64,Value)=sqlx::query_as("WITH accounts AS MATERIALIZED (
        SELECT a.id,a.organization_id,a.name,a.provider::text provider FROM workspace_accounts($1,$2) v JOIN cloud_accounts a ON a.id=v.account_id
        WHERE a.provider IN ('aws','alibaba')), page AS (SELECT * FROM accounts ORDER BY lower(name),id LIMIT $3 OFFSET $4),
        summary AS (SELECT a.id cloud_account_id,a.name account_name,a.provider,r.raw_rows,r.last_import_at,
        (SELECT count(*) FROM expenses e WHERE (e.organization_id,e.cloud_account_id)=(a.organization_id,a.id)) expense_rows
        FROM page a CROSS JOIN LATERAL (SELECT count(*) raw_rows,max(imported_at) last_import_at FROM raw_expenses e
        WHERE (e.organization_id,e.cloud_account_id)=(a.organization_id,a.id)) r)
        SELECT (SELECT count(*) FROM accounts),coalesce(jsonb_agg(to_jsonb(summary) ORDER BY lower(account_name),cloud_account_id),'[]') FROM summary")
        .bind(w).bind(user).bind(p.limit).bind(p.offset).fetch_one(&mut *tx).await?;
    Ok(Json(json!({"data":rows,"meta":page_meta_json(total,&p)})))
}

// Join the job to both the account and its actual storage scope on every read.
const VISIBLE:&str=" JOIN workspace_accounts($1,$2) v ON v.account_id=j.cloud_account_id
    WHERE ca.workspace_id=$1 AND ca.organization_id=j.organization_id AND j.job_kind IN ('discovery','billing_import')";
const FILTERS:&str=" AND ($3::text IS NULL OR j.job_kind=$3) AND ($4::text IS NULL OR j.status::text=$4)
    AND ($5::uuid IS NULL OR j.cloud_account_id=$5) AND (NOT $6 OR j.status IN ('running','pending'))";

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/collection-jobs",tag="jobs",security(("bearer_auth"=[])),responses((status=200,description="Collection jobs for authorized accounts")))]
pub async fn list_jobs(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(q): Query<ListJobsQuery>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let p = q.page.resolve(50, 200);
    let sql = format!(
        "{} {VISIBLE}{FILTERS} ORDER BY j.created_at DESC,j.id DESC LIMIT $7 OFFSET $8",
        jobs::JOB_SELECT
    );
    let rows: Vec<JobRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(w)
        .bind(user)
        .bind(&q.kind)
        .bind(&q.status)
        .bind(q.cloud_account_id)
        .bind(q.active.unwrap_or(false))
        .bind(p.limit)
        .bind(p.offset)
        .fetch_all(&mut *tx)
        .await?;
    let count=format!("SELECT count(*) FROM sync_jobs j JOIN cloud_accounts ca ON ca.id=j.cloud_account_id {VISIBLE}{FILTERS}");
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(count.as_str()))
        .bind(w)
        .bind(user)
        .bind(&q.kind)
        .bind(&q.status)
        .bind(q.cloud_account_id)
        .bind(q.active.unwrap_or(false))
        .fetch_one(&mut *tx)
        .await?;
    let maintainers: Vec<Uuid> = sqlx::query_scalar(
        "SELECT account_id FROM workspace_accounts($1,$2) WHERE can_manage AND account_id=ANY($3)",
    )
    .bind(w)
    .bind(user)
    .bind(rows.iter().map(|j| j.cloud_account_id).collect::<Vec<_>>())
    .fetch_all(&mut *tx)
    .await?;
    let actor = user.to_string();
    let data: Vec<_> = rows
        .iter()
        .map(|r| {
            job_summary(
                r,
                r.triggered_by == actor || maintainers.contains(&r.cloud_account_id),
            )
        })
        .collect();
    Ok(Json(json!({"data":data,"meta":page_meta_json(total,&p)})))
}

async fn visible_job(
    db: &mut PgConnection,
    w: Uuid,
    u: Uuid,
    id: Uuid,
    lock: bool,
) -> AppResult<(JobRow, bool)> {
    let guard = if lock { " FOR UPDATE OF j" } else { "" };
    let sql = format!("{} {VISIBLE} AND j.id=$3{guard}", jobs::JOB_SELECT);
    let job: JobRow = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(w)
        .bind(u)
        .bind(id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(missing)?;
    let can_cancel = job.triggered_by == u.to_string()
        || sqlx::query_scalar::<_, bool>(
            "SELECT can_manage FROM workspace_accounts($1,$2) WHERE account_id=$3",
        )
        .bind(w)
        .bind(u)
        .bind(job.cloud_account_id)
        .fetch_one(db)
        .await?;
    Ok((job, can_cancel))
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/collection-jobs/{id}",tag="jobs",security(("bearer_auth"=[])),responses((status=200,description="Status of one visible collection job")))]
pub async fn get_job(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let (j, can_cancel) = visible_job(&mut tx, w, u, id, false).await?;
    Ok(Json(json!({"data":job_summary(&j,can_cancel)})))
}
#[utoipa::path(post,path="/api/v1/workspaces/{ws}/collection-jobs/{id}/cancel",tag="jobs",security(("bearer_auth"=[])),responses((status=200,description="Cancel the caller's job or a job on an account they maintain"),(status=403,description="Not the submitter or account maintainer")))]
pub async fn cancel_job(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    let (job, can_cancel) = visible_job(&mut tx, w, u, id, true).await?;
    if !can_cancel {
        return Err(AppError::Forbidden(
            "Only the submitter or the connection maintainer can cancel this job".into(),
        ));
    }
    if !jobs::try_cancel_job(&mut *tx, job.organization_id, id).await? {
        return Err(AppError::Conflict("Job already finished".into()));
    }
    let (updated, _) = visible_job(&mut tx, w, u, id, false).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":job_summary(&updated,false)})))
}
