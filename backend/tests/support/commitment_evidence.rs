use super::*;

async fn line(
    state: &AppState,
    org: Uuid,
    account: Uuid,
    number: i32,
    kind: &str,
    currency: &str,
    fields: Value,
) {
    sqlx::query("INSERT INTO aws_cur_line_items
        (organization_id,cloud_account_id,period_start,shard_key,row_number,usage_start,usage_end,
         usage_date,posting_date,line_type,currency,billed_cost,resource_id,resource_type,service,region,tags,columns)
        VALUES($1,$2,'2026-01-01','fixture',$3,'2026-01-01T00:00:00Z','2026-01-02T00:00:00Z',
         '2026-01-01','2026-01-01',$4,$5,0,'res','instance','EC2','us-east-1','{}',$6)")
        .bind(org).bind(account).bind(number).bind(kind).bind(currency).bind(fields)
        .execute(&state.db).await.unwrap();
}

#[tokio::test]
async fn commitment_percentages_follow_eligible_spend_and_entitlements_and_require_complete_evidence(
) {
    let Some((state, org, account, actor)) = fixture().await else {
        return;
    };
    let period = "start_date=2026-01-01&end_date=2026-01-31";
    let legacy = format!("/api/v1/orgs/{org}/ri-coverage?{period}");
    let route = format!("{legacy}&basis=cur");
    for path in [&route, &legacy] {
        assert_eq!(
            get(&state, path, Some(actor)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    sqlx::query("WITH r AS (INSERT INTO roles(organization_id,name) VALUES($1,'Financial Reader') RETURNING id)
        INSERT INTO user_roles(user_id,organization_id,role_id) SELECT $2,$1,id FROM r")
        .bind(org).bind(actor).execute(&state.db).await.unwrap();
    let read = |route: String| {
        let state = &state;
        async move {
            let (status, response) = get(state, &route, Some(actor)).await;
            assert_eq!(status, StatusCode::OK, "{response}");
            response["data"]["sources"].as_array().unwrap().clone()
        }
    };
    let unavailable = format!("{route}&cloud_account_id={}", Uuid::new_v4());
    assert_eq!(
        get(&state, &unavailable, Some(actor)).await.0,
        StatusCode::FORBIDDEN
    );
    let before = read(route.clone()).await;
    assert_eq!(before[0]["scope_status"], "no_report");
    assert!(before[0]["coverage"]["percent"].is_null());

    sqlx::query(
        "INSERT INTO aws_cur_reports
        (organization_id,cloud_account_id,period_start,period_end,assembly_id,manifest_key,
         manifest_etag,manifest_modified_at,shard_count,covered_through,manifest)
        VALUES ($1,$2,'2026-01-01','2026-02-01','assembly-1','fixture/manifest.json','v1',
         '2026-02-02',1,'2026-01-31','{}')",
    )
    .bind(org)
    .bind(account)
    .execute(&state.db)
    .await
    .unwrap();
    let runtime = |cost: &str| {
        json!({
            "lineItem/ProductCode":"AmazonEC2","lineItem/UsageType":"USE1-BoxUsage:m5.large",
            "lineItem/Operation":"RunInstances","pricing/publicOnDemandCost":cost
        })
    };
    for (n, kind, cost) in [
        (1, "Usage", "50"),
        (2, "DiscountedUsage", "40"),
        (3, "SavingsPlanCoveredUsage", "10"),
    ] {
        line(&state, org, account, n, kind, "USD", runtime(cost)).await;
    }
    // Other meters, negations and refunds do not buy extra hours or change the coverage denominator.
    line(
        &state,
        org,
        account,
        4,
        "Usage",
        "USD",
        json!({"lineItem/ProductCode":"AmazonS3","pricing/publicOnDemandCost":"5000"}),
    )
    .await;
    line(
        &state,
        org,
        account,
        5,
        "SavingsPlanNegation",
        "USD",
        runtime("10"),
    )
    .await;
    line(&state, org, account, 6, "Refund", "USD", runtime("900")).await;
    line(
        &state,
        org,
        account,
        7,
        "SavingsPlanRecurringFee",
        "USD",
        json!({
            "savingsPlan/TotalCommitmentToDate":"10","savingsPlan/UsedCommitment":"6",
        }),
    )
    .await;
    line(&state,org,account,8,"RIFee","USD",json!({
        "lineItem/ProductCode":"AmazonEC2","reservation/TotalReservedUnits":"100","reservation/UnusedQuantity":"15",
        "reservation/UnusedAmortizedUpfrontFeeForBillingPeriod":"1.5","reservation/UnusedRecurringFee":"2.5"
    })).await;

    let baseline = read(route.clone()).await;
    {
        let (status, body) = get(&state, &legacy, Some(actor)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.get("data"), Some(&Value::Null));
        assert_eq!(body["commitment_evidence"]["sources"], json!(baseline));
    }
    let usd = &baseline[0];
    assert_eq!(usd["currency"], "USD");
    assert_eq!(usd["coverage"]["eligible"].as_f64(), Some(100.0));
    assert_eq!(usd["coverage"]["percent"].as_f64(), Some(50.0));
    assert_eq!(usd["savings_plans"]["percent"].as_f64(), Some(60.0));
    assert_eq!(usd["savings_plans"]["unused_cost"].as_f64(), Some(4.0));
    assert_eq!(usd["reservations"]["percent"].as_f64(), Some(85.0));
    assert_eq!(usd["reservations"]["unused_cost"].as_f64(), Some(4.0));
    sqlx::query("DELETE FROM aws_cur_line_items WHERE cloud_account_id=$1 AND row_number=1")
        .bind(account)
        .execute(&state.db)
        .await
        .unwrap();
    for n in 10..20 {
        line(&state, org, account, n, "Usage", "USD", runtime("5")).await;
    }
    // Split both entitlements proportionally as well as the on-demand usage.
    sqlx::query("DELETE FROM aws_cur_line_items WHERE cloud_account_id=$1 AND row_number IN (7,8)")
        .bind(account)
        .execute(&state.db)
        .await
        .unwrap();
    for n in 22..24 {
        line(
            &state,
            org,
            account,
            n,
            "SavingsPlanRecurringFee",
            "USD",
            json!({
                "savingsPlan/TotalCommitmentToDate":"5","savingsPlan/UsedCommitment":"3"
            }),
        )
        .await;
        line(&state,org,account,n+2,"RIFee","USD",json!({
            "lineItem/ProductCode":"AmazonEC2","reservation/TotalReservedUnits":"50",
            "reservation/UnusedQuantity":"7.5","reservation/UnusedAmortizedUpfrontFeeForBillingPeriod":"0.75",
            "reservation/UnusedRecurringFee":"1.25"
        })).await;
    }
    assert_eq!(baseline, read(route.clone()).await);
    line(&state, org, account, 20, "Usage", "CNY", runtime("80")).await;
    let mixed = read(route.clone()).await;
    assert_eq!(mixed.len(), 2);
    assert_eq!(mixed[0]["coverage"]["percent"].as_f64(), Some(0.0));
    assert_eq!(mixed[1], *usd);
    let attempt = Uuid::new_v4();
    sqlx::query("INSERT INTO aws_cur_import_attempts(organization_id,cloud_account_id,period_start,job_id,status,started_at)
        VALUES($1,$2,'2026-01-01',$3,'running',now())")
        .bind(org).bind(account).bind(attempt).execute(&state.db).await.unwrap();
    let running = read(route.clone()).await;
    assert_eq!(running[1]["scope_status"], "refresh_running");
    assert!(running[1]["coverage"]["percent"].is_null());
    sqlx::query("UPDATE aws_cur_import_attempts SET status='incomplete' WHERE job_id=$1")
        .bind(attempt)
        .execute(&state.db)
        .await
        .unwrap();
    let incomplete = read(route.clone()).await;
    assert_eq!(incomplete[1]["scope_status"], "refresh_incomplete");
    assert!(incomplete[1]["reservations"]["unused_cost"].is_null());
    sqlx::query("UPDATE aws_cur_import_attempts SET status='published' WHERE job_id=$1")
        .bind(attempt)
        .execute(&state.db)
        .await
        .unwrap();
    assert_eq!(read(route.clone()).await, mixed);
    let limited = read(format!("{route}&cloud_region=us-east-1")).await;
    assert_eq!(limited[0]["scope_status"], "unsupported_filters");
    assert!(limited[0]["coverage"]["percent"].is_null());

    line(
        &state,
        org,
        account,
        21,
        "DiscountedUsage",
        "USD",
        runtime("missing"),
    )
    .await;
    let missing = read(route.clone()).await;
    assert_eq!(missing[1]["coverage"]["status"], "missing_fields");
    assert!(missing[1]["coverage"]["eligible"].is_null());
    assert_eq!(missing[1]["savings_plans"]["percent"].as_f64(), Some(60.0));
    sqlx::query(
        "UPDATE aws_cur_reports SET covered_through='2026-01-28' WHERE cloud_account_id=$1",
    )
    .bind(account)
    .execute(&state.db)
    .await
    .unwrap();
    let stale = read(route).await;
    assert_eq!(stale[1]["scope_status"], "incomplete_period");
    assert!(stale[1]["savings_plans"]["unused_cost"].is_null());
    let partial = read(format!(
        "/api/v1/orgs/{org}/ri-coverage?start_date=2026-01-01&end_date=2026-01-15&basis=cur"
    ))
    .await;
    assert_eq!(
        partial[1]["reservations"]["status"],
        "whole_months_required"
    );
    cleanup(&state, org, actor).await;
}
