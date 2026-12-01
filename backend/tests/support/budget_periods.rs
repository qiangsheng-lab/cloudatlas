use super::{
    send, setup,
    workspace_environment::{identity, organization},
};
use axum::http::{Method, StatusCode};
use chrono::NaiveDate;
use serde_json::{json, Value};
use uuid::Uuid;

#[tokio::test]
async fn budget_and_alerts_share_calendar_currency_and_breach_episodes() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let (_, outsider) = identity(&app).await;
    sqlx::query(
        "UPDATE organizations SET settings=settings || '{\"currency\":\"CNY\"}' WHERE id=$1",
    )
    .bind(org)
    .execute(&db)
    .await
    .unwrap();
    let account:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'Billing','aws','fixture') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    let pool:Uuid=sqlx::query_scalar("INSERT INTO pools(organization_id,name,monthly_budget) VALUES($1,'Engineering',200) RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    let monthly:Uuid=sqlx::query_scalar("SELECT id FROM budgets WHERE pool_id=$1 AND pool_default AND currency='CNY' AND amount=200")
        .bind(pool).fetch_one(&db).await.unwrap();
    let quarter:Uuid=sqlx::query_scalar("INSERT INTO budgets(organization_id,pool_id,name,amount,currency,period) VALUES($1,$2,'Quarter',2000,'CNY','quarterly') RETURNING id")
        .bind(org).bind(pool).fetch_one(&db).await.unwrap();
    let annual:Uuid=sqlx::query_scalar("INSERT INTO budgets(organization_id,name,amount,currency,period) VALUES($1,'Company',5000,'CNY','annual') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    let uri = format!("/api/v1/orgs/{org}/alerts");
    let draft = json!({"budget_id":monthly,"alert_type":"percentage","threshold":50,"description":"Owner: engineering"});
    assert_eq!(
        send(
            &app,
            Method::POST,
            &uri,
            Some(&outsider),
            Some(draft.clone())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    // Legacy pool IDs cannot silently select one of several active budgets.
    assert_eq!(
        send(
            &app,
            Method::POST,
            &uri,
            Some(&token),
            Some(json!({"pool_id":pool,"alert_type":"absolute","threshold":120}))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, result) = send(&app, Method::POST, &uri, Some(&token), Some(draft)).await;
    assert_eq!(status, StatusCode::CREATED, "{result}");
    let alert: Uuid = result["data"]["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("INSERT INTO expenses(organization_id,cloud_account_id,cloud_resource_id,pool_id,date,currency,cost)
       SELECT $1,$2,resource,$3,d::date,c,n FROM (VALUES
         ('earlier','2025-05-01','CNY',50),('sep','2025-09-30','CNY',900),('oct','2025-10-31','CNY',1000),
         ('nov','2025-11-01','CNY',100),('usd','2025-11-01','USD',500),('future','2025-11-02','CNY',9999)) s(resource,d,c,n)")
        .bind(org).bind(account).bind(pool).execute(&db).await.unwrap();
    let day = NaiveDate::from_ymd_opt(2025, 11, 1).unwrap();
    let actual = |id| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, f64>(
                "SELECT actual::float8 FROM budget_spend_at($1,$2) WHERE budget_id=$3",
            )
            .bind(org)
            .bind(day)
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    assert_eq!(actual(monthly).await, 100.0);
    assert_eq!(actual(quarter).await, 1100.0);
    assert_eq!(actual(annual).await, 2050.0);
    sqlx::query("INSERT INTO webhooks(organization_id,name,url,events) VALUES($1,'Fixture','https://example.invalid','[\"budget.exceeded\"]')")
        .bind(org).execute(&db).await.unwrap();
    let evaluate = || {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, Value>("SELECT evaluate_budget_episodes($1,$2)")
                .bind(org)
                .bind(day)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    let (a, b) = tokio::join!(evaluate(), evaluate());
    assert_eq!(
        a["triggered"].as_i64().unwrap() + b["triggered"].as_i64().unwrap(),
        1
    );
    let event = &(if a["triggered"] == 1 { a } else { b })["events"][0];
    assert_eq!(event["actual"], 100.0);
    assert_eq!(event["threshold"], 100.0);
    assert_eq!(event["configured_threshold"], 50.0);
    assert_eq!(event["currency"], "CNY");
    assert_eq!(event["period_start"], "2025-11-01");
    assert_eq!(event["period_end"], "2025-11-30");
    sqlx::query(
        "UPDATE expenses SET cost=90 WHERE cloud_account_id=$1 AND cloud_resource_id='nov'",
    )
    .bind(account)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(evaluate().await["recovered"], 1);
    sqlx::query(
        "UPDATE expenses SET cost=101 WHERE cloud_account_id=$1 AND cloud_resource_id='nov'",
    )
    .bind(account)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(evaluate().await["triggered"], 1);
    assert_eq!(evaluate().await["triggered"], 0);
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT
        (SELECT count(*) FROM alert_events WHERE budget_alert_id=$1),
        (SELECT count(*) FROM webhook_events e JOIN webhooks w ON w.id=e.webhook_id WHERE w.organization_id=$2),
        (SELECT count(*) FROM notifications WHERE organization_id=$2 AND kind='budget_alert')")
        .bind(alert).bind(org).fetch_one(&db).await.unwrap();
    assert_eq!(counts, (2, 2, 2));
    // The normal dashboard and the manual check both see this month's ledger.
    sqlx::query("INSERT INTO expenses(organization_id,cloud_account_id,pool_id,cloud_resource_id,date,currency,cost)
      VALUES($1,$2,$3,'current',(current_timestamp AT TIME ZONE 'UTC')::date,'CNY',150)")
      .bind(org).bind(account).bind(pool).execute(&db).await.unwrap();
    let (status, matrix) = send(
        &app,
        Method::GET,
        &format!("/api/v1/orgs/{org}/pools/budget-matrix"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let row = matrix["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["budget_id"] == monthly.to_string())
        .unwrap();
    let (status, manual) = send(
        &app,
        Method::POST,
        &format!("{uri}/evaluate"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{manual}");
    let event = &manual["data"]["events"][0];
    assert_eq!(row["thresholds"][0]["alert_id"], alert.to_string());
    assert_eq!(row["thresholds"][0]["threshold_amount"], event["threshold"]);
    assert_eq!(row["thresholds"][0]["breached"], true);
    assert_eq!(row["status"], "warning");
    assert_eq!(row["actual"], event["actual"]);
    assert_eq!(row["period_start"], event["period_start"]);
    assert_eq!(row["currency"], event["currency"]);
    // Editing the pool limit changes the original rule's budget, keeping its ID.
    sqlx::query("UPDATE pools SET monthly_budget=400 WHERE id=$1")
        .bind(pool)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, f64>("SELECT amount::float8 FROM budgets WHERE id=$1")
            .bind(monthly)
            .fetch_one(&db)
            .await
            .unwrap(),
        400.0
    );
    let path = format!("/api/v1/orgs/{org}/pools/{pool}");
    let (status, body) = send(
        &app,
        Method::PUT,
        &path,
        Some(&token),
        Some(json!({"name":"Renamed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["monthly_budget"], 400.0);
    let (status, body) = send(
        &app,
        Method::PUT,
        &path,
        Some(&token),
        Some(json!({"monthly_budget":null})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["data"]["monthly_budget"].is_null());
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT is_active FROM budgets WHERE id=$1")
            .bind(monthly)
            .fetch_one(&db)
            .await
            .unwrap()
    );
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT is_active FROM budgets WHERE id=$1")
            .bind(quarter)
            .fetch_one(&db)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn invalid_legacy_currency_preserves_pool_access_but_blocks_new_budget_amounts() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    sqlx::query(
        "UPDATE organizations SET settings=settings || '{\"currency\":\"Renminbi\"}' WHERE id=$1",
    )
    .bind(org)
    .execute(&db)
    .await
    .unwrap();
    let account_uri = format!("/api/v1/organizations/{org}");
    let pool_list_uri = format!("/api/v1/orgs/{org}/pools");
    let matrix_uri = format!("{pool_list_uri}/budget-matrix");
    let (status, body) = send(
        &app,
        Method::POST,
        &pool_list_uri,
        Some(&token),
        Some(json!({"name":"Unpriced pool","pool_type":"team"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let pool = body["data"]["id"].as_str().unwrap();
    let pool_uri = format!("{pool_list_uri}/{pool}");

    for (method, path, payload) in [
        (Method::PUT, &account_uri, json!({"currency":"Renminbi"})),
        (
            Method::POST,
            &pool_list_uri,
            json!({"name":"New pool","pool_type":"team","monthly_budget":100}),
        ),
        (Method::PUT, &pool_uri, json!({"monthly_budget":100})),
    ] {
        let (status, body) = send(&app, method, path, Some(&token), Some(payload)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, body) = send(
        &app,
        Method::PUT,
        &pool_uri,
        Some(&token),
        Some(json!({"name":"Renamed pool"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(&app, Method::GET, &matrix_uri, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["status"], "no_budget");
    assert!(body["data"][0]["actual"].is_null());
    assert!(body["data"][0]["currency"].is_null());

    let (status, body) = send(
        &app,
        Method::PUT,
        &account_uri,
        Some(&token),
        Some(json!({"currency":"cny"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["settings"]["currency"], "CNY");
    let (status, body) = send(
        &app,
        Method::PUT,
        &pool_uri,
        Some(&token),
        Some(json!({"monthly_budget":100})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(&app, Method::GET, &matrix_uri, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["currency"], "CNY");
    assert_eq!(body["data"][0]["budget"], 100.0);
}
