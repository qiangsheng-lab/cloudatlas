//! Alibaba Cloud daily billing via BssOpenApi ListConsumeSummary.

use super::ingest::BillingLine;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use chrono::{Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use hmac::digest::KeyInit;
use hmac::{Hmac, Mac};
use sha1::Sha1;

mod amortized;
mod oss_splits;
pub(super) use amortized::refresh_subscription_costs;
pub(super) use oss_splits::refresh_recent_splits;

type HmacSha1 = Hmac<Sha1>;

const BSS_ENDPOINT: &str = "business.aliyuncs.com";
const BSS_VERSION: &str = "2023-09-30";
const BSS_ACTION: &str = "ListConsumeSummary";

struct AliyunBssClient {
    access_key_id: String,
    access_key_secret: String,
    security_token: Option<String>,
    endpoint: String,
    http: reqwest::Client,
}

impl AliyunBssClient {
    fn from_credentials(credentials: &Value, config: &Value) -> AppResult<Self> {
        let access_key_id = credentials["access_key_id"]
            .as_str()
            .ok_or_else(|| {
                AppError::Validation("Aliyun credentials missing 'access_key_id'".into())
            })?
            .to_string();
        let access_key_secret = credentials["access_key_secret"]
            .as_str()
            .ok_or_else(|| {
                AppError::Validation("Aliyun credentials missing 'access_key_secret'".into())
            })?
            .to_string();
        let security_token = credentials
            .get("security_token")
            .and_then(Value::as_str)
            .map(str::to_string);

        let endpoint = config
            .get("endpoint")
            .and_then(Value::as_str)
            .unwrap_or(BSS_ENDPOINT)
            .to_string();

        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| AppError::Cloud(format!("Aliyun {BSS_ACTION}: {e}")))?;

        Ok(Self {
            access_key_id,
            access_key_secret,
            security_token,
            endpoint,
            http,
        })
    }

    fn rfc3986_encode(s: &str) -> String {
        let mut out = String::with_capacity(s.len() * 3);
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    out.push(b as char)
                }
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    }

    fn hmac_sha1(key: &[u8], data: &[u8]) -> Vec<u8> {
        let mut mac = HmacSha1::new_from_slice(key).expect("HMAC accepts any key length");
        mac.update(data);
        mac.finalize().into_bytes().to_vec()
    }

    fn signed_url(
        &self,
        endpoint: &str,
        action: &str,
        version: &str,
        mut params: BTreeMap<String, String>,
    ) -> String {
        params.insert("Action".into(), action.into());
        params.insert("Version".into(), version.into());
        params.insert("Format".into(), "JSON".into());
        params.insert("AccessKeyId".into(), self.access_key_id.clone());
        params.insert("SignatureMethod".into(), "HMAC-SHA1".into());
        params.insert("SignatureNonce".into(), Uuid::new_v4().to_string());
        params.insert("SignatureVersion".into(), "1.0".into());
        params.insert(
            "Timestamp".into(),
            Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        );
        if let Some(ref token) = self.security_token {
            params.insert("SecurityToken".into(), token.clone());
        }

        let canonical = params
            .iter()
            .map(|(k, v)| format!("{}={}", Self::rfc3986_encode(k), Self::rfc3986_encode(v)))
            .collect::<Vec<_>>()
            .join("&");

        let string_to_sign = format!(
            "POST&{}&{}",
            Self::rfc3986_encode("/"),
            Self::rfc3986_encode(&canonical)
        );

        let signing_key = format!("{}&", self.access_key_secret);
        let signature = BASE64.encode(Self::hmac_sha1(
            signing_key.as_bytes(),
            string_to_sign.as_bytes(),
        ));

        format!(
            "https://{}/?{}&Signature={}",
            endpoint,
            canonical,
            Self::rfc3986_encode(&signature)
        )
    }

    async fn call(&self, params: BTreeMap<String, String>) -> AppResult<Value> {
        self.rpc(&self.endpoint, BSS_ACTION, BSS_VERSION, params)
            .await
    }

    async fn rpc(
        &self,
        endpoint: &str,
        action: &str,
        version: &str,
        params: BTreeMap<String, String>,
    ) -> AppResult<Value> {
        self.rpc_attempt(endpoint, action, version, params)
            .await
            .map_err(|(error, _retryable)| error)
    }

    async fn rpc_attempt(
        &self,
        endpoint: &str,
        action: &str,
        version: &str,
        params: BTreeMap<String, String>,
    ) -> Result<Value, (AppError, bool)> {
        let url = self.signed_url(endpoint, action, version, params);
        let resp = self.http.post(&url).send().await.map_err(|error| {
            let retryable = !error.is_builder()
                && !error.is_redirect()
                && (error.is_timeout() || error.is_connect() || error.is_request());
            (
                AppError::Cloud(format!("Aliyun {action}: {}", error.without_url())),
                retryable,
            )
        })?;
        let status = resp.status();
        let retry_status = matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504);
        let body: Value = resp.json().await.map_err(|error| {
            (
                AppError::Cloud(format!(
                    "Aliyun {action}: HTTP {status}, invalid JSON response"
                )),
                retry_status || error.is_timeout() || error.is_body(),
            )
        })?;

        let code = body["Code"].as_str();
        if !status.is_success()
            || body["Success"].as_bool() == Some(false)
            || code.is_some_and(|code| !matches!(code, "Success" | "OK" | "200" | "0"))
        {
            // Provider messages can contain credentials or the canonical signed request.
            let code = diagnostic_id(code).unwrap_or("Unknown");
            let request_id = diagnostic_id(body["RequestId"].as_str()).unwrap_or("unknown");
            return Err((
                AppError::Cloud(format!(
                    "Aliyun {action}: HTTP {status}, code {code}, request {request_id}"
                )),
                retry_status || code == "Throttling" || code.starts_with("Throttling."),
            ));
        }

        Ok(body)
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct BssLineItem {
    pub instance_id: String,
    pub instance_name: Option<String>,
    pub product_code: String,
    pub product_name: Option<String>,
    pub bill_date: NaiveDate,
    pub region: Option<String>,
    pub zone: Option<String>,
    pub resource_type: Option<String>,
    pub subscription_type: Option<String>,
    pub billing_item: Option<String>,
    pub pretax_amount: f64,
    pub currency: String,
    pub tags: serde_json::Value,
}

/// Map Alibaba BSS product codes / product names to normalized resource
/// types. Product code wins; unknown codes fall back to the Chinese
/// `ProductName` fragments the BSS API returns.
pub fn classify_bss_type(product_code: &str, product_name: Option<&str>) -> &'static str {
    match product_code {
        "ecs" => "instance",
        "oss" => "bucket",
        "rds" => "rds_instance",
        "kvstore" | "redis" => "redis_instance",
        "mongodb" | "dds" => "mongodb_instance",
        "oceanbase" | "selectdb" | "polardb" => "other",
        "slb" | "alb" | "nlb" => "load_balancer",
        "eip" => "ip_address",
        "snapshot" => "snapshot",
        _ => match product_name {
            Some(n) if n.contains("云服务器") => "instance",
            Some(n) if n.contains("对象存储") => "bucket",
            Some(n) if n.to_ascii_uppercase().contains("RDS") => "rds_instance",
            Some(n) if n.contains("负载均衡") => "load_balancer",
            Some(n) if n.contains("弹性公网") => "ip_address",
            Some(n) if n.contains("快照") => "snapshot",
            _ => "other",
        },
    }
}

fn diagnostic_id(value: Option<&str>) -> Option<&str> {
    value.filter(|value| {
        !value.is_empty()
            && value.len() <= 100
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    })
}

fn field<'a>(row: &'a Value, name: &str) -> Option<&'a str> {
    row[name].as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn parse_bss_row(row: &Value, date: NaiveDate) -> AppResult<BillingLine> {
    let invalid = |field| {
        AppError::Cloud(format!(
            "Aliyun {BSS_ACTION} returned an invalid {field} for {date}"
        ))
    };

    if field(row, "BillingDate").and_then(|value| value.parse::<NaiveDate>().ok()) != Some(date) {
        return Err(invalid("BillingDate"));
    }
    let product_name = field(row, "ProductName");
    let product_code = field(row, "ProductCode")
        .or(product_name)
        .ok_or_else(|| invalid("ProductCode"))?;
    let currency = field(row, "Currency")
        .filter(|code| code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_uppercase()))
        .ok_or_else(|| invalid("Currency"))?;
    let require_amount = field(row, "RequireAmount").ok_or_else(|| invalid("RequireAmount"))?;
    let amount = require_amount
        .parse::<f64>()
        .ok()
        .filter(|amount| amount.is_finite())
        .ok_or_else(|| invalid("RequireAmount"))?;
    let resource_id = field(row, "ResourceId");
    let instance_id = field(row, "InstanceId");
    let billing_item = field(row, "BillingItemName").or_else(|| field(row, "BillingItemCode"));

    Ok(BillingLine {
        resource_id: resource_id
            .or(instance_id)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("aliyun-unallocated:{product_code}")),
        resource_name: field(row, "InstanceName").map(str::to_owned),
        resource_type: classify_bss_type(product_code, product_name).into(),
        region: field(row, "RegionCode").map(str::to_owned),
        service: product_code.into(),
        date,
        amount,
        currency: currency.into(),
        tags: json!({}),
        evidence: json!({
            "source": BSS_ACTION,
            "api_version": BSS_VERSION,
            "hash_key": field(row, "HashKey"),
            "resource_id": resource_id,
            "resource_owner_account_id": field(row, "ResourceOwnerAccountId"),
            "resource_purchase_account_id": field(row, "ResourcePurchaseAccountId"),
            "instance_id": instance_id,
            "product_code": product_code,
            "product_name": product_name,
            "billing_item": billing_item,
            "billing_item_code": field(row, "BillingItemCode"),
            "charge_type": field(row, "ChargeType"),
            "line_item_type": field(row, "LineItemType"),
            "require_amount": require_amount,
        }),
    })
}

/// Keep the provider's daily grain for the account's rolling import window.
pub(crate) async fn fetch_recent_line_items(
    credentials: &Value,
    config: &Value,
    days: i64,
    mut progress: Option<&mut (dyn FnMut(usize, usize) -> bool + Send)>,
) -> AppResult<Vec<BillingLine>> {
    let client = AliyunBssClient::from_credentials(credentials, config)?;
    let days = days.clamp(1, 90);
    let start_date = Utc::now().date_naive() - Duration::days(days - 1);
    let mut lines = Vec::new();

    for offset in 0..days {
        if let Some(hook) = progress.as_mut() {
            if !hook(offset as usize + 1, days as usize) {
                break;
            }
        }
        let date = start_date + Duration::days(offset);
        lines.extend(fetch_bss_pages(date, |params| client.call(params)).await?);
    }
    Ok(lines)
}

fn daily_params(date: NaiveDate) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "Period".into(),
            json!({"Granularity":"DAILY","StartTime":date,"EndTime":date}).to_string(),
        ),
        ("MaxResults".into(), "100".into()),
    ])
}

async fn fetch_bss_pages<F, Fut>(date: NaiveDate, call: F) -> AppResult<Vec<BillingLine>>
where
    F: FnMut(BTreeMap<String, String>) -> Fut,
    Fut: std::future::Future<Output = AppResult<Value>>,
{
    let mut params = daily_params(date);
    params.insert("DimensionType".into(), "BILLING_ITEM".into());
    fetch_daily_pages(BSS_ACTION, date, params, call, |row| {
        parse_bss_row(row, date)
    })
    .await
}

async fn fetch_daily_pages<T, F, Fut>(
    action: &str,
    date: NaiveDate,
    mut params: BTreeMap<String, String>,
    mut call: F,
    parse: impl Fn(&Value) -> AppResult<T>,
) -> AppResult<Vec<T>>
where
    F: FnMut(BTreeMap<String, String>) -> Fut,
    Fut: std::future::Future<Output = AppResult<Value>>,
{
    let mut lines = Vec::new();
    let mut seen_tokens = HashSet::new();
    let mut seen_rows = HashSet::new();

    loop {
        let body = call(params.clone()).await?;
        let page = body["Data"].as_array().ok_or_else(|| {
            AppError::Cloud(format!(
                "Aliyun {action} did not return a Data array for {date}"
            ))
        })?;
        for row in page {
            if let Some(hash_key) = field(row, "HashKey") {
                if !seen_rows.insert(hash_key.to_owned()) {
                    return Err(AppError::Cloud(format!(
                        "Aliyun {action} returned a repeated billing row for {date}"
                    )));
                }
            }
            lines.push(parse(row)?);
        }

        match &body["NextToken"] {
            Value::Null => return Ok(lines),
            Value::String(token) if token.is_empty() => return Ok(lines),
            Value::String(token) if seen_tokens.insert(token.clone()) => {
                params.insert("NextToken".into(), token.clone());
            }
            _ => {
                return Err(AppError::Cloud(format!(
                    "Aliyun {action} returned an invalid or repeated pagination token for {date}"
                )));
            }
        }
    }
}

/// Import BSS line items for a cloud account (insert into `raw_expenses`
/// only — aggregation is a separate phase).
///
/// `progress` is called every 100 daily resource groups; returning
/// `false` aborts the insert loop early (cooperative cancellation).
pub async fn import_line_items(
    state: &AppState,
    org_id: Uuid,
    account_id: Uuid,
    items: Vec<BssLineItem>,
    progress: Option<&mut (dyn FnMut(usize, usize) -> bool + Send)>,
) -> AppResult<u32> {
    super::ingest::import_daily(
        state,
        org_id,
        account_id,
        normalize_mock_items(items),
        progress,
    )
    .await
}

pub(super) fn normalize_mock_items(items: Vec<BssLineItem>) -> Vec<BillingLine> {
    items
        .into_iter()
        .map(|item| {
            let evidence = serde_json::json!(item);
            let resource_type =
                classify_bss_type(&item.product_code, item.product_name.as_deref()).to_string();
            BillingLine {
                evidence,
                resource_id: item.instance_id,
                resource_name: item.instance_name,
                resource_type,
                region: item.region,
                service: item.product_code,
                date: item.bill_date,
                amount: item.pretax_amount,
                currency: item.currency,
                tags: item.tags,
            }
        })
        .collect()
}

/// Re-aggregate raw_expenses → expenses for the given account.
pub async fn aggregate_to_expenses(
    state: &AppState,
    org_id: Uuid,
    account_id: Uuid,
) -> AppResult<()> {
    super::ingest::aggregate(state, org_id, account_id).await
}

/// Generate mock Aliyun billing data for development/testing
pub fn generate_mock_bss_data(days: i64) -> Vec<BssLineItem> {
    (0..days).flat_map(generate_mock_bss_data_for_day).collect()
}

/// One day's worth of mock BSS items, `offset` days before today. Lets the
/// async worker stream mock data day-by-day with progress ticks.
pub fn generate_mock_bss_data_for_day(offset: i64) -> Vec<BssLineItem> {
    use chrono::Duration;
    let date = chrono::Utc::now().date_naive() - Duration::days(offset);
    let products = [
        ("ecs", 4.20),
        ("oss", 0.60),
        ("rds", 6.80),
        ("slb", 0.90),
        ("eip", 0.01),
        ("snapshot", 0.30),
        ("nlb", 1.20),
    ];

    products
        .iter()
        .map(|(product, base_cost)| BssLineItem {
            instance_id: format!("{}-aliyun-mock-001", product),
            instance_name: Some(format!("aliyun-{}-001", product)),
            product_code: product.to_string(),
            product_name: None,
            bill_date: date,
            region: Some("cn-hangzhou".into()),
            zone: None,
            resource_type: Some(classify_bss_type(product, None).to_string()),
            subscription_type: Some("PayAsYouGo".into()),
            billing_item: None,
            pretax_amount: base_cost * (0.9 + seed_factor(offset)),
            currency: "CNY".into(),
            tags: serde_json::json!({ "env": "mock", "provider": "aliyun" }),
        })
        .collect()
}

fn seed_factor(seed: i64) -> f64 {
    let x = (seed * 987654 + 13) % 100;
    x as f64 / 500.0
}

#[cfg(test)]
mod tests {
    use super::*;
    fn billing_date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 1).unwrap()
    }

    fn bill(hash: &str) -> Value {
        json!({
            "BillingDate": "2026-10-01",
            "ProductCode": "ecs",
            "Currency": "CNY",
            "RequireAmount": "1.2300000000",
            "HashKey": hash,
        })
    }

    #[tokio::test]
    async fn follows_bss_tokens_until_exhausted() {
        let requests = std::cell::RefCell::new(Vec::new());
        let rows = fetch_bss_pages(billing_date(), |params| {
            let token = params.get("NextToken").cloned();
            requests.borrow_mut().push(params);
            std::future::ready(Ok(match token.as_deref() {
                None => json!({"Data": [bill("first")], "NextToken": "next"}),
                Some("next") => json!({"Data": [bill("second")], "NextToken": ""}),
                _ => panic!("unexpected token"),
            }))
        })
        .await
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].evidence["hash_key"], "second");
        let requests = requests.borrow();
        assert_eq!(requests[0]["MaxResults"], "100");
        assert_eq!(requests[0]["DimensionType"], "BILLING_ITEM");
        assert_eq!(
            serde_json::from_str::<Value>(&requests[0]["Period"]).unwrap(),
            json!({"Granularity": "DAILY", "StartTime": "2026-10-01", "EndTime": "2026-10-01"}),
        );
        assert!(!requests[0].contains_key("NextToken"));
        let mut expected = requests[0].clone();
        expected.insert("NextToken".into(), "next".into());
        assert_eq!(requests[1], expected);
    }

    #[tokio::test]
    async fn rejects_repeated_bss_pagination_tokens() {
        let result = fetch_bss_pages(billing_date(), |_| {
            std::future::ready(Ok(json!({"Data": [], "NextToken": "same"})))
        })
        .await;
        assert!(
            matches!(result, Err(AppError::Cloud(message)) if message.contains("pagination token"))
        );
    }

    #[tokio::test]
    async fn rejects_invalid_pages_and_repeated_rows() {
        let empty = fetch_bss_pages(billing_date(), |_| {
            std::future::ready(Ok(json!({"Data": []})))
        })
        .await
        .unwrap();
        assert!(empty.is_empty());

        let invalid = fetch_bss_pages(billing_date(), |_| {
            std::future::ready(Ok(json!({"Data": {"Items": []}})))
        })
        .await;
        assert!(matches!(invalid, Err(AppError::Cloud(message)) if message.contains("Data array")));

        let repeated = fetch_bss_pages(billing_date(), |params| {
            let next = if params.contains_key("NextToken") {
                ""
            } else {
                "next"
            };
            std::future::ready(Ok(json!({"Data": [bill("same")], "NextToken": next})))
        })
        .await;
        assert!(
            matches!(repeated, Err(AppError::Cloud(message)) if message.contains("repeated billing row"))
        );
    }

    #[test]
    fn test_classify_bss_type_known_codes() {
        assert_eq!(classify_bss_type("ecs", None), "instance");
        assert_eq!(classify_bss_type("rds", None), "rds_instance");
        assert_eq!(classify_bss_type("slb", None), "load_balancer");
        assert_eq!(classify_bss_type("alb", None), "load_balancer");
        assert_eq!(classify_bss_type("nlb", None), "load_balancer");
        assert_eq!(classify_bss_type("eip", None), "ip_address");
        assert_eq!(classify_bss_type("snapshot", None), "snapshot");
        assert_eq!(classify_bss_type("oss", None), "bucket");
    }

    #[test]
    fn test_classify_bss_type_falls_back_to_product_name() {
        assert_eq!(
            classify_bss_type("unknown-code", Some("云服务器 ECS")),
            "instance"
        );
        assert_eq!(
            classify_bss_type("unknown-code", Some("对象存储 OSS")),
            "bucket"
        );
        assert_eq!(
            classify_bss_type("unknown-code", Some("弹性公网IP")),
            "ip_address"
        );
        assert_eq!(
            classify_bss_type("unknown-code", Some("负载均衡")),
            "load_balancer"
        );
        assert_eq!(
            classify_bss_type("unknown-code", Some("云数据库 RDS")),
            "rds_instance"
        );
        assert_eq!(classify_bss_type("unknown-code", Some("快照")), "snapshot");
        assert_eq!(classify_bss_type("unknown-code", Some("云监控")), "other");
        assert_eq!(classify_bss_type("unknown-code", None), "other");
    }

    #[test]
    fn maps_resource_id_and_signed_payable_amount() {
        let mut row = bill("summary-key");
        row["ResourceId"] = json!("i-bp1abc");
        row["InstanceId"] = json!("i-bp1abc-meter");
        row["InstanceName"] = json!("web-01");
        row["ProductName"] = json!("云服务器 ECS");
        row["RequireAmount"] = json!("-42.2500000000");
        row["ListPrice"] = json!("100");
        row["Currency"] = json!("USD");
        row["RegionCode"] = json!("cn-hangzhou");
        row["BillingItemName"] = json!("云盘");
        let line = parse_bss_row(&row, billing_date()).unwrap();
        assert_eq!(line.resource_id, "i-bp1abc");
        assert_eq!(line.resource_type, "instance");
        assert_eq!(line.amount, -42.25);
        assert_eq!(line.currency, "USD");
        assert_eq!(line.region.as_deref(), Some("cn-hangzhou"));
        assert_eq!(line.evidence["billing_item"], "云盘");
        assert_eq!(line.evidence["instance_id"], "i-bp1abc-meter");
        assert_eq!(line.evidence["require_amount"], "-42.2500000000");
    }

    #[test]
    fn handles_unallocated_charges_and_rejects_incomplete_rows() {
        let mut row = bill("summary-key");
        assert_eq!(
            parse_bss_row(&row, billing_date()).unwrap().resource_id,
            "aliyun-unallocated:ecs"
        );
        row["ResourceId"] = json!("");
        row["InstanceId"] = json!("i-fallback");
        assert_eq!(
            parse_bss_row(&row, billing_date()).unwrap().resource_id,
            "i-fallback"
        );
        assert!(parse_bss_row(&row, billing_date().succ_opt().unwrap()).is_err());

        for bad_amount in [Value::Null, json!("NaN"), json!("")] {
            row["RequireAmount"] = bad_amount;
            assert!(parse_bss_row(&row, billing_date()).is_err());
        }
    }
}
