use super::{
    send, setup,
    workspace_environment::{identity, organization},
};
use axum::{
    http::{Method, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

async fn get(app: &Router, token: &str, path: &str, expected: StatusCode) -> Value {
    let (code, body) = send(app, Method::GET, path, Some(token), None).await;
    assert_eq!(code, expected, "{path}: {body}");
    body
}

async fn source(db: &PgPool, org: Uuid, name: &str, cost: i32) -> (Uuid, Uuid) {
    let account = sqlx::query_scalar(
        "INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc)
         VALUES ($1,$2,'alibaba','') RETURNING id",
    )
    .bind(org)
    .bind(name)
    .fetch_one(db)
    .await
    .unwrap();
    let bucket = sqlx::query_scalar(
        "INSERT INTO resources(organization_id,cloud_account_id,cloud_resource_id,resource_type,name)
         VALUES ($1,$2,'shared-resource','bucket',$3) RETURNING id",
    ).bind(org).bind(account).bind(name).fetch_one(db).await.unwrap();
    sqlx::query(
        "INSERT INTO expenses(organization_id,cloud_account_id,cloud_resource_id,resource_type,service_name,
         cloud_region,date,cost,currency,tags) VALUES ($1,$2,'shared-resource','bucket','OSS',$3,'2026-10-10',$4,'CNY','{\"team\":\"storage\"}')",
    ).bind(org).bind(account).bind(name).bind(cost).execute(db).await.unwrap();
    (account, bucket)
}

#[tokio::test]
async fn financial_read_spans_granted_accounts_and_revokes_independently() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (viewer, token) = identity(&app).await;
    let (admin, admin_token) = identity(&app).await;
    let (_, prod_owner) = identity(&app).await;
    let (_, outsider) = identity(&app).await;
    let pre = organization(&app, &token).await;
    let prod = organization(&app, &prod_owner).await;
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(pre.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments VALUES($1,$3,'pre'),($2,$3,'prod')")
        .bind(pre)
        .bind(prod)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE organizations SET settings=jsonb_build_object('currency','CNY') WHERE id IN ($1,$2)")
        .bind(pre).bind(prod).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_directory_members VALUES($1,$2,true)")
        .bind(ws)
        .bind(admin)
        .execute(&db)
        .await
        .unwrap();
    let (a, _) = source(&db, pre, "Pre", 12).await;
    let (b, bucket) = source(&db, prod, "Prod", 35).await;
    let (hidden, hidden_bucket) = source(&db, prod, "Other", 90).await;
    let root = format!("/api/v1/workspaces/{ws}");
    let expenses = format!("{root}/expenses");
    let period = "start_date=2026-10-01&end_date=2026-10-31&currency=CNY";
    let accounts = format!("{root}/expense-accounts");
    let grant = format!("{root}/read-grants/expense/{b}/{viewer}");
    let prod_summary = format!("{expenses}/summary?{period}&cloud_account_id={b}");
    let ok = StatusCode::OK;
    let forbidden = StatusCode::FORBIDDEN;
    let (code, _) = send(
        &app,
        Method::PUT,
        &format!("{root}/read-grants/account/{b}/{viewer}"),
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(code, ok);
    assert_eq!(
        get(&app, &token, &accounts, ok).await["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    get(&app, &token, &prod_summary, forbidden).await;
    get(&app, &outsider, &accounts, StatusCode::NOT_FOUND).await;
    assert_eq!(
        send(&app, Method::PUT, &grant, Some(&token), None).await.0,
        forbidden
    );
    for changed in [true, false] {
        let (code, body) = send(&app, Method::PUT, &grant, Some(&admin_token), None).await;
        assert_eq!(code, ok, "{body}");
        assert_eq!(body["data"]["changed"], changed);
    }
    let ids: Vec<_> = get(&app, &token, &accounts, ok).await["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].clone())
        .collect();
    assert_eq!(ids, vec![json!(a), json!(b)]);
    let flow = get(&app, &token, &format!("{root}/data-flow"), ok).await;
    let sources = flow["data"]["accounts"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert!(sources
        .iter()
        .all(|s| s["total_cost"].is_number() && s["currency"] == "CNY"));
    assert_eq!(
        get(&app, &token, &format!("{expenses}/summary?{period}"), ok).await["data"]["total_cost"],
        47.0
    );
    assert_eq!(
        get(&app, &token, &prod_summary, ok).await["data"]["total_cost"],
        35.0
    );
    assert_eq!(
        get(
            &app,
            &token,
            &format!("{expenses}/summary?{period}&cloud_region=Pre"),
            ok
        )
        .await["data"]["total_cost"],
        12.0
    );
    let page = get(
        &app,
        &token,
        &format!("{expenses}?{period}&page=2&per_page=1"),
        ok,
    )
    .await;
    assert_eq!(page["meta"]["total"], 2);
    assert_eq!(page["data"][0]["cloud_account_id"], json!(a));
    for report in ["by-region", "by-pool", "by-service", "by-cloud", "trend"] {
        let rows = get(
            &app,
            &token,
            &format!("{expenses}/{report}?{period}&cloud_account_id={b}"),
            ok,
        )
        .await;
        assert_eq!(rows["data"][0]["cost"], 35.0, "{report}");
    }
    for report in [
        "top-resources",
        "by-tag-breakdown",
        "anomalies",
        "ri-coverage",
        "forecast",
    ] {
        get(
            &app,
            &token,
            &format!("{expenses}/{report}?{period}&cloud_account_id={b}"),
            ok,
        )
        .await;
    }
    let history = get(
        &app,
        &token,
        &format!("{expenses}/resources/shared-resource/history?{period}&cloud_account_id={b}"),
        ok,
    )
    .await;
    assert_eq!(history["summary"]["current_cost"], 35.0);
    let csv = get(
        &app,
        &token,
        &format!("{expenses}/export?{period}&cloud_account_id={b}"),
        ok,
    )
    .await;
    let mut records = csv::Reader::from_reader(csv.as_str().unwrap().as_bytes());
    let rows: Vec<_> = records.records().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get(9), Some(b.to_string().as_str()));
    let storage = format!("{root}/object-storage");
    let overview = get(&app, &token, &format!("{storage}?{period}"), ok).await;
    assert_eq!(overview["data"]["bucket_count"], 2);
    assert_eq!(overview["data"]["period_cost"], 47.0);
    let detail = get(
        &app,
        &token,
        &format!("{storage}/buckets/{bucket}?{period}"),
        ok,
    )
    .await;
    assert!(detail["data"]["local_org"].is_null());
    let bills = get(
        &app,
        &token,
        &format!("{storage}/bills?{period}&account_id={b}"),
        ok,
    )
    .await;
    assert_eq!(bills["data"].as_array().unwrap().len(), 1);
    assert_eq!(bills["data"][0]["cost"], 35.0);
    get(
        &app,
        &token,
        &format!("{storage}/buckets/{hidden_bucket}"),
        StatusCode::NOT_FOUND,
    )
    .await;
    get(
        &app,
        &token,
        &format!("{expenses}/export?{period}&cloud_account_id={hidden}"),
        forbidden,
    )
    .await;
    get(
        &app,
        &token,
        &format!("/api/v1/orgs/{prod}/expenses"),
        forbidden,
    )
    .await;
    let (code, _) = send(
        &app,
        Method::DELETE,
        &format!("{root}/cloud-accounts/{b}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(code, forbidden);
    // An organization can change its reporting currency while historical bills retain their unit.
    sqlx::query(
        "UPDATE organizations SET settings=jsonb_build_object('currency','USD') WHERE id=$1",
    )
    .bind(prod)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        get(&app, &token, &format!("{expenses}/summary?{period}"), ok).await["data"]["total_cost"],
        12.0
    );
    get(
        &app,
        &token,
        &prod_summary,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(
        send(&app, Method::DELETE, &grant, Some(&admin_token), None)
            .await
            .0,
        ok
    );
    let remaining = get(&app, &token, &accounts, ok).await;
    assert_eq!(remaining["data"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["data"][0]["id"], json!(a));
    let flow = get(&app, &token, &format!("{root}/data-flow"), ok).await;
    let sources = flow["data"]["accounts"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    let prod_status = sources.iter().find(|s| s["id"] == json!(b)).unwrap();
    for field in [
        "total_cost",
        "unmatched_cost",
        "unallocated_cost",
        "unmatched_rows",
    ] {
        assert!(prod_status[field].is_null(), "{field}");
    }
    get(&app, &token, &prod_summary, forbidden).await;
    get(
        &app,
        &token,
        &format!("{storage}/bills?account_id={b}"),
        forbidden,
    )
    .await;
    assert_eq!(
        get(&app, &token, &format!("{root}/cloud-accounts"), ok).await["data"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
