use super::{
    build_s3_client, classify_resource_type,
    manifest::{self, invalid, Bucket, Report, Store},
    DEFAULT_CUR_REGION,
};
use crate::{
    error::{AppError, AppResult},
    modules::billing::ingest,
    state::AppState,
};
use chrono::{DateTime, Days, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Seek, SeekFrom},
    str::FromStr,
};
use uuid::Uuid;

fn local(error: impl Into<anyhow::Error>) -> AppError {
    AppError::Internal(error.into())
}

pub(super) struct LedgerRow {
    pub columns: Map<String, Value>,
    pub usage_start: DateTime<Utc>,
    pub usage_end: Option<DateTime<Utc>>,
}

impl LedgerRow {
    fn parse(headers: &csv::StringRecord, record: &csv::StringRecord) -> AppResult<Self> {
        let columns: Map<String, Value> = headers
            .iter()
            .zip(record.iter())
            .filter_map(|(h, v)| {
                let v = v.trim();
                (!v.is_empty()).then(|| (h.to_string(), Value::String(v.to_string())))
            })
            .collect();
        let required = |name: &str| {
            columns
                .get(name)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(format!("Missing {name}")))
        };
        let usage_start = manifest::timestamp(required("lineItem/UsageStartDate")?)?;
        let usage_end = columns
            .get("lineItem/UsageEndDate")
            .and_then(Value::as_str)
            .map(manifest::timestamp)
            .transpose()?;
        if usage_end.is_some_and(|end| end < usage_start) {
            return Err(invalid("Usage end precedes start"));
        }
        let currency = required("lineItem/CurrencyCode")?;
        if currency.len() != 3 || !currency.bytes().all(|c| c.is_ascii_uppercase()) {
            return Err(invalid("Invalid CUR billing currency"));
        }
        required("lineItem/LineItemType")?;
        let amount = required("lineItem/UnblendedCost")?;
        Decimal::from_str(amount)
            .or_else(|_| Decimal::from_scientific(amount))
            .map_err(|_| invalid("Invalid lineItem/UnblendedCost"))?;
        Ok(Self {
            columns,
            usage_start,
            usage_end,
        })
    }

    fn database_row(&self, start: NaiveDate, end: NaiveDate, row: usize) -> Value {
        let col = |key: &str| self.columns.get(key).and_then(Value::as_str).unwrap_or("");
        let usage = col("lineItem/UsageType");
        let service = [
            "product/ProductName",
            "lineItem/ProductCode",
            "lineItem/UsageType",
        ]
        .iter()
        .map(|k| col(k))
        .find(|v| !v.is_empty())
        .unwrap_or("unknown");
        let resource = col("lineItem/ResourceId");
        let id = if resource.is_empty() {
            // The source ledger retains each real invoice line. Only the resource/day
            // projection groups unidentifiable charges into stable service buckets.
            let identity = json!([
                col("bill/PayerAccountId"),
                col("lineItem/UsageAccountId"),
                service,
                col("lineItem/LineItemType")
            ]);
            format!(
                "aws-cur:unallocated:{}",
                hex::encode(Sha256::digest(identity.to_string()))
            )
        } else {
            resource.to_string()
        };
        let az = col("lineItem/AvailabilityZone");
        let region = col("product/regionCode");
        let region = if !region.is_empty() {
            Some(region)
        } else if !az.is_empty() {
            Some(
                az.strip_suffix(|c: char| c.is_ascii_alphabetic())
                    .unwrap_or(az),
            )
        } else {
            None
        };
        let tags: Map<String, Value> = self
            .columns
            .iter()
            .filter_map(|(k, v)| {
                k.strip_prefix("resourceTags/user:")
                    .map(|name| (name.into(), v.clone()))
            })
            .collect();
        let date = self.usage_start.date_naive();
        // Post out-of-month adjustments in their invoice period; preserve true
        // usage dates in both typed columns and original evidence.
        let posting = date.clamp(start, end.pred_opt().unwrap_or(start));
        json!({"row_number":row,"usage_start":self.usage_start,"usage_end":self.usage_end,"usage_date":date,
            "posting_date":posting,"line_type":col("lineItem/LineItemType"),"currency":col("lineItem/CurrencyCode"),
            "billed_cost":col("lineItem/UnblendedCost"),"resource_id":id,"resource_type":classify_resource_type(usage,service)
                .as_deref().unwrap_or("other"),"service":service,"region":region,"tags":tags,"columns":self.columns})
    }
}

async fn write_rows(
    conn: &mut PgConnection,
    org: Uuid,
    account: Uuid,
    month: NaiveDate,
    key: &str,
    rows: &[Value],
) -> AppResult<()> {
    sqlx::query("INSERT INTO aws_cur_line_items(organization_id,cloud_account_id,period_start,shard_key,row_number,
        usage_start,usage_end,usage_date,posting_date,line_type,currency,billed_cost,resource_id,resource_type,service,region,tags,columns)
        SELECT $1,$2,$3,$4,x.* FROM jsonb_to_recordset($5) x(row_number int,usage_start timestamptz,usage_end timestamptz,
        usage_date date,posting_date date,line_type text,currency text,billed_cost numeric,resource_id text,resource_type text,
        service text,region text,tags jsonb,columns jsonb)")
        .bind(org).bind(account).bind(month).bind(key).bind(json!(rows)).execute(conn).await?;
    Ok(())
}

fn reader<'a>(file: &'a mut File, key: &str) -> AppResult<Box<dyn Read + Send + 'a>> {
    file.seek(SeekFrom::Start(0)).map_err(local)?;
    if key.ends_with(".gz") {
        return Ok(Box::new(flate2::read::MultiGzDecoder::new(file)));
    }
    if key.ends_with(".zip") {
        let mut zip =
            zip::ZipArchive::new(file).map_err(|e| invalid(format!("Invalid ZIP: {e}")))?;
        if zip.len() != 1 {
            return Err(invalid("Expected a single CSV per CUR ZIP shard"));
        }
        let mut entry = zip
            .by_index(0)
            .map_err(|e| invalid(format!("Invalid ZIP entry: {e}")))?;
        if entry.is_dir()
            || !entry
                .name()
                .map_err(|e| invalid(format!("Invalid CUR ZIP filename: {e}")))?
                .ends_with(".csv")
        {
            return Err(invalid("CUR ZIP lacks CSV data"));
        }
        let mut csv = tempfile::tempfile().map_err(local)?;
        std::io::copy(&mut entry, &mut csv).map_err(local)?;
        csv.seek(SeekFrom::Start(0)).map_err(local)?;
        return Ok(Box::new(csv));
    }
    Ok(Box::new(file))
}

async fn import_csv(
    conn: &mut PgConnection,
    org: Uuid,
    account: Uuid,
    period: (NaiveDate, NaiveDate),
    key: &str,
    file: &mut File,
    mut heartbeat: impl FnMut() -> bool,
) -> AppResult<usize> {
    let mut csv = csv::ReaderBuilder::new().from_reader(reader(file, key)?);
    let headers = csv
        .headers()
        .map_err(|e| invalid(format!("{key}: {e}")))?
        .clone();
    let keys: BTreeSet<_> = headers.iter().collect();
    if keys.len() != headers.len()
        || ![
            "lineItem/UsageStartDate",
            "lineItem/LineItemType",
            "lineItem/CurrencyCode",
            "lineItem/UnblendedCost",
        ]
        .iter()
        .all(|h| keys.contains(h))
    {
        return Err(invalid(format!("Missing or duplicate columns in {key}")));
    }
    let mut rows = Vec::with_capacity(256);
    let mut n = 0;
    for record in csv.records() {
        n += 1;
        let record = record.map_err(|e| invalid(format!("{key} row {n}: {e}")))?;
        let parsed = LedgerRow::parse(&headers, &record)
            .map_err(|e| invalid(format!("{key} row {n}: {e}")))?;
        for (column, expected) in [
            ("bill/BillingPeriodStartDate", period.0),
            ("bill/BillingPeriodEndDate", period.1),
        ] {
            if let Some(raw) = parsed.columns.get(column).and_then(Value::as_str) {
                if manifest::timestamp(raw)?.date_naive() != expected {
                    return Err(invalid(format!(
                        "{key} row {n} belongs to another billing period"
                    )));
                }
            }
        }
        rows.push(parsed.database_row(period.0, period.1, n));
        if rows.len() == 256 {
            if !heartbeat() {
                return Err(invalid("Import cancelled"));
            }
            write_rows(conn, org, account, period.0, key, &rows).await?;
            rows.clear();
        }
    }
    if !rows.is_empty() {
        write_rows(conn, org, account, period.0, key, &rows).await?
    }
    Ok(n)
}

async fn project(
    conn: &mut PgConnection,
    org: Uuid,
    account: Uuid,
    start: NaiveDate,
    end: NaiveDate,
    currency: &str,
) -> AppResult<u64> {
    let rates:Value=sqlx::query_scalar("WITH units AS (SELECT DISTINCT currency FROM aws_cur_line_items
        WHERE organization_id=$1 AND cloud_account_id=$2 AND period_start=$3),
        rates AS (SELECT * FROM exchange_rates WHERE organization_id=$1)
        SELECT coalesce(jsonb_object_agg(u.currency,CASE WHEN u.currency=$4 THEN 1 ELSE coalesce(d.rate,leg.rate*pivot.rate) END),'{}')
        FROM units u LEFT JOIN rates d ON d.from_currency=u.currency AND d.to_currency=$4
        LEFT JOIN rates leg ON leg.from_currency=u.currency AND leg.to_currency='USD'
        LEFT JOIN rates pivot ON pivot.from_currency='USD' AND pivot.to_currency=$4")
        .bind(org).bind(account).bind(start).bind(currency).fetch_one(&mut *conn).await?;
    if let Some((missing, _)) = rates
        .as_object()
        .into_iter()
        .flatten()
        .find(|(_, rate)| rate.is_null())
    {
        return Err(invalid(format!(
            "Missing exchange rate from {missing} to {currency}"
        )));
    }
    // Remove even the last resource of a vanished day; leave unrelated account
    // and period data intact. Upsert survivors to retain assignment overrides.
    sqlx::query("WITH stale AS (DELETE FROM raw_expenses r WHERE r.organization_id=$1 AND r.cloud_account_id=$2
        AND r.billing_period >= $3 AND r.billing_period < $4 AND NOT EXISTS(SELECT FROM aws_cur_line_items l
        WHERE l.cloud_account_id=$2 AND l.period_start=$3 AND l.posting_date=r.billing_period AND l.resource_id=r.external_id)
        RETURNING r.cloud_resource_id,r.billing_period)
        DELETE FROM expenses e USING stale s WHERE e.organization_id=$1 AND e.cloud_account_id=$2
        AND e.cloud_resource_id=s.cloud_resource_id AND e.date=s.billing_period AND NOT EXISTS(SELECT FROM aws_cur_line_items l
        WHERE l.cloud_account_id=$2 AND l.period_start=$3 AND l.posting_date=e.date AND l.resource_id=e.cloud_resource_id)")
        .bind(org).bind(account).bind(start).bind(end).execute(&mut *conn).await?;
    Ok(sqlx::query(include_str!("project.sql"))
        .bind(org)
        .bind(account)
        .bind(start)
        .bind(currency)
        .bind(rates)
        .execute(conn)
        .await?
        .rows_affected())
}

/// Reports, all associated raw evidence and daily projections are committed
/// together. There is no success path for missing or malformed shards.
pub(super) async fn publish(
    store: &impl Store,
    db: &PgPool,
    org: Uuid,
    account: Uuid,
    mut reports: Vec<Report>,
    job: Option<Uuid>,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> AppResult<u32> {
    let total: usize = reports.iter().map(|r| r.shards.len()).sum();
    let mut done = 0;
    let mut grouped = 0u64;
    let mut tx = db.begin().await?;
    ingest::lock_cost_projection(&mut tx, account).await?;
    let currency:String=sqlx::query_scalar("SELECT coalesce(o.settings->>'currency','USD') FROM organizations o JOIN cloud_accounts a
        ON a.organization_id=o.id WHERE o.id=$1 AND a.id=$2 AND a.provider='aws' AND a.deleted_at IS NULL").bind(org).bind(account)
        .fetch_optional(&mut *tx).await?.ok_or_else(||invalid("AWS billing account unavailable"))?;
    for report in &mut reports {
        // A late worker cannot replace a more recent manifest-backed version.
        let newer: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM aws_cur_reports WHERE cloud_account_id=$1
            AND period_start=$2 AND manifest_modified_at>$3)",
        )
        .bind(account)
        .bind(report.start)
        .bind(report.pointer.modified)
        .fetch_one(&mut *tx)
        .await?;
        if newer {
            return Err(invalid("A newer CUR assembly has already been published"));
        }
        sqlx::query("DELETE FROM aws_cur_reports WHERE organization_id=$1 AND cloud_account_id=$2 AND period_start=$3")
            .bind(org).bind(account).bind(report.start).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO aws_cur_reports(organization_id,cloud_account_id,period_start,period_end,
            assembly_id,manifest_key,manifest_etag,manifest_modified_at,shard_count,manifest) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
            .bind(org).bind(account).bind(report.start).bind(report.end).bind(&report.assembly).bind(&report.pointer.key)
            .bind(&report.pointer.etag).bind(report.pointer.modified).bind(report.shards.len() as i32).bind(&report.manifest)
            .execute(&mut *tx).await?;
        let mut lines = 0usize;
        for (shard, path) in &report.shards {
            let mut file = File::open(path).map_err(local)?;
            if !progress(done, total) {
                return Err(invalid("Import cancelled"));
            }
            lines += import_csv(
                &mut tx,
                org,
                account,
                (report.start, report.end),
                &shard.key,
                &mut file,
                || progress(done, total),
            )
            .await?;
            done += 1;
        }
        // Issued invoices in a month-end delivery cover the full billing month,
        // even when the last day had no usage. Otherwise bound coverage by completed
        // metered intervals and the manifest delivery date.
        sqlx::query("UPDATE aws_cur_reports r SET line_count=$3,covered_through=(
            SELECT CASE WHEN count(*)>0 AND bool_and(l.columns ? 'bill/InvoiceId')
                 AND (r.manifest_modified_at AT TIME ZONE 'UTC')::date >= r.period_end
                THEN r.period_end-1
                WHEN count(*) FILTER (WHERE metered)>0 AND count(*) FILTER (WHERE metered AND usage_end IS NULL)=0
                THEN nullif(greatest(r.period_start-1, least(r.period_end-1,
                    (r.manifest_modified_at AT TIME ZONE 'UTC')::date-1,
                    ((max(usage_end) FILTER (WHERE metered)) AT TIME ZONE 'UTC')::date-1)),r.period_start-1)
            END FROM (
                SELECT columns, usage_end, line_type IN ('Usage','DiscountedUsage','SavingsPlanCoveredUsage') AS metered
                FROM aws_cur_line_items WHERE cloud_account_id=$1 AND period_start=$2
            ) l)
            WHERE cloud_account_id=$1 AND period_start=$2")
            .bind(account).bind(report.start).bind(lines as i64).execute(&mut *tx).await?;
        grouped += project(&mut tx, org, account, report.start, report.end, &currency).await?;
    }
    ingest::aggregate_expenses(&mut tx, org, account, &currency).await?;
    for report in &reports {
        for (shard, _) in &report.shards {
            store.verify(shard).await?
        }
        store.verify(&report.pointer).await?;
    }
    if !progress(total, total) {
        return Err(invalid("Import cancelled"));
    }
    if let Some(job) = job {
        let alive=sqlx::query_scalar::<_,Uuid>("SELECT id FROM sync_jobs WHERE id=$1 AND cloud_account_id=$2 AND status='running' FOR UPDATE")
            .bind(job).bind(account).fetch_optional(&mut *tx).await?;
        if alive.is_none() {
            return Err(invalid("Import cancelled before publication"));
        }

        let periods: Vec<_> = reports.iter().map(|r| r.start).collect();
        sqlx::query("UPDATE aws_cur_import_attempts SET status='published',finished_at=now(),error_message=NULL
            WHERE organization_id=$1 AND cloud_account_id=$2 AND job_id=$3 AND period_start=ANY($4) AND status='running'")
            .bind(org).bind(account).bind(job).bind(periods).execute(&mut *tx).await?;
    }
    let grouped =
        u32::try_from(grouped).map_err(|_| invalid("Daily group count exceeds job counter"))?;
    tx.commit().await?;
    Ok(grouped)
}

pub(in crate::modules::billing) struct ManifestImport {
    pub org: Uuid,
    pub account: Uuid,
    pub job: Uuid,
}

pub(in crate::modules::billing) async fn import_manifest_reports(
    state: &AppState,
    source: ManifestImport,
    creds: &Value,
    config: &Value,
    days: i64,
    progress: &mut (dyn FnMut(usize, usize) -> bool + Send),
) -> AppResult<(u32, Vec<Value>)> {
    let ManifestImport { org, account, job } = source;
    let last = Utc::now().date_naive();
    let first = last - Days::new((days.clamp(1, 90) - 1) as u64);
    start_attempts(&state.db, org, account, job, first, last).await?;
    let result: AppResult<_> = async {
        let bucket = config["bucket"]
            .as_str()
            .filter(|b| !b.is_empty())
            .ok_or_else(|| invalid("CUR config requires a bucket"))?;
        let prefix = config["prefix"].as_str().unwrap_or("");
        let report_name = config["report_name"].as_str().filter(|s| !s.is_empty());
        let source = Bucket {
            name: bucket.into(),
            client: build_s3_client(
                creds,
                config["region"].as_str().unwrap_or(DEFAULT_CUR_REGION),
            )
            .await?,
        };
        let reports = manifest::download(
            &source,
            bucket,
            prefix,
            report_name,
            first,
            last,
            &mut *progress,
        )
        .await?;
        let periods = reports
        .iter()
        .map(|r| {
            json!({
                "billing_period_start": r.start, "billing_period_end_exclusive": r.end,
                "manifest_key": r.pointer.key, "assembly_id": r.assembly, "shards": r.shards.len(),
            })
        })
        .collect();
        let inserted = publish(
            &source,
            &state.db,
            org,
            account,
            reports,
            Some(job),
            progress,
        )
        .await?;
        Ok((inserted, periods))
    }
    .await;
    if let Err(error) = &result {
        incomplete_attempts(&state.db, org, account, job, error).await?;
    }
    result
}

pub(super) async fn start_attempts(
    db: &PgPool,
    org: Uuid,
    account: Uuid,
    job: Uuid,
    first: NaiveDate,
    last: NaiveDate,
) -> AppResult<()> {
    let count=sqlx::query("INSERT INTO aws_cur_import_attempts(organization_id,cloud_account_id,period_start,job_id,status,started_at)
        SELECT j.organization_id,j.cloud_account_id,m::date,j.id,'running',j.created_at FROM sync_jobs j
        CROSS JOIN generate_series(date_trunc('month',$4::date::timestamp),date_trunc('month',$5::date::timestamp),'1 month'::interval) m
        WHERE j.organization_id=$1 AND j.cloud_account_id=$2 AND j.id=$3 AND j.status='running'
        ON CONFLICT(cloud_account_id,period_start) DO UPDATE SET job_id=excluded.job_id,status='running',
        started_at=excluded.started_at,finished_at=NULL,error_message=NULL WHERE excluded.started_at>=aws_cur_import_attempts.started_at")
        .bind(org).bind(account).bind(job).bind(first).bind(last).execute(db).await?.rows_affected();
    if count == 0 {
        return Err(invalid("Superseded or cancelled billing job"));
    }
    Ok(())
}
pub(super) async fn incomplete_attempts(
    db: &PgPool,
    org: Uuid,
    account: Uuid,
    job: Uuid,
    error: &AppError,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE aws_cur_import_attempts SET status='incomplete',finished_at=now(),error_message=$4
        WHERE organization_id=$1 AND cloud_account_id=$2 AND job_id=$3 AND status='running'",
    )
    .bind(org)
    .bind(account)
    .bind(job)
    .bind(error.to_string())
    .execute(db)
    .await?;
    Ok(())
}
