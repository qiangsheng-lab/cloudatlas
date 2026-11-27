use super::{
    send, setup,
    workspace_environment::{identity, organization},
};
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn deployment(db: &PgPool, org: Uuid, name: &str, display: &str) -> (Uuid, Uuid) {
    sqlx::query_as("WITH svc AS (INSERT INTO services(organization_id,name,display_name) VALUES ($1,$2,$3) RETURNING id),
        ci AS (INSERT INTO cis(organization_id,ci_type_id,name) SELECT $1,id,$2 FROM ci_types WHERE organization_id IS NULL AND name='cloud_instance' RETURNING id)
        INSERT INTO service_cis(service_id,ci_id) SELECT svc.id,ci.id FROM svc,ci RETURNING service_id,ci_id")
        .bind(org).bind(name).bind(display).fetch_one(db).await.unwrap()
}

async fn get(app: &Router, token: &str, path: &str) -> Value {
    let (status, value) = send(app, Method::GET, path, Some(token), None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    value
}

#[tokio::test]
async fn manual_local_services_remain_searchable_exportable_and_traversable() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let (svc, ci) = deployment(&db, org, "local-runner", "Invoice Engine").await;
    deployment(&db, org, "mailer", "Mail").await;
    let base = format!("/api/v1/orgs/{org}/cmdb");
    let (status, set) = send(
        &app,
        Method::POST,
        &format!("{base}/business-sets"),
        Some(&owner),
        Some(json!({"name":"Business applications","members":[{"by":"service","id":svc}]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let id = set["data"]["id"].as_str().unwrap();
    let members = format!("{base}/business-sets/{id}/members");
    for filter in ["", "?search=INVOICE", "?search=RUNNER"] {
        let rows = get(&app, &owner, &format!("{members}{filter}")).await;
        assert_eq!(rows["meta"]["total"], 1);
        assert_eq!(
            rows["data"],
            json!([{"id":svc,"name":"Invoice Engine","service_class":null}])
        );
    }
    assert_eq!(
        get(&app, &owner, &format!("{members}?search=mail")).await["meta"]["total"],
        0
    );
    let csv = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("{members}?format=csv&search=runner"))
                .header("authorization", format!("Bearer {owner}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(csv.status(), StatusCode::OK);
    let bytes = to_bytes(csv.into_body(), 10_000).await.unwrap();
    let records = csv::Reader::from_reader(&bytes[..])
        .records()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].iter().collect::<Vec<_>>(),
        [svc.to_string().as_str(), "Invoice Engine", ""]
    );
    let perspective = format!("{base}/relationship-overview/dependencies?by=set&subject={id}");
    let paths = get(&app, &owner, &perspective).await;
    assert_eq!(paths["data"]["services"], 1);
    assert_eq!(paths["data"]["total_cis"], 1);
    assert_eq!(paths["data"]["direct"], 1);
    assert_eq!(paths["data"]["items"][0]["id"], json!(ci));
    sqlx::query("UPDATE services SET deleted_at=NOW() WHERE id=$1")
        .bind(svc)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(get(&app, &owner, &members).await["meta"]["total"], 0);
    assert_eq!(get(&app, &owner, &perspective).await["data"]["direct"], 0);
}
