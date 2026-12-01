use super::{
    send, setup,
    workspace_environment::{identity, organization},
};
use axum::{
    body::Body,
    extract::Path,
    http::{Method, Request, StatusCode},
    routing::{get, put},
    Json, Router,
};
use cloudatlas_lib::modules::cmdb::external_sync::{pull_once, push_once, SyncConfig};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;
use tower::ServiceExt;
use uuid::Uuid;

async fn config(db: &sqlx::PgPool, org: Uuid, model: Uuid, base: &str) -> SyncConfig {
    let id = Uuid::new_v4();
    let mapping =
        json!({"external_id":"id","name":"name","meta":{"serial":"serial","owner":"owner"}});
    sqlx::query("INSERT INTO external_cmdb_configs(id,organization_id,name,base_url,provider,ci_type_id,field_mapping,sync_direction)
        VALUES($1,$2,$3,$4,'rest',$5,$6,'bidirectional')").bind(id).bind(org).bind(id.to_string()).bind(base).bind(model).bind(&mapping).execute(db).await.unwrap();
    SyncConfig {
        id,
        org_id: org,
        ci_type_id: Some(model),
        name: id.to_string(),
        provider: "rest".into(),
        base_url: base.into(),
        auth_config: json!({}),
        field_mapping: mapping,
        options: json!({}),
        sync_direction: "bidirectional".into(),
        is_active: true,
        last_synced_at: None,
    }
}

async fn model(db: &sqlx::PgPool, org: Uuid) -> Uuid {
    sqlx::query_scalar("INSERT INTO ci_types(organization_id,name,display_name) VALUES($1,'server','Server') RETURNING id")
        .bind(org).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn connector_scoped_ids_model_keys_and_field_provenance_survive_replays() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let ty = model(&db, org).await;
    sqlx::query("INSERT INTO ci_attributes(organization_id,ci_type_id,name,display_name,attribute_type,is_unique) VALUES($1,$2,'serial','Serial','string',true)")
        .bind(org).bind(ty).execute(&db).await.unwrap();
    let data = Arc::new(Mutex::new(
        json!([{"id":42,"name":"cache","serial":"cache-1","owner":"team-A"}]),
    ));
    let pushed = Arc::new(Mutex::new(Vec::<String>::new()));
    let mock = Router::new()
        .route(
            "/",
            get({
                let data = data.clone();
                move || {
                    let data = data.clone();
                    async move { Json(data.lock().await.clone()) }
                }
            }),
        )
        .route(
            "/{id}",
            put({
                let pushed = pushed.clone();
                move |Path(id): Path<String>| {
                    let pushed = pushed.clone();
                    async move {
                        pushed.lock().await.push(id);
                        StatusCode::OK
                    }
                }
            }),
        );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, mock).await.unwrap() });
    let a = config(&db, org, ty, &base).await;
    let b = config(&db, org, ty, &base).await;
    let (first, replay) = tokio::join!(pull_once(&db, &a, false, 1), pull_once(&db, &a, false, 1));
    let (first, replay) = (first.unwrap(), replay.unwrap());
    assert_eq!(
        (
            first.created + replay.created,
            first.unchanged + replay.unchanged
        ),
        (1, 1)
    );
    *data.lock().await = json!([{"id":42,"name":"database","serial":"db-1","owner":"team-B"},
        {"id":87,"name":"cache","serial":"cache-1","owner":"team-B"}]);
    let preview = pull_once(&db, &b, true, 1).await.unwrap();
    assert_eq!(preview.created, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM ci_source_records WHERE organization_id=$1"
        )
        .bind(org)
        .fetch_one(&db)
        .await
        .unwrap(),
        1
    );
    let result = pull_once(&db, &b, false, 1).await.unwrap();
    assert_eq!((result.created, result.unchanged, result.failed), (1, 1, 0));
    let source_a = format!("external:{}", a.id);
    let source_b = format!("external:{}", b.id);
    let bound = |source: String, key: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_,Uuid>("SELECT ci_id FROM ci_source_records WHERE organization_id=$1 AND source=$2 AND external_id=$3")
        .bind(org).bind(source).bind(key).fetch_one(&db).await.unwrap()
        }
    };
    let cache = bound(source_a.clone(), "42").await;
    assert_ne!(cache, bound(source_b.clone(), "42").await);
    assert_eq!(cache, bound(source_b.clone(), "87").await);
    let attributes = |id| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, Value>("SELECT meta FROM cis WHERE id=$1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    assert_eq!(attributes(cache).await["owner"], "team-A");
    let uri = format!("/api/v1/orgs/{org}/ci-types/{ty}/field-authorities");
    let policy = json!({"fields":{"owner":source_b},"expected_fields":{}});
    assert_eq!(
        send(&app, Method::PUT, &uri, Some(&token), Some(policy.clone()))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::PUT, &uri, Some(&token), Some(policy))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(pull_once(&db, &b, false, 1).await.unwrap().updated, 1);
    assert_eq!(attributes(cache).await["owner"], "team-B");
    assert_eq!(
        send(
            &app,
            Method::PUT,
            &uri,
            Some(&token),
            Some(json!({"fields":{},"expected_fields":{"owner":source_b}}))
        )
        .await
        .0,
        StatusCode::OK
    );
    let ci_uri = format!("/api/v1/orgs/{org}/cis/{cache}");
    let mut manual_meta = attributes(cache).await;
    manual_meta["owner"] = json!("SRE");
    let (status, body) = send(
        &app,
        Method::PUT,
        &ci_uri,
        Some(&token),
        Some(json!({"meta":manual_meta})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(pull_once(&db, &b, false, 1).await.unwrap().updated, 0);
    assert_eq!(attributes(cache).await["owner"], "SRE");
    sqlx::query("UPDATE cis SET meta=meta || $1 WHERE id=$2")
        .bind(json!({"owner":"discovery","agent_state":"observed"}))
        .bind(cache)
        .execute(&db)
        .await
        .unwrap();
    let rediscovered = attributes(cache).await;
    assert_eq!(rediscovered["owner"], "SRE");
    assert_eq!(rediscovered["agent_state"], "observed");
    let (status, evidence) = send(
        &app,
        Method::GET,
        &format!("{ci_uri}/source-evidence"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{evidence}");
    assert_eq!(evidence["data"].as_array().unwrap().len(), 2);
    assert!(evidence["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["field"] == "owner" && f["source"] == "manual"));
    assert!(evidence["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["source"] == source_b && f["observation"]["meta"]["owner"] == "team-B"));
    let mut cleared_meta = attributes(cache).await;
    cleared_meta.as_object_mut().unwrap().remove("owner");
    let (status, body) = send(
        &app,
        Method::PUT,
        &ci_uri,
        Some(&token),
        Some(json!({"meta":cleared_meta})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(pull_once(&db, &b, false, 1).await.unwrap().updated, 0);
    assert!(attributes(cache).await.get("owner").is_none());
    assert_eq!(
        send(
            &app,
            Method::PUT,
            &uri,
            Some(&token),
            Some(json!({"fields":{"owner":"manual"},"expected_fields":{}}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(pull_once(&db, &b, false, 1).await.unwrap().updated, 0);
    assert_eq!(
        send(
            &app,
            Method::PUT,
            &uri,
            Some(&token),
            Some(json!({"fields":{"owner":source_b},"expected_fields":{"owner":"manual"}}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(pull_once(&db, &b, false, 1).await.unwrap().updated, 1);
    assert_eq!(attributes(cache).await["owner"], "team-B");
    sqlx::query("UPDATE cis SET meta=meta || $1 WHERE id=$2")
        .bind(json!({"owner":"other","agent_state":"updated"}))
        .bind(cache)
        .execute(&db)
        .await
        .unwrap();
    let rediscovered = attributes(cache).await;
    assert_eq!(rediscovered["owner"], "team-B");
    assert_eq!(rediscovered["agent_state"], "updated");
    assert_eq!(push_once(&db, &a).await.unwrap(), (1, 0));
    assert_eq!(*pushed.lock().await, vec!["42"]);
    pushed.lock().await.clear();
    assert_eq!(push_once(&db, &b).await.unwrap(), (2, 0));
    let mut ids = pushed.lock().await.clone();
    ids.sort();
    assert_eq!(ids, vec!["42", "87"]);
    // Historical imports have an unqualified ID. Present it for confirmation, even
    // when only one legacy CI happens to match it.
    sqlx::query("INSERT INTO cis(organization_id,ci_type_id,name,meta) VALUES($1,$2,'legacy',$3)")
        .bind(org)
        .bind(ty)
        .bind(json!({"external_id":"91"}))
        .execute(&db)
        .await
        .unwrap();
    *data.lock().await = json!([{"id":91,"name":"legacy","owner":"external"}]);
    assert_eq!(pull_once(&db, &a, false, 1).await.unwrap().pending, 1);
    let mut keyed = config(&db, org, ty, &base).await;
    keyed.field_mapping["cloud_account_id"] = json!("account");
    keyed.field_mapping["cloud_resource_id"] = json!("resource");
    keyed.field_mapping["meta"]["note"] = json!("detail");
    let account:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'cloud-identity','aws','fixture') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    let existing:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name,cloud_account_id,cloud_resource_id) VALUES($1,$2,'discovered',$3,'native-9') RETURNING id")
        .bind(org).bind(ty).bind(account).fetch_one(&db).await.unwrap();
    *data.lock().await = json!([{"id":"mapped","name":"remote-name","account":account,"resource":"native-9","owner":"cloud-team","detail":"matched"},
        {"id":"missing-account","name":"cannot-create","resource":"native-9"}]);
    let result = pull_once(&db, &keyed, false, 1).await.unwrap();
    assert_eq!((result.updated, result.created, result.failed), (1, 0, 1));
    assert_eq!(
        bound(format!("external:{}", keyed.id), "mapped").await,
        existing
    );
    assert!(attributes(existing).await.get("owner").is_none());
    assert_eq!(attributes(existing).await["note"], "matched");
    server.abort();
}

async fn csv(app: &Router, org: Uuid, ty: Uuid, token: &str, text: &str) -> Value {
    let boundary = "reconciliation-fixture";
    let body=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"ci_type_id\"\r\n\r\n{ty}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"conflict_strategy\"\r\n\r\nupsert\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"assets.csv\"\r\nContent-Type: text/csv\r\n\r\n{text}\r\n--{boundary}--\r\n");
    let response = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/orgs/{org}/cis/import"))
                .header("authorization", format!("Bearer {token}"))
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let result: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::OK, "{result}");
    result["data"].clone()
}

#[tokio::test]
async fn namesakes_need_review_and_stale_or_cross_scope_decisions_cannot_write() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let ty = model(&db, org).await;
    let mut candidates = vec![];
    for _ in 0..2 {
        let account:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,$2,'aws','fixture') RETURNING id")
            .bind(org).bind(Uuid::new_v4().to_string()).fetch_one(&db).await.unwrap();
        let ci:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name,cloud_account_id,cloud_resource_id) VALUES($1,$2,'db',$3,'instance1') RETURNING id")
            .bind(org).bind(ty).bind(account).fetch_one(&db).await.unwrap();
        candidates.push((ci, account));
    }
    let input = "name,display_name\ndb,Chosen";
    let first = csv(&app, org, ty, &token, input).await;
    assert_eq!(first["pending"], 1, "{first}");
    assert_eq!(csv(&app, org, ty, &token, input).await["pending"], 1);
    let path = format!("/api/v1/orgs/{org}/cmdb/reconciliation");
    let (status, reviews) = send(&app, Method::GET, &path, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{reviews}");
    assert_eq!(reviews["meta"]["total"], 1);
    let r = &reviews["data"][0];
    assert_eq!(r["reason"], "name_match");
    assert_eq!(r["candidates"].as_array().unwrap().len(), 2);
    let decision = format!("{path}/{}/decision", r["id"].as_str().unwrap());
    let mut b = json!({"action":"link","version":r["version"],"ci_id":Uuid::new_v4(),"reason":"Source inventory confirmed by owner"});
    assert_eq!(
        send(&app, Method::POST, &decision, Some(&token), Some(b.clone()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    b["ci_id"] = json!(candidates[1].0);
    b["version"] = json!(0);
    assert_eq!(
        send(&app, Method::POST, &decision, Some(&token), Some(b.clone()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    b["version"] = r["version"].clone();
    for _ in 0..2 {
        let (s, v) = send(&app, Method::POST, &decision, Some(&token), Some(b.clone())).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    assert_eq!(csv(&app, org, ty, &token, input).await["pending"], 0);
    let (_, resolved) = send(
        &app,
        Method::GET,
        &format!("{path}?status=resolved"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(resolved["data"][0]["decision_history"][0]["action"], "link");
    assert_eq!(
        resolved["data"][0]["decision_history"][0]["review"]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let second = csv(
        &app,
        org,
        ty,
        &token,
        &format!(
            "cloud_account_id,cloud_resource_id,name,display_name\n{},instance1,db,Other",
            candidates[0].1
        ),
    )
    .await;
    assert_eq!(second["updated"], 1, "{second}");
    let names: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id,display_name FROM cis WHERE organization_id=$1 ORDER BY display_name",
    )
    .bind(org)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        names,
        vec![
            (candidates[1].0, "Chosen".into()),
            (candidates[0].0, "Other".into())
        ]
    );
    let (_, other_token) = identity(&app).await;
    for (method, url, body) in [(Method::GET, path, None), (Method::POST, decision, Some(b))] {
        assert_eq!(
            send(&app, method, &url, Some(&other_token), body).await.0,
            StatusCode::FORBIDDEN
        );
    }
}
