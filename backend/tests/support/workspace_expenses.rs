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
async fn expense_facets_and_literal_search_share_the_authorized_ledger() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let (_, other) = identity(&app).await;
    let standalone = organization(&app, &token).await;
    let linked = organization(&app, &token).await;
    let private = organization(&app, &other).await;
    sqlx::query("UPDATE organizations SET settings=jsonb_build_object('currency','CNY') WHERE id IN ($1,$2,$3)")
        .bind(standalone).bind(linked).bind(private).execute(&db).await.unwrap();
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(linked.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments VALUES($1,$3,'pre'),($2,$3,'prod')")
        .bind(linked)
        .bind(private)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();

    let (own, _) = source(&db, standalone, "Standalone", 12).await;
    let (visible, _) = source(&db, linked, "Visible", 12).await;
    let (hidden, _) = source(&db, private, "Hidden", 900).await;
    sqlx::query("UPDATE expenses SET service_name='private-service' WHERE cloud_account_id=$1")
        .bind(hidden)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO expenses(organization_id,cloud_account_id,cloud_resource_id,resource_name,resource_type,service_name,cloud_region,date,cost,currency)
         VALUES ($1,$2,'vm-7','Sample 7% host','instance','ECS','test','2026-10-15',42,'CNY'),
                ($1,$2,'vm-8','Sample 8 host','instance','ECS','test','2026-10-15',80,'CNY')",
    )
    .bind(linked).bind(visible).execute(&db).await.unwrap();
    let period = "start_date=2026-10-01&end_date=2026-10-31&currency=CNY";
    let ok = StatusCode::OK;
    let forbidden = StatusCode::FORBIDDEN;
    let root = format!("/api/v1/workspaces/{ws}/expenses");
    let org_root = format!("/api/v1/orgs/{standalone}/expenses/explorer");

    let facets = get(&app, &token, &format!("{root}/facets?{period}"), ok).await;
    assert_eq!(facets["data"]["services"], json!(["ECS", "OSS"]));
    assert_eq!(facets["data"]["regions"], json!(["Visible", "test"]));
    get(
        &app,
        &token,
        &format!("{root}/facets?{period}&cloud_account_id={hidden}"),
        forbidden,
    )
    .await;
    get(
        &app,
        &token,
        &format!("/api/v1/orgs/{linked}/expenses/explorer/facets?{period}"),
        forbidden,
    )
    .await;
    get(
        &app,
        &token,
        &format!("{org_root}/facets?{period}&cloud_account_id={hidden}"),
        forbidden,
    )
    .await;

    let filter = format!("{period}&service_name=ECS&q=SaMpLe%207%25");
    let summary = get(&app, &token, &format!("{root}/summary?{filter}"), ok).await;
    assert_eq!(summary["data"]["total_cost"], 42.0);
    let lines = get(&app, &token, &format!("{root}?{filter}"), ok).await;
    assert_eq!(lines["meta"]["total"], 1);
    assert_eq!(lines["data"][0]["cloud_resource_id"], "vm-7");
    let history = get(
        &app,
        &token,
        &format!("{root}/resources/vm-7/history?{filter}&cloud_account_id={visible}"),
        ok,
    )
    .await;
    assert_eq!(history["summary"]["current_cost"], 42.0);
    let csv = get(&app, &token, &format!("{root}/export?{filter}"), ok).await;
    assert_eq!(
        csv::Reader::from_reader(csv.as_str().unwrap().as_bytes())
            .records()
            .count(),
        1
    );

    let org = get(
        &app,
        &token,
        &format!("{org_root}?{period}&service_name=OSS&q=SHARED"),
        ok,
    )
    .await;
    assert_eq!(org["meta"]["total"], 1);
    assert_eq!(org["data"][0]["cloud_account_id"], json!(own));
    let org_facets = get(&app, &token, &format!("{org_root}/facets?{period}"), ok).await;
    assert_eq!(org_facets["data"]["services"], json!(["OSS"]));
}

#[tokio::test]
async fn recommendation_categories_count_the_authorized_matches_before_pagination() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let (reader, token) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_organizations(organization_id,workspace_id) VALUES ($1,$2)")
        .bind(org)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO workspace_directory_members VALUES($1,$2,false)")
        .bind(ws)
        .bind(reader)
        .execute(&db)
        .await
        .unwrap();
    let (account, visible_asset) = source(&db, org, "Visible", 7).await;
    let (hidden, hidden_asset) = source(&db, org, "Hidden", 8).await;
    sqlx::query(
        "INSERT INTO workspace_expense_readers(workspace_id,user_id,account_id) VALUES($1,$2,$3)",
    )
    .bind(ws)
    .bind(reader)
    .bind(account)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO recommendations(organization_id,cloud_account_id,cloud_resource_id,rec_type,status,title,potential_savings,current_monthly_cost)
         SELECT $1,$2,'snap-'||n,'abandoned_snapshot','active','Storage audit',n,n*10 FROM generate_series(1,5) n",
    ).bind(org).bind(account).execute(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO recommendations(organization_id,cloud_account_id,cloud_resource_id,rec_type,status,title,potential_savings,current_monthly_cost,dismissed_at)
         VALUES ($1,$2,'shared-resource','s3_intelligent_tiering','active','Storage audit',20,50,NULL),
                ($1,$2,'vm','rightsizing_instance','active','Resize',30,60,NULL),
                ($1,$3,'private','abandoned_volume','active','Storage audit',500,900,NULL),
                ($1,$2,'a','abandoned_ip','dismissed','Archived',3,8,'2026-09-01T00:00:00Z'),
                ($1,$2,'b','abandoned_ip','dismissed','Archived',4,9,'2026-10-01T00:00:00Z')",
    ).bind(org).bind(account).bind(hidden).execute(&db).await.unwrap();

    let resource_root = format!("/api/v1/workspaces/{ws}/resources");
    let inventory = get(&app, &token, &resource_root, StatusCode::OK).await;
    assert_eq!(inventory["meta"]["total"], 1);
    assert_eq!(inventory["data"][0]["id"], visible_asset.to_string());
    assert_eq!(inventory["data"][0]["local_access"], false);
    assert!(inventory["data"][0].get("meta").is_none());
    assert!(inventory["data"][0].get("tags").is_none());
    let detail = get(
        &app,
        &token,
        &format!("{resource_root}/{visible_asset}"),
        StatusCode::OK,
    )
    .await;
    assert_eq!(detail["data"]["id"], visible_asset.to_string());
    assert_eq!(detail["data"]["local_access"], false);
    get(
        &app,
        &token,
        &format!("{resource_root}/{hidden_asset}"),
        StatusCode::NOT_FOUND,
    )
    .await;
    get(
        &app,
        &token,
        &format!("{resource_root}?cloud_account_id={hidden}"),
        StatusCode::FORBIDDEN,
    )
    .await;

    let root = format!("/api/v1/workspaces/{ws}/recommendations");
    let ok = StatusCode::OK;
    let all = get(
        &app,
        &token,
        &format!("{root}?status=active&per_page=2"),
        ok,
    )
    .await;
    assert_eq!(all["data"].as_array().unwrap().len(), 2);
    assert_eq!(all["meta"]["total"], 7);
    let groups = &all["meta"]["categories"];
    assert_eq!(groups["all"]["count"], 7);
    assert_eq!(groups["all"]["potential_savings"], 65.);
    assert_eq!(groups["idle"]["count"], 5);
    assert_eq!(groups["storage"]["count"], 1);
    assert_eq!(groups["rightsizing"]["count"], 1);

    let idle = get(
        &app,
        &token,
        &format!("{root}?status=active&category=idle&per_page=2&page=3"),
        ok,
    )
    .await;
    assert_eq!(idle["meta"]["total"], 5);
    assert_eq!(idle["meta"]["total_pages"], 3);
    assert_eq!(idle["meta"]["categories"], *groups);
    let last = idle["data"].as_array().unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0]["cloud_resource_id"], "snap-1");
    assert_eq!(groups["idle"]["potential_savings"], 15.);
    assert_eq!(groups["idle"]["current_monthly_cost"], 150.);

    let filtered = get(
        &app,
        &token,
        &format!("{root}?status=active&search=audit&resource_type=bucket&category=storage"),
        ok,
    )
    .await;
    assert_eq!(filtered["meta"]["total"], 1);
    assert_eq!(filtered["meta"]["categories"]["all"]["count"], 1);
    assert_eq!(filtered["data"][0]["rec_type"], "s3_intelligent_tiering");
    let empty = get(
        &app,
        &token,
        &format!("{root}?status=active&category=security"),
        ok,
    )
    .await;
    assert_eq!(empty["meta"]["total"], 0);
    assert_eq!(empty["meta"]["categories"], *groups);
    assert_eq!(empty["data"], json!([]));
    let archive = get(
        &app,
        &token,
        &format!("{root}?status=dismissed&page=2&per_page=1"),
        ok,
    )
    .await;
    assert_eq!(archive["meta"]["total"], 2);
    assert_eq!(
        archive["meta"]["categories"]["all"]["potential_savings"],
        7.
    );
    assert!(archive["meta"]["categories"]["all"]["latest_dismissed_at"]
        .as_str()
        .unwrap()
        .starts_with("2026-10-01"));
    assert_eq!(archive["data"][0]["cloud_resource_id"], "a");
    get(
        &app,
        &token,
        &format!("{root}?category=idle&cloud_account_id={hidden}"),
        StatusCode::FORBIDDEN,
    )
    .await;
    let local = get(
        &app,
        &owner,
        &format!("/api/v1/orgs/{org}/recommendations?status=active&category=idle&per_page=1"),
        ok,
    )
    .await;
    assert_eq!(local["meta"]["total"], 6);
    assert_eq!(local["meta"]["categories"]["all"]["count"], 8);
}

#[tokio::test]
async fn rightsizing_uses_the_same_granted_clusters_for_lists_totals_and_workloads() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (user, token) = identity(&app).await;
    let (_, other) = identity(&app).await;
    let pre = organization(&app, &token).await;
    let prod = organization(&app, &other).await;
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
    let (a, _) = source(&db, pre, "Pre", 1).await;
    let (b, _) = source(&db, prod, "Prod", 1).await;
    let (hidden, _) = source(&db, prod, "Summary only", 1).await;
    sqlx::query(
        "INSERT INTO workspace_account_readers(workspace_id,user_id,account_id) VALUES($1,$2,$3)",
    )
    .bind(ws)
    .bind(user)
    .bind(hidden)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workspace_expense_readers(workspace_id,user_id,account_id) VALUES($1,$2,$3)",
    )
    .bind(ws)
    .bind(user)
    .bind(b)
    .execute(&db)
    .await
    .unwrap();
    let east = Uuid::new_v4();
    let west = Uuid::new_v4();
    let private = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO k8s_clusters(id,organization_id,cloud_account_id,name) VALUES
        ($1,$4,$6,'shared'),($2,$5,$7,'shared'),($3,$5,$8,'private'),
        (gen_random_uuid(),$4,NULL,'unmeasured'),(gen_random_uuid(),$5,NULL,'other-local'),
        (gen_random_uuid(),$4,$7,'mismatched-source')",
    )
    .bind(east)
    .bind(west)
    .bind(private)
    .bind(pre)
    .bind(prod)
    .bind(a)
    .bind(b)
    .bind(hidden)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO k8s_workload_metrics(organization_id,cluster_id,namespace,workload_name,potential_savings) VALUES
        ($1,$3,'common','pre-api',2),($2,$4,'common','prod-api',3),($2,$5,'private','private-api',90),
        ($1,$4,'private','mismatched-metric',100)")
        .bind(pre).bind(prod).bind(east).bind(west).bind(private).execute(&db).await.unwrap();
    let root = format!("/api/v1/workspaces/{ws}/k8s");
    let ok = StatusCode::OK;
    let clusters = get(&app, &token, &format!("{root}/clusters?per_page=1"), ok).await;
    assert_eq!(clusters["meta"]["total"], 3);
    assert_eq!(clusters["data"][0]["account_name"], "Prod");
    assert_eq!(clusters["data"][0]["namespaces"], json!(["common"]));
    let all = get(&app, &token, &format!("{root}/summary"), ok).await;
    assert_eq!(all["cluster_count"], 3);
    assert_eq!(all["workload_count"], 2);
    assert_eq!(all["total_savings"], 5.0);
    let filter = format!("?cluster_id={west}&namespace=common");
    let summary = get(&app, &token, &format!("{root}/summary{filter}"), ok).await;
    let workloads = get(&app, &token, &format!("{root}/workloads{filter}"), ok).await;
    assert_eq!(summary["workload_count"], workloads["meta"]["total"]);
    assert_eq!(summary["total_savings"], 3.0);
    assert_eq!(workloads["data"][0]["workload_name"], "prod-api");

    sqlx::query("UPDATE organizations SET settings=jsonb_build_object('currency','CNY') WHERE id IN ($1,$2)")
        .bind(pre).bind(prod).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO exchange_rates(organization_id,from_currency,to_currency,rate) VALUES($1,'USD','CNY',7.25)")
        .bind(pre).execute(&db).await.unwrap();
    let report = format!("{root}/summary?reporting_currency=true");
    let rows = format!("{root}/workloads?reporting_currency=true");
    let missing = get(&app, &token, &report, ok).await;
    assert_eq!(missing["currency"], "USD");
    assert_eq!(missing["currency_fallback"], "missing_exchange_rate");
    assert_eq!(missing["total_savings"], 5.0);
    let missing = get(&app, &token, &rows, ok).await;
    assert_eq!(missing["meta"]["currency"], "USD");
    assert_eq!(
        missing["meta"]["currency_fallback"],
        "missing_exchange_rate"
    );

    let organization_report = format!("{root}/summary?currency_mode=organization");
    let organization_rows = format!("{root}/workloads?currency_mode=organization");
    let partial = get(&app, &token, &organization_report, ok).await;
    assert!(partial.get("currency").is_none());
    assert!(partial.get("total_savings").is_none());
    assert_eq!(partial["evaluated_workload_count"], 2);
    assert_eq!(
        partial["currency_totals"],
        json!([{"currency":"CNY","total_cost":null,"total_savings":14.50,"missing_rate_count":1}])
    );
    assert_eq!(
        partial["cluster_totals"][west.to_string()]["currency"],
        "CNY"
    );
    assert_eq!(
        partial["cluster_totals"][west.to_string()]["missing_rate_count"],
        1
    );
    assert!(partial["cluster_totals"][west.to_string()]["total_savings"].is_null());
    assert_eq!(partial["top_namespaces"].as_array().unwrap().len(), 1);
    assert_eq!(partial["top_namespaces"][0]["currency"], "CNY");
    let west_only = get(
        &app,
        &token,
        &format!("{organization_report}&cluster_id={west}"),
        ok,
    )
    .await;
    assert_eq!(
        west_only["currency_totals"],
        json!([{"currency":"CNY","total_cost":null,"total_savings":null,"missing_rate_count":1}])
    );
    let priced = get(&app, &token, &format!("{organization_rows}&per_page=1"), ok).await;
    assert!(priced["meta"].get("currency").is_none());
    assert_eq!(priced["meta"]["total"], 2);
    assert_eq!(priced["data"][0]["workload_name"], "pre-api");
    assert_eq!(priced["data"][0]["currency"], "CNY");
    assert_eq!(priced["data"][0]["currency_unavailable"], false);
    assert_eq!(priced["data"][0]["potential_savings"], 14.50);
    let unpriced = get(
        &app,
        &token,
        &format!("{organization_rows}&per_page=1&page=2"),
        ok,
    )
    .await;
    assert_eq!(unpriced["data"][0]["workload_name"], "prod-api");
    assert_eq!(unpriced["data"][0]["currency"], "CNY");
    assert_eq!(unpriced["data"][0]["currency_unavailable"], true);
    assert!(unpriced["data"][0]["potential_savings"].is_null());

    sqlx::query("UPDATE k8s_workload_metrics SET potential_savings=NULL WHERE organization_id=$1 AND cluster_id=$2")
        .bind(prod).bind(west).execute(&db).await.unwrap();
    let measured_only = get(&app, &token, &report, ok).await;
    assert_eq!(measured_only["currency"], "CNY");
    assert!(measured_only["currency_fallback"].is_null());
    assert_eq!(measured_only["total_savings"], 14.50);
    assert_eq!(measured_only["top_namespaces"][1]["potential_savings"], 0.0);

    sqlx::query(
        "UPDATE k8s_workload_metrics SET monthly_cost=4 WHERE organization_id=$1 AND cluster_id=$2",
    )
    .bind(prod)
    .bind(west)
    .execute(&db)
    .await
    .unwrap();
    let cost_only = get(&app, &token, &report, ok).await;
    assert_eq!(cost_only["currency"], "USD");
    assert_eq!(cost_only["currency_fallback"], "missing_exchange_rate");

    sqlx::query("INSERT INTO exchange_rates(organization_id,from_currency,to_currency,rate) VALUES($1,'USD','CNY',4)")
        .bind(prod).execute(&db).await.unwrap();
    sqlx::query("UPDATE k8s_workload_metrics SET potential_savings=3 WHERE organization_id=$1 AND cluster_id=$2")
        .bind(prod).bind(west).execute(&db).await.unwrap();
    let converted = get(&app, &token, &format!("{report}&namespace=common"), ok).await;
    assert_eq!(converted["currency"], "CNY");
    assert_eq!(converted["total_savings"], 26.50);
    assert_eq!(converted["total_cost"], 16.0);
    assert_eq!(
        converted["cluster_totals"][west.to_string()]["total_savings"],
        12.0
    );
    assert_eq!(converted["top_namespaces"][0]["potential_savings"], 14.50);
    let ranked = get(
        &app,
        &token,
        &format!("{rows}&namespace=common&per_page=1"),
        ok,
    )
    .await;
    assert_eq!(ranked["meta"]["currency"], "CNY");
    assert_eq!(ranked["data"][0]["workload_name"], "pre-api");
    assert_eq!(ranked["data"][0]["potential_savings"], 14.50);
    let west_only = get(
        &app,
        &token,
        &format!("{rows}&cluster_id={west}&namespace=common"),
        ok,
    )
    .await;
    assert_eq!(west_only["meta"]["currency"], "CNY");
    assert_eq!(west_only["data"][0]["monthly_cost"], 16.0);
    assert_eq!(west_only["data"][0]["potential_savings"], 12.0);
    let legacy = get(&app, &token, &format!("{root}/summary"), ok).await;
    assert_eq!(legacy["currency"], "USD");
    assert_eq!(legacy["total_savings"], 5.0);
    let legacy = get(&app, &token, &format!("{root}/workloads{filter}"), ok).await;
    assert_eq!(legacy["meta"]["currency"], "USD");
    assert_eq!(legacy["data"][0]["potential_savings"], 3.0);

    sqlx::query("UPDATE exchange_rates SET rate=7.25 WHERE organization_id=$1 AND from_currency='USD' AND to_currency='CNY'")
        .bind(prod).execute(&db).await.unwrap();
    let all_cny = get(&app, &token, &organization_report, ok).await;
    assert_eq!(
        all_cny["currency_totals"],
        json!([{"currency":"CNY","total_cost":29,"total_savings":36.25,"missing_rate_count":0}])
    );
    let prod_cny = get(
        &app,
        &token,
        &format!("{organization_report}&cluster_id={west}"),
        ok,
    )
    .await;
    assert_eq!(
        prod_cny["currency_totals"],
        json!([{"currency":"CNY","total_cost":29,"total_savings":21.75,"missing_rate_count":0}])
    );
    let prod_org = get(
        &app,
        &other,
        &format!("/api/v1/orgs/{prod}/k8s/summary?currency_mode=organization&cluster_id={west}"),
        ok,
    )
    .await;
    assert_eq!(prod_org["currency_totals"], prod_cny["currency_totals"]);

    sqlx::query(
        "UPDATE organizations SET settings=jsonb_build_object('currency','EUR') WHERE id=$1",
    )
    .bind(prod)
    .execute(&db)
    .await
    .unwrap();
    let mixed = get(&app, &token, &report, ok).await;
    assert_eq!(mixed["currency"], "USD");
    assert_eq!(mixed["currency_fallback"], "mixed_currencies");
    assert_eq!(mixed["total_savings"], 5.0);

    sqlx::query("INSERT INTO exchange_rates(organization_id,from_currency,to_currency,rate) VALUES($1,'USD','EUR',20)")
        .bind(prod).execute(&db).await.unwrap();
    let mixed = get(&app, &token, &organization_report, ok).await;
    assert_eq!(
        mixed["currency_totals"],
        json!([
            {"currency":"CNY","total_cost":null,"total_savings":14.50,"missing_rate_count":0},
            {"currency":"EUR","total_cost":80,"total_savings":60,"missing_rate_count":0}
        ])
    );
    assert_eq!(mixed["top_namespaces"][0]["currency"], "CNY");
    assert_eq!(mixed["top_namespaces"][1]["currency"], "EUR");
    let ordered = get(&app, &token, &format!("{organization_rows}&per_page=1"), ok).await;
    assert_eq!(ordered["data"][0]["workload_name"], "pre-api");
    let ordered = get(
        &app,
        &token,
        &format!("{organization_rows}&per_page=1&page=2"),
        ok,
    )
    .await;
    assert_eq!(ordered["data"][0]["currency"], "EUR");
    assert_eq!(ordered["data"][0]["monthly_cost"], 80.0);
    assert_eq!(ordered["data"][0]["potential_savings"], 60.0);
    assert_eq!(ordered["data"][0]["currency_unavailable"], false);

    sqlx::query(
        "UPDATE organizations SET settings=jsonb_build_object('currency','USD') WHERE id=$1",
    )
    .bind(prod)
    .execute(&db)
    .await
    .unwrap();
    let identity = get(
        &app,
        &token,
        &format!("{organization_report}&cluster_id={west}"),
        ok,
    )
    .await;
    assert_eq!(
        identity["currency_totals"],
        json!([{"currency":"USD","total_cost":4,"total_savings":3,"missing_rate_count":0}])
    );

    for endpoint in ["summary", "workloads"] {
        get(
            &app,
            &token,
            &format!("{root}/{endpoint}?cluster_id={private}"),
            StatusCode::NOT_FOUND,
        )
        .await;
        get(
            &app,
            &token,
            &format!("{root}/{endpoint}?currency_mode=organization&cluster_id={private}"),
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    sqlx::query("DELETE FROM workspace_expense_readers WHERE workspace_id=$1 AND user_id=$2 AND account_id=$3")
        .bind(ws).bind(user).bind(b).execute(&db).await.unwrap();
    assert_eq!(
        get(&app, &token, &format!("{root}/clusters"), ok).await["meta"]["total"],
        2
    );
    get(
        &app,
        &token,
        &format!("{root}/workloads{filter}"),
        StatusCode::NOT_FOUND,
    )
    .await;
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
    for report in ["region-expenses", "cost-map", "unit-economics"] {
        let url = format!("{expenses}/{report}?{period}");
        let all = get(&app, &token, &url, ok).await;
        assert_eq!(all["total_cost"], 47.0, "{report}");
        assert_eq!(all["currency"], "CNY", "{report}");
        let prod = get(&app, &token, &format!("{url}&cloud_account_id={b}"), ok).await;
        assert_eq!(prod["total_cost"], 35.0, "{report}");
        get(
            &app,
            &token,
            &format!("{url}&cloud_account_id={hidden}"),
            forbidden,
        )
        .await;
        get(&app, &outsider, &url, StatusCode::NOT_FOUND).await;
    }
    let treemap = get(
        &app,
        &token,
        &format!("{expenses}/cost-map?{period}&primary_dim=service&secondary_dim=region"),
        ok,
    )
    .await;
    let service = &treemap["nodes"][0];
    assert_eq!(service["key"], "OSS");
    assert_eq!(service["resource_count"], 2);
    assert_eq!(service["children"][0]["key"], "Prod");
    assert_eq!(service["children"][0]["pct"], 74.5);
    assert_eq!(service["children"][1]["pct"], 25.5);
    let drill = get(
        &app,
        &token,
        &format!(
            "{expenses}/cost-map?{period}&primary_dim=region&filter_dim=region&filter_val=Pre"
        ),
        ok,
    )
    .await;
    assert_eq!(drill["total_cost"], 12.0);
    get(
        &app,
        &token,
        &format!("{expenses}/cost-map?{period}&primary_dim=not_a_dimension"),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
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
    for report in ["region-expenses", "cost-map", "unit-economics"] {
        let url = format!("{expenses}/{report}?{period}");
        let cny = get(&app, &token, &url, ok).await;
        assert_eq!(cny["total_cost"], 12.0, "{report}");
        let usd = get(&app, &token, &url.replace("CNY", "USD"), ok).await;
        assert_eq!(usd["total_cost"], 0.0, "{report}");
        assert_eq!(usd["currency"], "USD", "{report}");
        get(
            &app,
            &token,
            &format!("{url}&cloud_account_id={b}"),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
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
    // AWS billing evidence is available through financial grants for the source account.
    let aws: Uuid = sqlx::query_scalar(
        "INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc)
         VALUES ($1,'AWS CUR source','aws','') RETURNING id",
    )
    .bind(prod)
    .fetch_one(&db)
    .await
    .unwrap();
    let invoices = format!("{expenses}/cur-invoices?cloud_account_id={aws}&month=2026-10");
    let coverage = format!(
        "{expenses}/ri-coverage?start_date=2026-10-01&end_date=2026-10-31&cloud_account_id={aws}&currency=USD&basis=cur"
    );
    get(&app, &token, &invoices, forbidden).await;
    get(&app, &token, &coverage, forbidden).await;
    let aws_grant = format!("{root}/read-grants/expense/{aws}/{viewer}");
    assert_eq!(
        send(&app, Method::PUT, &aws_grant, Some(&admin_token), None)
            .await
            .0,
        ok
    );
    let catalog = get(&app, &token, &accounts, ok).await;
    let listed = catalog["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["id"] == json!(aws))
        .unwrap();
    assert_eq!(listed["provider"], "aws");
    let invoice_evidence = get(&app, &token, &invoices, ok).await;
    assert_eq!(invoice_evidence["data"]["invoices"], json!([]));
    let commitment_evidence = get(&app, &token, &coverage, ok).await;
    assert_eq!(commitment_evidence["data"]["source"], "aws_cur");
    assert_eq!(
        commitment_evidence["data"]["sources"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    get(
        &app,
        &token,
        &format!("/api/v1/orgs/{prod}/expenses"),
        forbidden,
    )
    .await;
}
