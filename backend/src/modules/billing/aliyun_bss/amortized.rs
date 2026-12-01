//! Aliyun subscription costs are supplemental to the cash bill.
use super::*;

use crate::modules::jobs;
use chrono::{DateTime, Datelike, Months};
use chrono_tz::Asia::Shanghai;
use futures_util::{stream, StreamExt, TryStreamExt};
use rust_decimal::Decimal;
use std::collections::{BTreeSet, HashMap};
use std::future::Future;

const MONTHLY_ACTION: &str = "DescribeInstanceAmortizedCostByAmortizationPeriod";
const ORDER_LIST: &str = "GetOrders";
const ORDER_DETAIL: &str = "GetOrderDetail";
const PAGE_LIMIT: usize = 1_000;

#[derive(sqlx::FromRow)]
struct PrepaidReceipt {
    cloud_resource_id: String,
    payment_date: NaiveDate,
    currency: String,
    product: String,
    amount: String,
    has_order: bool,
    use_order_fallback: bool,
}

#[derive(Serialize)]
struct MonthlyCost {
    cloud_resource_id: String,
    currency: String,
    consume_month: NaiveDate,
    cost: Decimal,
    cash_amount: Decimal,
}

#[derive(Serialize)]
struct SubscriptionOrder {
    cloud_resource_id: String,
    currency: String,
    payment_date: NaiveDate,
    service_start: DateTime<Utc>,
    service_end: DateTime<Utc>,
    cost: Decimal,
    order_id: String,
    sub_order_id: String,
}

#[derive(Default, Serialize)]
pub(in crate::modules::billing) struct RefreshResult {
    monthly_rows: usize,
    order_rows: usize,
    order_failed_batches: usize,
    monthly_error: Option<String>,
    order_error: Option<String>,
}

async fn retry_order_request<F, Request>(mut request: F) -> AppResult<Value>
where
    F: FnMut() -> Request,
    Request: Future<Output = Result<Value, (AppError, bool)>>,
{
    let mut backoffs = [250, 750].into_iter();
    loop {
        match request().await {
            Ok(response) => return Ok(response),
            Err((error, retryable)) => {
                let Some(delay) = backoffs.next().filter(|_| retryable) else {
                    return Err(error);
                };
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }
        }
    }
}

async fn order_rpc(
    client: &AliyunBssClient,
    action: &str,
    params: BTreeMap<String, String>,
) -> AppResult<Value> {
    // Each attempt signs again to get a fresh timestamp and nonce.
    retry_order_request(|| {
        client.rpc_attempt(&client.endpoint, action, BSS_VERSION, params.clone())
    })
    .await
}

fn month_start(day: NaiveDate) -> NaiveDate {
    day.with_day(1).expect("every month has a first day")
}

fn parse_month(value: &str) -> Option<NaiveDate> {
    match value.len() {
        6 => NaiveDate::parse_from_str(&format!("{value}01"), "%Y%m%d").ok(),
        7 => NaiveDate::parse_from_str(&format!("{value}-01"), "%Y-%m-%d").ok(),
        _ => None,
    }
}

fn decimal(value: &Value) -> Option<Decimal> {
    let text = value.as_number().map(ToString::to_string);
    let text = value.as_str().or(text.as_deref())?;
    Decimal::from_str_exact(text)
        .or_else(|_| Decimal::from_scientific(text))
        .ok()
}

fn verified_owner(value: &Value, key: &str, owner: &str) -> bool {
    field(value, key) == Some(owner)
        || value[key]
            .as_u64()
            .is_some_and(|id| id.to_string() == owner)
}

fn parse_monthly_row(
    row: &Value,
    month: NaiveDate,
    owner: &str,
    currencies: &HashMap<&str, Option<&str>>,
) -> AppResult<Option<MonthlyCost>> {
    if !verified_owner(row, "BillOwnerID", owner) {
        return Err(AppError::Cloud(
            "Aliyun subscription cost returned a different resource owner".into(),
        ));
    }
    if field(row, "SubscriptionType") != Some("Subscription")
        || field(row, "AmortizationPeriod").and_then(parse_month) != Some(month)
    {
        return Err(AppError::Cloud(
            "Aliyun subscription cost returned a different subscription type or month".into(),
        ));
    }
    if field(row, "AmortizationStatus") != Some("amortized") {
        return Ok(None);
    }
    let Some(resource) = field(row, "InstanceID") else {
        return Ok(None);
    };
    // A split-item row can share its parent ID. Avoid counting it as a second parent charge.
    if field(row, "SplitItemID").is_some_and(|split| split != resource) {
        return Ok(None);
    }
    // The legacy monthly endpoint omits Currency. Require a unique currency on the
    // account's receipts for this exact resource, rather than the display currency.
    let Some(Some(currency)) = currencies.get(resource) else {
        return Ok(None);
    };
    let parsed = (|| {
        Some(MonthlyCost {
            cloud_resource_id: resource.to_string(),
            currency: currency.to_string(),
            consume_month: field(row, "ConsumePeriod").and_then(parse_month)?,
            cost: decimal(&row["CurrentAmortizationPretaxAmount"])?,
            cash_amount: decimal(&row["PretaxAmount"])?,
        })
    })();
    parsed.map(Some).ok_or_else(|| {
        AppError::Cloud(
            "Aliyun subscription cost returned an incomplete amount or payment month".into(),
        )
    })
}

async fn fetch_month(
    client: &AliyunBssClient,
    month: NaiveDate,
    owner: &str,
    currencies: &HashMap<&str, Option<&str>>,
) -> AppResult<Vec<MonthlyCost>> {
    let mut params = BTreeMap::from([
        ("BillingCycle".into(), month.format("%Y-%m").to_string()),
        ("BillOwnerIdList.1".into(), owner.to_string()),
        ("SubscriptionType".into(), "Subscription".into()),
        ("MaxResults".into(), "100".into()),
    ]);
    let mut tokens = HashSet::new();
    let mut seen = 0;
    let mut grouped: BTreeMap<(_, _, _), MonthlyCost> = BTreeMap::new();
    for _ in 0..PAGE_LIMIT {
        let response = client
            .rpc(
                &client.endpoint,
                MONTHLY_ACTION,
                "2017-12-14",
                params.clone(),
            )
            .await?;
        let data = &response["Data"];
        if seen == 0 && data["TotalCount"].as_u64() == Some(0) && field(data, "NextToken").is_none()
        {
            return Ok(Vec::new());
        }
        let rows = data["Items"].as_array().ok_or_else(|| {
            AppError::Cloud("Aliyun subscription cost response has no item list".into())
        })?;
        seen += rows.len();
        for row in rows {
            if let Some(item) = parse_monthly_row(row, month, owner, currencies)? {
                let key = (
                    item.cloud_resource_id.clone(),
                    item.currency.clone(),
                    item.consume_month,
                );
                let total = grouped.entry(key).or_insert_with(|| MonthlyCost {
                    cost: Decimal::ZERO,
                    cash_amount: Decimal::ZERO,
                    ..item
                });
                total.cost += item.cost;
                total.cash_amount += item.cash_amount;
            }
        }
        let Some(token) = field(data, "NextToken") else {
            if data["TotalCount"]
                .as_u64()
                .is_some_and(|total| total != seen as u64)
            {
                return Err(AppError::Cloud(
                    "Aliyun subscription cost pagination is incomplete".into(),
                ));
            }
            return Ok(grouped.into_values().collect());
        };
        if !tokens.insert(token.to_string()) {
            break;
        }
        params.insert("NextToken".into(), token.to_string());
    }
    Err(AppError::Cloud(
        "Aliyun subscription cost pagination did not terminate".into(),
    ))
}

fn orders(response: &Value) -> AppResult<&[Value]> {
    let data = &response["Data"];
    if data["TotalCount"].as_u64() == Some(0) {
        return Ok(&[]);
    }
    data["OrderList"]["Order"]
        .as_array()
        .or_else(|| data["OrderList"].as_array())
        .map(Vec::as_slice)
        .ok_or_else(|| AppError::Cloud("Aliyun order response has no order list".into()))
}

fn paid_terms(row: &Value) -> Option<(NaiveDate, &str, Decimal)> {
    if field(row, "SubscriptionType") != Some("Subscription")
        || !field(row, "PaymentStatus")?.eq_ignore_ascii_case("Paid")
        || !matches!(field(row, "OrderType")?, "New" | "Renew")
    {
        return None;
    }
    let payment = field(row, "PaymentTime")?.parse::<DateTime<Utc>>().ok()?;
    let currency = field(row, "Currency")?;
    let cost = decimal(&row["PretaxAmount"])?;
    (cost > Decimal::ZERO).then_some((
        payment.with_timezone(&Shanghai).date_naive(),
        currency,
        cost,
    ))
}

fn parse_order(row: &Value, receipts: &[&PrepaidReceipt]) -> Option<SubscriptionOrder> {
    let (payment_date, currency, cost) = paid_terms(row)?;
    let instances: Vec<String> = serde_json::from_str(field(row, "InstanceIds")?).ok()?;
    let [resource] = instances.as_slice() else {
        return None;
    };
    let service_start = field(row, "UsageStartTime")?
        .parse::<DateTime<Utc>>()
        .ok()?;
    let service_end = field(row, "UsageEndTime")?.parse::<DateTime<Utc>>().ok()?;
    if service_end <= service_start
        || !receipts.iter().any(|receipt| {
            receipt.cloud_resource_id == *resource
                && receipt.payment_date == payment_date
                && receipt.currency == currency
                && Decimal::from_str_exact(&receipt.amount).ok() == Some(cost)
        })
    {
        return None;
    }
    Some(SubscriptionOrder {
        cloud_resource_id: resource.clone(),
        currency: currency.to_string(),
        payment_date,
        service_start,
        service_end,
        cost,
        order_id: field(row, "OrderId")?.to_string(),
        sub_order_id: field(row, "SubOrderId")?.to_string(),
    })
}

async fn order_ids(
    client: &AliyunBssClient,
    month: NaiveDate,
    product: &str,
    expected: &HashSet<(NaiveDate, &str)>,
) -> AppResult<Vec<String>> {
    let timezone = |date: NaiveDate| {
        date.and_hms_opt(0, 0, 0)
            .expect("midnight")
            .and_local_timezone(Shanghai)
            .single()
            .expect("modern Shanghai midnight is unambiguous")
            .with_timezone(&Utc)
    };
    let begin = timezone(month);
    let end = (timezone(month + Months::new(1)) - Duration::seconds(1)).min(Utc::now());
    let mut ids = BTreeSet::new();
    let mut seen = HashSet::new();
    let mut params = BTreeMap::from([
        (
            "CreateTimeStart".into(),
            begin.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ),
        (
            "CreateTimeEnd".into(),
            end.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        ),
        ("SubscriptionType".into(), "Subscription".into()),
        ("ProductCode".into(), product.to_string()),
        ("PaymentStatus".into(), "Paid".into()),
        ("PageSize".into(), "20".into()),
    ]);
    for page in 1..=PAGE_LIMIT {
        params.insert("PageNum".into(), page.to_string());
        let data = order_rpc(client, ORDER_LIST, params.clone()).await?;
        let rows = orders(&data)?;
        for row in rows {
            let id = field(row, "OrderId")
                .ok_or_else(|| AppError::Cloud("Aliyun order is missing an order ID".into()))?;
            if !seen.insert(id.to_string()) {
                return Err(AppError::Cloud(
                    "Aliyun order listing repeated an order across pages".into(),
                ));
            }
            // A parent order can combine prices for multiple resource suborders.
            // Only GetOrderDetail has the amount that can match one receipt.
            if paid_terms(row).is_some_and(|(day, currency, _)| expected.contains(&(day, currency)))
            {
                ids.insert(id.to_string());
            }
        }
        let total = data["Data"]["TotalCount"]
            .as_u64()
            .ok_or_else(|| AppError::Cloud("Aliyun order response has no total count".into()))?;
        if seen.len() as u64 == total {
            return Ok(ids.into_iter().collect());
        }
        if rows.is_empty() || seen.len() as u64 > total {
            break;
        }
    }
    Err(AppError::Cloud(
        "Aliyun order listing did not provide a complete snapshot".into(),
    ))
}

async fn fetch_order_batch(
    client: &AliyunBssClient,
    month: NaiveDate,
    product: &str,
    receipts: &[&PrepaidReceipt],
) -> AppResult<Vec<SubscriptionOrder>> {
    let expected = receipts
        .iter()
        .map(|receipt| (receipt.payment_date, receipt.currency.as_str()))
        .collect();
    let ids = order_ids(client, month, product, &expected).await?;
    let matched = stream::iter(ids)
        .map(|id| async move {
            let response = order_rpc(
                client,
                ORDER_DETAIL,
                BTreeMap::from([("OrderId".into(), id)]),
            )
            .await?;
            Ok::<_, AppError>(
                orders(&response)?
                    .iter()
                    .filter_map(|row| parse_order(row, receipts))
                    .collect::<Vec<_>>(),
            )
        })
        .buffer_unordered(4)
        .try_collect::<Vec<_>>()
        .await?;
    Ok(matched.into_iter().flatten().collect())
}

async fn refresh_orders(
    client: &AliyunBssClient,
    state: &AppState,
    job: Uuid,
    org: Uuid,
    account: Uuid,
    receipts: &[PrepaidReceipt],
    result: &mut RefreshResult,
) -> AppResult<bool> {
    let mut windows: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for receipt in receipts {
        if !receipt.has_order && receipt.use_order_fallback {
            windows
                .entry((month_start(receipt.payment_date), receipt.product.as_str()))
                .or_default()
                .push(receipt);
        }
    }
    for ((month, product), receipts) in windows {
        if !jobs::report_progress(&state.db, job, "subscription_costs", None, None).await {
            return Ok(false);
        }
        match fetch_order_batch(client, month, product, &receipts).await {
            Ok(rows) => {
                // Publish only after the listing and every matching detail have finished.
                if !rows.is_empty() && !publish_orders(state, job, org, account, &rows).await? {
                    return Ok(false);
                }
                result.order_rows += rows.len();
            }
            Err(error) => {
                result.order_failed_batches += 1;
                result.order_error.get_or_insert_with(|| {
                    format!(
                        "{} {month}: {error}",
                        diagnostic_id(Some(product)).unwrap_or("unknown product")
                    )
                });
            }
        }
    }
    Ok(true)
}

async fn verified_receipts(
    state: &AppState,
    org: Uuid,
    account: Uuid,
    owner: &str,
    today: NaiveDate,
) -> AppResult<Vec<PrepaidReceipt>> {
    Ok(sqlx::query_as::<_, PrepaidReceipt>(
        r#"
        WITH paid AS (
          SELECT raw.cloud_resource_id,raw.billing_period AS payment_date,trim(raw.currency) AS currency,
                 min(item->>'product_code') AS product,sum((item->>'original_amount')::numeric)::text AS amount
          FROM raw_expenses raw
          CROSS JOIN LATERAL jsonb_array_elements(
            CASE WHEN jsonb_typeof(raw.cloud_specific->'line_items')='array'
              THEN raw.cloud_specific->'line_items' ELSE '[]'::jsonb END
          ) AS li(item)
          WHERE (raw.organization_id,raw.cloud_account_id)=($1,$2)
            AND raw.billing_period BETWEEN $4 AND $5
            AND item->>'source'='ListConsumeSummary'
            AND item->>'line_item_type'='订阅预付费用'
            AND item->>'original_currency'=trim(raw.currency)
            AND item->>'original_amount' ~ '^[+-]?[0-9]+([.][0-9]+)?$'
          GROUP BY 1,2,3
          HAVING sum((item->>'original_amount')::numeric)>0
             AND bool_and(coalesce(nullif(item->>'resource_owner_account_id',''),$3)=$3)
        )
        SELECT *,EXISTS(
          SELECT FROM aliyun_subscription_orders o
          WHERE (o.organization_id,o.cloud_account_id,o.cloud_resource_id,o.currency,o.payment_date,o.cost)
             =($1,$2,paid.cloud_resource_id,paid.currency,paid.payment_date,paid.amount::numeric)
        ) AS has_order,
        -- ECS receipts can supply ACK node costs even when there is no direct CI
        -- binding. Other products only need order evidence for service-bound CIs.
        (paid.product='ecs' OR EXISTS(
          SELECT FROM ci_finops_resource_ids i
          JOIN service_cis b ON b.ci_id=i.ci_id
          JOIN services s ON s.id=b.service_id AND s.organization_id=i.organization_id AND s.deleted_at IS NULL
          WHERE i.organization_id=$1 AND (i.cloud_account_id=$2 OR i.cloud_account_id IS NULL)
            AND i.cloud_resource_id=paid.cloud_resource_id
        )) AS use_order_fallback FROM paid
        "#,
    )
    .bind(org).bind(account).bind(owner).bind(today - Months::new(12)).bind(today)
    .fetch_all(&state.db).await?)
}

async fn locked_job(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    job: Uuid,
    org: Uuid,
    account: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM sync_jobs WHERE (id,organization_id,cloud_account_id)=($1,$2,$3) AND status='running' FOR UPDATE"
    ).bind(job).bind(org).bind(account).fetch_optional(&mut **tx).await?.is_some())
}

async fn publish_month(
    state: &AppState,
    job: Uuid,
    org: Uuid,
    account: Uuid,
    month: NaiveDate,
    rows: &[MonthlyCost],
) -> AppResult<bool> {
    let mut tx = state.db.begin().await?;
    if !locked_job(&mut tx, job, org, account).await? {
        return Ok(false);
    }
    // An empty response, especially on the first days of a month, is not evidence
    // that already recognized costs disappeared.
    if !rows.is_empty() {
        sqlx::query(
            r#"
            WITH incoming AS MATERIALIZED (
              SELECT * FROM jsonb_to_recordset($4) AS draft(
                 cloud_resource_id text,currency text,consume_month date,cost numeric,cash_amount numeric)
            ), discarded AS (
              DELETE FROM aliyun_subscription_monthly_costs stored
              WHERE (stored.organization_id,stored.cloud_account_id,stored.month)=($1,$2,$3)
                AND NOT EXISTS (
                  SELECT FROM incoming i WHERE (i.cloud_resource_id,i.currency,i.consume_month)
                    =(stored.cloud_resource_id,stored.currency,stored.consume_month))
            )
            INSERT INTO aliyun_subscription_monthly_costs(
              organization_id,cloud_account_id,month,cloud_resource_id,currency,consume_month,cost,cash_amount)
            SELECT $1,$2,$3,cloud_resource_id,currency,consume_month,cost,cash_amount FROM incoming
            ON CONFLICT (cloud_account_id,cloud_resource_id,currency,month,consume_month)
            DO UPDATE SET cost=EXCLUDED.cost,cash_amount=EXCLUDED.cash_amount,updated_at=now()
            WHERE aliyun_subscription_monthly_costs.organization_id=EXCLUDED.organization_id
            "#,
        ).bind(org).bind(account).bind(month).bind(json!(rows)).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(true)
}

async fn publish_orders(
    state: &AppState,
    job: Uuid,
    org: Uuid,
    account: Uuid,
    rows: &[SubscriptionOrder],
) -> AppResult<bool> {
    let mut tx = state.db.begin().await?;
    if !locked_job(&mut tx, job, org, account).await? {
        return Ok(false);
    }
    sqlx::query(
        r#"
        INSERT INTO aliyun_subscription_orders (
          organization_id,cloud_account_id,cloud_resource_id,currency,payment_date,service_start,service_end,cost,order_id,sub_order_id)
        SELECT $1,$2,cloud_resource_id,currency,payment_date,service_start,service_end,cost,order_id,sub_order_id
        FROM jsonb_to_recordset($3) AS draft(
          cloud_resource_id text,currency text,payment_date date,service_start timestamptz,service_end timestamptz,
          cost numeric,order_id text,sub_order_id text)
        ON CONFLICT (cloud_account_id,order_id,sub_order_id)
        DO UPDATE SET payment_date=EXCLUDED.payment_date,service_start=EXCLUDED.service_start,
          service_end=EXCLUDED.service_end,cost=EXCLUDED.cost,updated_at=now()
        WHERE (aliyun_subscription_orders.organization_id,aliyun_subscription_orders.cloud_resource_id,aliyun_subscription_orders.currency)
          =(EXCLUDED.organization_id,EXCLUDED.cloud_resource_id,EXCLUDED.currency)
        "#,
    ).bind(org).bind(account).bind(json!(rows)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

pub(in crate::modules::billing) async fn refresh_subscription_costs(
    state: &AppState,
    org: Uuid,
    account: Uuid,
    job: Uuid,
    credentials: &Value,
    config: &Value,
    days: i64,
) -> AppResult<Option<RefreshResult>> {
    let client = AliyunBssClient::from_credentials(credentials, config)?;
    let identity = client
        .rpc(
            "sts.aliyuncs.com",
            "GetCallerIdentity",
            "2015-04-01",
            BTreeMap::new(),
        )
        .await?;
    let owner = field(&identity, "AccountId")
        .filter(|id| id.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| AppError::Cloud("Aliyun STS did not identify the resource owner".into()))?;
    if field(config, "ram_account_id").is_some_and(|configured| configured != owner) {
        return Err(AppError::Validation(
            "Aliyun RAM account ID differs from its connection".into(),
        ));
    }
    let today = Utc::now().with_timezone(&Shanghai).date_naive();
    let receipts = verified_receipts(state, org, account, owner, today).await?;
    let mut result = RefreshResult::default();
    if receipts.is_empty() {
        return Ok(Some(result));
    }
    let mut currencies = HashMap::new();
    for receipt in &receipts {
        currencies
            .entry(receipt.cloud_resource_id.as_str())
            .and_modify(|existing| {
                if *existing != Some(receipt.currency.as_str()) {
                    *existing = None;
                }
            })
            .or_insert(Some(receipt.currency.as_str()));
    }
    let mut month = month_start(today - Duration::days(days.clamp(30, 90)));
    let last_month = month_start(today);
    while month <= last_month {
        if !jobs::report_progress(&state.db, job, "subscription_costs", None, None).await {
            return Ok(None);
        }
        match fetch_month(&client, month, owner, &currencies).await {
            Ok(rows) => {
                if !publish_month(state, job, org, account, month, &rows).await? {
                    return Ok(None);
                }
                result.monthly_rows += rows.len();
            }
            Err(error) => {
                result.monthly_error = Some(error.to_string());
                break;
            }
        }
        month = month + Months::new(1);
    }
    if !refresh_orders(&client, state, job, org, account, &receipts, &mut result).await? {
        return Ok(None);
    }
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    #[tokio::test]
    async fn retries_only_transient_order_errors_with_an_attempt_limit() {
        let mut attempts = 0;
        let retried = retry_order_request(|| {
            attempts += 1;
            ready(if attempts == 1 {
                Err((AppError::Cloud("timed out".into()), true))
            } else {
                Ok(json!({"Success":true}))
            })
        })
        .await;
        assert!(retried.is_ok());
        assert_eq!(attempts, 2);

        attempts = 0;
        let permanent = retry_order_request(|| {
            attempts += 1;
            ready(Err((AppError::Cloud("permission denied".into()), false)))
        })
        .await;
        assert!(permanent.is_err());
        assert_eq!(attempts, 1);

        attempts = 0;
        let exhausted = retry_order_request(|| {
            attempts += 1;
            ready(Err((AppError::Cloud("timed out".into()), true)))
        })
        .await;
        assert!(exhausted.is_err());
        assert_eq!(attempts, 3);
    }

    #[test]
    fn verifies_monthly_owner_and_only_uses_subscription_amount() {
        let month = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let currencies = HashMap::from([("rm-example", Some("CNY")), ("rm-ambiguous", None)]);
        let mut row = json!({
            "InstanceID":"rm-example", "BillOwnerID": 123_u64, "AmortizationPeriod":"2026-11",
            "ConsumePeriod":"202607", "AmortizationStatus":"amortized","SubscriptionType":"Subscription",
            "PretaxAmount":2083.27,"CurrentAmortizationPretaxAmount":"170.65746"
        });
        let parsed = parse_monthly_row(&row, month, "123", &currencies)
            .unwrap()
            .unwrap();
        assert_eq!(parsed.cost.to_string(), "170.65746");
        assert_eq!(parsed.cash_amount.to_string(), "2083.27");
        assert_eq!(parsed.consume_month.to_string(), "2026-07-01");
        assert!(parse_monthly_row(&row, month, "456", &currencies).is_err());
        row["SplitItemID"] = json!("different-resource");
        assert!(parse_monthly_row(&row, month, "123", &currencies)
            .unwrap()
            .is_none());
        row["SplitItemID"] = json!("");
        row["InstanceID"] = json!("rm-ambiguous");
        assert!(parse_monthly_row(&row, month, "123", &currencies)
            .unwrap()
            .is_none());
    }

    #[test]
    fn order_fallback_requires_exact_paid_single_instance_evidence() {
        let receipt = PrepaidReceipt {
            cloud_resource_id: "rm-example".to_string(),
            currency: "CNY".to_string(),
            payment_date: NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
            product: "rds".to_string(),
            amount: "654.00".to_string(),
            has_order: false,
            use_order_fallback: true,
        };
        let mut row = json!({
            "InstanceIds":"[\"rm-example\"]","OrderId":"example","SubOrderId":"example-sub",
            "PretaxAmount":"654","Currency":"CNY","SubscriptionType":"Subscription",
            "PaymentTime":"2026-06-30T21:10:00Z","UsageStartTime":"2026-07-01T02:12:07Z",
            "UsageEndTime":"2027-07-01T16:00:00Z","PaymentStatus":"Paid","OrderType":"New"
        });
        assert_eq!(
            parse_order(&row, &[&receipt]).unwrap().payment_date,
            receipt.payment_date
        );
        row["PretaxAmount"] = json!("653.00");
        assert!(parse_order(&row, &[&receipt]).is_none());
        row["PretaxAmount"] = json!("654.00");
        row["InstanceIds"] = json!("[\"rm-example\",\"rm-another\"]");
        assert!(parse_order(&row, &[&receipt]).is_none());
        row["InstanceIds"] = json!("[\"rm-example\"]");
        row["OrderType"] = json!("Upgrade");
        assert!(parse_order(&row, &[&receipt]).is_none());
    }
}
