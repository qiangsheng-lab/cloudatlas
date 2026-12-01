//! The published CUR manifest is the completeness boundary for commitment metrics.
//! Coverage uses public On-Demand equivalents for EC2 Linux BoxUsage (RunInstances).
//! EC2 RIFee entitlements are monthly; SavingsPlanRecurringFee entitlements follow
//! the usage intervals in the report. Missing source quantities remain unknown.
use chrono::NaiveDate;
use serde_json::{json, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

pub(crate) async fn report(
    db: &mut PgConnection,
    accounts: &[Uuid],
    start: NaiveDate,
    end: NaiveDate,
    dimension_filtered: bool,
    basis: Option<&str>,
) -> AppResult<Value> {
    if basis.is_some_and(|basis| basis != "cur") {
        return Err(AppError::Validation(
            "Supported commitment basis is cur".into(),
        ));
    }
    let sources: Value = sqlx::query_scalar(include_str!("commitments.sql"))
        .bind(accounts)
        .bind(start)
        .bind(end)
        .bind(dimension_filtered)
        .fetch_one(db)
        .await?;
    let report = json!({
        "start_date": start,
        "end_date": end,
        "source": "aws_cur",
        "currency_basis": "native",
        "sources": sources,
    });
    // Older dashboards assume every field of a non-null data object is numeric.
    // They can render their existing unavailable state without inventing a savings estimate.
    Ok(if basis.is_some() {
        json!({ "data": report })
    } else {
        json!({ "data": null, "commitment_evidence": report })
    })
}
