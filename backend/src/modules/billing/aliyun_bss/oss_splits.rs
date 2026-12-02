//! Supplement the existing consumption ledger with the resource owner's OSS split bill.
use super::*;
use crate::modules::jobs;
use rust_decimal::Decimal;

const ACTION: &str = "ListSplitSummary";

fn split_item(row: &Value, date: NaiveDate, account: Uuid, owner: &str) -> AppResult<Value> {
    let invalid = |key: &str| {
        AppError::Cloud(format!(
            "Aliyun {ACTION} returned an invalid {key} for {date}"
        ))
    };
    if field(row, "BillingDate").and_then(|v| v.parse::<NaiveDate>().ok()) != Some(date)
        || field(row, "ProductCode") != Some("oss")
        || field(row, "ResourceOwnerAccountId") != Some(owner)
    {
        return Err(invalid("resource owner, product or billing date"));
    }
    let amount = field(row, "RequireAmount").ok_or_else(|| invalid("amount"))?;
    Decimal::from_str_exact(amount).map_err(|_| invalid("decimal amount"))?;
    let currency = field(row, "Currency")
        .filter(|v| v.len() == 3 && v.bytes().all(|c| c.is_ascii_uppercase()))
        .ok_or_else(|| invalid("currency"))?;
    let instance = field(row, "InstanceId").ok_or_else(|| invalid("billing instance"))?;
    let item = field(row, "BillingItemCode").ok_or_else(|| invalid("billing item"))?;
    let id = field(row, "SplitItemId").unwrap_or("");
    let name = field(row, "SplitItemName").unwrap_or("");
    // Unsupported/unsplit identifiers are retained as evidence within their parent bill.
    Ok(
        json!({"day":date,"account_id":account,"owner":owner,"instance_id":instance,
        "bucket_id":id,"bucket_name":name,"item_code":item,
        "item_name":field(row,"BillingItemName").unwrap_or(""),"currency":currency,"amount":amount,
        "hash":field(row,"HashKey").unwrap_or(""),"line_type":field(row,"LineItemType").unwrap_or("")}),
    )
}

pub(in crate::modules::billing) async fn refresh_recent_splits(
    state: &AppState,
    org: Uuid,
    account: Uuid,
    job: Uuid,
    credentials: &Value,
    config: &Value,
    days: i64,
) -> AppResult<Option<(i64, usize)>> {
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
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        .ok_or_else(|| AppError::Cloud("Aliyun STS did not identify the resource owner".into()))?;
    if config["ram_account_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .is_some_and(|v| v != owner)
    {
        return Err(AppError::Validation(
            "Aliyun RAM account ID differs from its connection".into(),
        ));
    }
    // Split bills may arrive 72 hours after the consumption bill.
    let days = days.clamp(7, 90);
    let today = Utc::now().date_naive();
    let mut row_count = 0;
    for offset in 0..days {
        if !jobs::report_progress(
            &state.db,
            job,
            "bucket_splits",
            Some(offset as i32),
            Some(days as i32),
        )
        .await
        {
            return Ok(None);
        }
        let date = today - Duration::days(days - 1 - offset);
        let mut params = daily_params(date);
        params.insert(
            "CommonFilters".into(),
            json!([
                {"FilterField":"ProductCode","Operation":"IN","Values":["oss"]},
                {"FilterField":"ResourceOwnerAccountId","Operation":"IN","Values":[owner]}
            ])
            .to_string(),
        );
        let rows = fetch_daily_pages(
            ACTION,
            date,
            params,
            |params| client.rpc(&client.endpoint, ACTION, BSS_VERSION, params),
            |row| split_item(row, date, account, owner),
        )
        .await?;
        let mut tx = state.db.begin().await?;
        let active = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM sync_jobs WHERE id=$1 AND status='running' FOR UPDATE",
        )
        .bind(job)
        .fetch_optional(&mut *tx)
        .await?;
        if active.is_none() {
            return Ok(None);
        }
        row_count += rows.len();
        sqlx::query("SELECT storage_apply_oss_split_day($1,$2,$3,$4,$5)")
            .bind(org)
            .bind(account)
            .bind(date)
            .bind(owner)
            .bind(Value::Array(rows))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(Some((days, row_count)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_identity_requires_the_owner_and_preserves_provider_identifiers() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
        let id = Uuid::new_v4();
        let mut row = json!({"ProductCode":"oss","BillingDate":"2026-10-01","ResourceOwnerAccountId":"123",
            "InstanceId":"region;standard","BillingItemCode":"storage","Currency":"CNY","RequireAmount":"0.0000000137","SplitItemId":"wms-prod","SplitItemName":"wms-prod"});
        assert_eq!(
            split_item(&row, date, id, "123").unwrap()["amount"],
            "0.0000000137"
        );
        assert!(split_item(&row, date, id, "456").is_err());
        row["SplitItemName"] = json!("other-bucket");
        assert_eq!(
            split_item(&row, date, id, "123").unwrap()["bucket_name"],
            "other-bucket"
        );
        row["SplitItemId"] = json!("UNSPLIT_ITEM");
        row["SplitItemName"] = json!("-");
        assert_eq!(
            split_item(&row, date, id, "123").unwrap()["bucket_id"],
            "UNSPLIT_ITEM"
        );
        row["RequireAmount"] = json!("NaN");
        assert!(split_item(&row, date, id, "123").is_err());
    }
}
