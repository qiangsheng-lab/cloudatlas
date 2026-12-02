use super::{
    send, setup,
    workspace_environment::{identity, organization},
};
use axum::http::{Method, StatusCode};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

async fn account(db: &PgPool, org: Uuid, name: &str, provider: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc)
        VALUES ($1,$2,$3::text::cloud_provider,'') RETURNING id",
    )
    .bind(org)
    .bind(name)
    .bind(provider)
    .fetch_one(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn maps_provider_regions_and_preserves_spend_without_coordinates() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, user) = identity(&app).await;
    let (_, other) = identity(&app).await;
    let org = organization(&app, &user).await;
    let ali = account(&db, org, "Alibaba A", "alibaba").await;
    let ali2 = account(&db, org, "Alibaba B", "alibaba").await;
    let aws = account(&db, org, "AWS", "aws").await;
    for (source, resource, product, region, cost, currency) in [
        (ali, "shared", "ecs", Some("cn-hongkong"), 11, "USD"),
        (ali2, "shared", "ecs", Some("cn-hongkong"), 2, "USD"),
        (ali, "london", "ecs", Some("eu-west-1"), 3, "USD"),
        (aws, "ireland", "EC2", Some("eu-west-1"), 4, "USD"),
        (ali, "area", "dcdn", Some("NA"), 5, "USD"),
        (ali, "opaque", "ecs", Some("NA"), 6, "USD"),
        (ali, "missing", "ecs", None, 7, "USD"),
        (ali, "global", "cbs", Some("global"), 8, "USD"),
        (ali, "transfer", "oss", Some("acc_m2o_o2m"), 9, "USD"),
        (ali, "other-currency", "ecs", Some("cn-beijing"), 99, "CNY"),
    ] {
        sqlx::query("INSERT INTO expenses(organization_id,cloud_account_id,cloud_resource_id,service_name,cloud_region,date,cost,currency)
            VALUES($1,$2,$3,$4,$5,'2026-10-10',$6,$7)")
            .bind(org).bind(source).bind(resource).bind(product).bind(region).bind(cost).bind(currency)
            .execute(&db).await.unwrap();
    }
    let url = format!(
        "/api/v1/orgs/{org}/expenses/region-expenses?start_date=2026-10-10&end_date=2026-10-10"
    );
    let (status, body) = send(&app, Method::GET, &url, Some(&user), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = body["expenses"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    assert_eq!(body["total_cost"], 55.0);
    assert_eq!(
        rows.iter()
            .map(|r| r["total_cost"].as_f64().unwrap())
            .sum::<f64>(),
        55.0
    );
    let find = |code: &str, provider: &str, kind: &str| -> &Value {
        rows.iter()
            .find(|r| {
                r["region"] == code && r["cloud_type"] == provider && r["location_kind"] == kind
            })
            .unwrap()
    };
    let hk = find("cn-hongkong", "alibaba", "region");
    assert_eq!(hk["resource_count"], 2);
    assert_eq!(hk["total_cost"], 13.0);
    assert_eq!(hk["label_zh"], "中国香港");
    assert_eq!(hk["coordinates"]["lon"], 114.17);
    assert_eq!(find("eu-west-1", "alibaba", "region")["label"], "London");
    assert_eq!(find("eu-west-1", "aws", "region")["label"], "Ireland");
    for (code, kind) in [
        ("NA", "billing_area"),
        ("NA", "unrecognized"),
        ("", "unspecified"),
        ("global", "global"),
        ("acc_m2o_o2m", "cross_region"),
    ] {
        assert!(find(code, "alibaba", kind)["coordinates"].is_null());
    }
    assert_eq!(
        send(&app, Method::GET, &url, Some(&other), None).await.0,
        StatusCode::FORBIDDEN
    );
}
