//! AWS Cost and Usage Reports. Production imports publish complete manifest versions.
//! The compact line-item API below is also used for mock billing fixtures.
mod manifest;
mod publish;
pub(super) use publish::{import_manifest_reports, ManifestImport};

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

/// S3 source configuration accepted on the cloud account `config` JSONB:
/// `{"bucket": "my-cur-bucket", "prefix": "cur/", "region": "us-east-1"}`
const DEFAULT_CUR_REGION: &str = "us-east-1";

#[derive(Debug, Deserialize, Serialize)]
pub struct CurLineItem {
    pub resource_id: String,
    pub resource_name: Option<String>,
    pub service_name: String,
    pub usage_date: NaiveDate,
    pub region: Option<String>,
    pub resource_type: Option<String>,
    #[serde(default)]
    pub billing_item: Option<String>,
    pub cost_usd: f64,
    pub currency: String,
    pub tags: serde_json::Value,
}

pub(crate) async fn invoice_evidence(
    db: &mut PgConnection,
    org_id: Uuid,
    account_id: Uuid,
    month: &str,
) -> AppResult<Value> {
    let date = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d")
        .ok()
        .filter(|d| d.format("%Y-%m").to_string() == month)
        .ok_or_else(|| AppError::Validation("Select a billing month in YYYY-MM format".into()))?;
    sqlx::query_scalar(include_str!("aws_cur/invoices.sql"))
        .bind(account_id)
        .bind(date)
        .bind(org_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::NotFound("AWS billing account not found".into()))
}

/// Build a minimal S3 client from account credentials (access key / secret /
/// optional session token). Falls back to the default credential chain when no
/// credentials object is stored.
async fn build_s3_client(creds: &serde_json::Value, region: &str) -> AppResult<aws_sdk_s3::Client> {
    let region = aws_config::Region::new(region.to_string());

    let access = creds.get("access_key_id").and_then(|v| v.as_str());
    let secret = creds.get("secret_access_key").and_then(|v| v.as_str());
    let token = creds.get("session_token").and_then(|v| v.as_str());

    if let (Some(ak), Some(sk)) = (access, secret) {
        let creds_builder = aws_sdk_s3::config::Credentials::new(
            ak.to_string(),
            sk.to_string(),
            token.map(|t| t.to_string()),
            None,
            "cloudatlas-cur",
        );
        let cfg = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .region(region)
            .credentials_provider(creds_builder)
            .load()
            .await;
        Ok(aws_sdk_s3::Client::new(&cfg))
    } else {
        // No stored keys — fall back to env / instance role chain.
        let cfg = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .region(region)
            .load()
            .await;
        Ok(aws_sdk_s3::Client::new(&cfg))
    }
}

/// Map a CUR `lineItem/UsageType` to a coarse resource type.
fn classify_resource_type(usage_type: &str, product_name: &str) -> Option<String> {
    let ut = usage_type.to_lowercase();
    let pn = product_name.to_lowercase();
    if pn.contains("s3") || pn == "amazon simple storage service" || ut.contains("s3") {
        Some("bucket".into())
    } else if pn.contains("rds") || ut.contains("rds") {
        Some("rds_instance".into())
    } else if ut.contains("boxusage") || pn.contains("ec2") {
        Some("instance".into())
    } else if ut.contains("loadbalancer") || ut.contains("elb") || ut.contains("loadbalanc") {
        Some("load_balancer".into())
    } else if ut.contains("eip") || ut.contains("elastic-ip") || ut.contains("address") {
        Some("ip_address".into())
    } else if ut.contains("snapshot") {
        Some("snapshot".into())
    } else if ut.contains("ebs") || ut.contains("volume") {
        Some("volume".into())
    } else {
        None
    }
}

/// Import a batch of CUR line items for a cloud account (insert into
/// `raw_expenses` only — aggregation is a separate phase).
/// Returns number of new expense rows inserted.
///
/// `progress` is called every 100 daily resource groups; returning
/// `false` aborts the insert loop early (cooperative cancellation).
pub async fn import_line_items(
    state: &AppState,
    org_id: Uuid,
    account_id: Uuid,
    items: Vec<CurLineItem>,
    progress: Option<&mut (dyn FnMut(usize, usize) -> bool + Send)>,
) -> AppResult<u32> {
    let lines = items
        .into_iter()
        .map(|item| {
            let evidence = serde_json::json!(item);
            super::ingest::BillingLine {
                evidence,
                resource_id: item.resource_id,
                resource_name: item.resource_name,
                resource_type: item.resource_type.unwrap_or_else(|| "other".into()),
                region: item.region,
                service: item.service_name,
                date: item.usage_date,
                amount: item.cost_usd,
                currency: item.currency,
                tags: item.tags,
            }
        })
        .collect();
    super::ingest::import_daily(state, org_id, account_id, lines, progress).await
}

/// Re-aggregate raw_expenses → expenses for the given account.
pub async fn aggregate_to_expenses(
    state: &AppState,
    org_id: Uuid,
    account_id: Uuid,
) -> AppResult<()> {
    super::ingest::aggregate(state, org_id, account_id).await
}

/// Simulate fetching mock CUR data (used when CLOUD_MOCK_ENABLED=true)
pub fn generate_mock_cur_data(days: i64) -> Vec<CurLineItem> {
    (0..days).flat_map(generate_mock_cur_data_for_day).collect()
}

/// One day's worth of mock CUR items, `offset` days before today. Lets the
/// async worker stream mock data day-by-day with progress ticks.
pub fn generate_mock_cur_data_for_day(offset: i64) -> Vec<CurLineItem> {
    use chrono::Duration;
    let date = chrono::Utc::now().date_naive() - Duration::days(offset);
    let services = [
        ("EC2", "instance", 3.50),
        ("S3", "bucket", 0.80),
        ("RDS", "rds_instance", 5.20),
        ("ELB", "load_balancer", 1.10),
        ("EIP", "ip_address", 0.005),
    ];

    services
        .iter()
        .map(|(service, rtype, base_cost)| CurLineItem {
            resource_id: format!("{}-mock-resource-001", rtype),
            resource_name: Some(format!("mock-{}-001", rtype)),
            service_name: service.to_string(),
            usage_date: date,
            region: Some("us-east-1".into()),
            resource_type: Some(rtype.to_string()),
            billing_item: None,
            cost_usd: base_cost * (0.9 + rand_factor(offset)),
            currency: "USD".into(),
            tags: serde_json::json!({ "env": "mock", "team": "platform" }),
        })
        .collect()
}

fn rand_factor(seed: i64) -> f64 {
    // Simple deterministic "random" factor
    let x = (seed * 1234567 + 42) % 100;
    x as f64 / 500.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_resource_types() {
        assert_eq!(
            classify_resource_type("BoxUsage:t3.micro", "Amazon Elastic Compute Cloud").as_deref(),
            Some("instance")
        );
        assert_eq!(
            classify_resource_type("S3-Requests", "Amazon Simple Storage Service").as_deref(),
            Some("bucket")
        );
        assert_eq!(
            classify_resource_type("RDS:Storage", "Amazon Relational Database Service").as_deref(),
            Some("rds_instance")
        );
        assert_eq!(
            classify_resource_type("ELB:DataProcessing", "Amazon Elastic Load Balancing")
                .as_deref(),
            Some("load_balancer")
        );
        assert_eq!(
            classify_resource_type("EIP:Address", "Amazon Elastic Compute Cloud").as_deref(),
            Some("ip_address")
        );
    }
}

#[cfg(test)]
mod manifest_tests;
