//! Integration tests for the k8s rightsizing pipeline (spec/plan
//! 2026-08-17): create a kubernetes cloud account, then exercise the
//! persistence + recompute path directly with fixture structs — cluster
//! upsert, workload upsert, usage samples, P95 recommendation math.
//! Mirrors the harness of `cloud_credentials_tests.rs`.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use cloudatlas_lib::modules::cloud::adapters::kubernetes::{
    K8sNodeInfo, K8sWorkload, KubernetesAdapter,
};
use cloudatlas_lib::modules::k8s::pipeline::{
    compute_recommendation, recompute_recommendations, record_samples, sync_cluster,
    upsert_cluster, upsert_workloads,
};
use cloudatlas_lib::{config, db, routes, state, state::AppState};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_DB_URL: &str = "postgres://cloudatlas:cloudatlas@localhost:5432/cloudatlas_test";

fn test_db_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| TEST_DB_URL.to_string())
}

/// Ensure the test database exists, then apply migrations and build the app.
/// Returns None (test skipped) when the database is unreachable and no
/// DATABASE_URL was explicitly provided — CI always sets DATABASE_URL so the
/// suite stays strict there.
async fn setup() -> Option<(axum::Router, sqlx::PgPool)> {
    let url = test_db_url();
    let explicit = std::env::var("DATABASE_URL").is_ok();

    // Quick reachability probe before sqlx's long acquire timeout.
    let host = url
        .split("://")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .and_then(|authority| authority.rsplit('@').next()) // strip user:pass@
        .unwrap_or("localhost:5432");
    if tokio::net::TcpStream::connect(host).await.is_err() {
        if !explicit {
            eprintln!(
                "SKIP: database at {host} unreachable — run with DATABASE_URL=... to execute integration tests"
            );
            return None;
        }
        panic!("DATABASE_URL {url} is not reachable");
    }

    // Set required env vars for Config::from_env (idempotent).
    if std::env::var("DATABASE_URL").is_err() {
        std::env::set_var("DATABASE_URL", TEST_DB_URL);
    }
    if std::env::var("JWT_SECRET").is_err() {
        std::env::set_var("JWT_SECRET", "integration-test-secret-at-least-32-chars");
    }
    if std::env::var("ENCRYPTION_KEY").is_err() {
        std::env::set_var(
            "ENCRYPTION_KEY",
            "0000000000000000000000000000000000000000000000000000000000000000",
        );
    }

    // Create the test database if it does not exist yet.
    {
        let opts: sqlx::postgres::PgConnectOptions = url.parse().expect("valid DATABASE_URL");
        let db_name = opts.get_database().unwrap_or("cloudatlas_test").to_string();
        let admin = sqlx::PgPool::connect_with(opts.database("postgres"))
            .await
            .expect("connect to postgres admin db");
        let _ = sqlx::query(sqlx::AssertSqlSafe(&*format!(
            "CREATE DATABASE \"{db_name}\""
        )))
        .execute(&admin)
        .await; // ignore "already exists"
        admin.close().await;
    }

    let pool = db::create_pool(&url, 5, 1, 300, 1800, 30)
        .await
        .expect("connect to test db");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations applied");

    let cfg = config::Config::from_env().expect("config loads");
    let app_state: AppState = state::AppState::new(pool.clone(), cfg);
    let app = routes::build_router(app_state);
    Some((app, pool))
}

/// Perform one HTTP request against the router and return (status, body).
async fn send(
    app: &axum::Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    let req = match body {
        Some(b) => builder
            .header("content-type", "application/json")
            .body(Body::from(b.to_string()))
            .expect("valid body"),
        None => builder.body(Body::empty()).expect("empty body"),
    };

    let resp = app.clone().oneshot(req).await.expect("request completes");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .expect("read body");
    let value: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, value)
}

/// Register a fresh user + org; returns (token, org_id).
async fn register_and_org(app: &axum::Router) -> (String, String) {
    let (status, body) = send(
        app,
        Method::POST,
        "/api/v1/auth/register",
        None,
        Some(json!({
            "email": format!("k8s-{}@test.dev", uuid::Uuid::new_v4()),
            "password": "Test1234!",
            "display_name": "K8s Tester",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "register: {body}");
    let token = body["data"]["access_token"]
        .as_str()
        .expect("token")
        .to_string();

    let (status, body) = send(
        app,
        Method::POST,
        "/api/v1/organizations",
        Some(&token),
        Some(json!({ "name": format!("K8s Org {}", uuid::Uuid::new_v4()) })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "org: {body}");
    let org_id = body["data"]["id"].as_str().expect("org id").to_string();
    (token, org_id)
}

#[tokio::test]
async fn k8s_sync_links_paginated_owners_and_recovers_pod_metrics() {
    use axum::extract::{OriginalUri, Query, State};
    use axum::routing::get;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    async fn cluster_api(
        State(rescheduled): State<Arc<AtomicBool>>,
        OriginalUri(uri): OriginalUri,
        Query(query): Query<HashMap<String, String>>,
    ) -> (StatusCode, axum::Json<Value>) {
        let body = match uri.path() {
            "/apis/metrics.k8s.io/v1beta1/pods" if !rescheduled.load(Ordering::Relaxed) => {
                return (
                    StatusCode::FORBIDDEN,
                    axum::Json(json!({"reason":"Forbidden"})),
                );
            }
            "/apis/metrics.k8s.io/v1beta1/pods" => json!({"items":[
                {"metadata":{"namespace":"apps","name":"web-pod"},
                 "containers":[{"usage":{"cpu":"50m","memory":"64Mi"}}]},
                {"metadata":{"namespace":"apps","name":"agent-pod"},
                 "containers":[{"usage":{"cpu":"25m"}}]}
            ]}),
            "/api/v1/nodes" => json!({ "items": [
                { "metadata": { "name": "node-a" }},
                { "metadata": { "name": "node-b" }}
            ] }),
            "/api/v1/namespaces" => json!({ "items": [
                { "metadata": { "name": "apps" }},
                { "metadata": { "name": "empty" }}
            ] }),
            "/apis/apps/v1/replicasets" if !query.contains_key("continue") => {
                json!({"items": [], "metadata": { "continue": "second+/=" }})
            }
            "/apis/apps/v1/replicasets" => {
                assert_eq!(query["continue"], "second+/=");
                json!({ "items": [{ "metadata": {
                    "namespace": "apps", "name": "web-rs",
                    "ownerReferences": [{ "kind": "Deployment", "name": "web", "controller": true }]
                }}] })
            }
            "/api/v1/pods" => {
                let node = if rescheduled.load(Ordering::Relaxed) {
                    "node-b"
                } else {
                    "node-a"
                };
                json!({ "items": [
                    { "metadata": {
                        "namespace": "apps", "name": "web-pod",
                        "ownerReferences": [{ "kind":"ReplicaSet", "name":"web-rs" }]
                    }, "spec": { "nodeName": node } },
                    { "metadata": {
                        "namespace": "apps", "name": "agent-pod",
                        "ownerReferences": [{ "kind":"DaemonSet", "name":"agent" }]
                    }, "spec": { "nodeName": "node-b" } }
                ] })
            }
            "/apis/apps/v1/deployments" => {
                json!({ "items": [{ "metadata": { "namespace": "apps", "name": "web" },
                  "spec":{"template":{"spec":{"containers":[{"name":"web",
                    "resources":{"requests":{"cpu":"500m","memory":"512Mi"}}}]}}}}] })
            }
            "/apis/apps/v1/daemonsets" => {
                json!({ "items": [{ "metadata": { "namespace": "apps", "name": "agent" }}] })
            }
            "/apis/apps/v1/statefulsets" | "/apis/batch/v1/jobs" | "/apis/batch/v1/cronjobs" => {
                json!({ "items": [] })
            }
            _ => return (StatusCode::NOT_FOUND, axum::Json(json!({}))),
        };
        (StatusCode::OK, axum::Json(body))
    }

    let Some((app, pool)) = setup().await else {
        return;
    };
    let (token, org) = register_and_org(&app).await;
    let org: Uuid = org.parse().unwrap();
    let account: Uuid = sqlx::query_scalar(
        "INSERT INTO cloud_accounts (organization_id, name, provider, credentials_enc) VALUES ($1,'Topology','kubernetes','fixture') RETURNING id",
    )
    .bind(org)
    .fetch_one(&pool)
    .await
    .unwrap();
    let rescheduled = Arc::new(AtomicBool::new(false));
    let mock = axum::Router::new()
        .fallback(get(cluster_api))
        .with_state(rescheduled.clone());
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, mock).await.unwrap() });
    let adapter = KubernetesAdapter::from_credentials(
        &json!({"server": url, "token": "fixture"}),
        &json!({}),
    )
    .unwrap();

    let relationships = r#"SELECT src.name, k.name, dst.name FROM ci_instance_associations e
        JOIN cis src ON src.id = e.src_ci_id JOIN cis dst ON dst.id = e.dst_ci_id
        JOIN ci_object_associations o ON o.id = e.object_association_id
        JOIN ci_association_kinds k ON k.id = o.association_kind_id
        WHERE e.organization_id = $1"#;
    for node in ["node-a", "node-b"] {
        sync_cluster(&pool, org, account, &adapter, "acceptance", &json!({}))
            .await
            .unwrap();
        let recovered = rescheduled.load(Ordering::Relaxed);
        let (code, clusters) = send(
            &app,
            Method::GET,
            &format!("/api/v1/orgs/{org}/k8s/clusters"),
            Some(&token),
            None,
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        let cluster = &clusters["data"][0];
        assert_eq!(
            cluster["pod_metrics_status"],
            if recovered { "available" } else { "forbidden" }
        );
        assert!(cluster["pod_metrics_checked_at"].is_string());
        let (code, summary) = send(
            &app,
            Method::GET,
            &format!("/api/v1/orgs/{org}/k8s/summary"),
            Some(&token),
            None,
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(summary["workload_count"], 2);
        assert_eq!(summary["evaluated_workload_count"], i64::from(recovered));
        assert_eq!(
            summary["cluster_totals"][cluster["id"].as_str().unwrap()]["evaluated_workload_count"],
            summary["evaluated_workload_count"]
        );
        assert_eq!(
            summary["top_namespaces"][0]["potential_savings"]
                .as_f64()
                .unwrap()
                > 0.0,
            recovered
        );
        assert_eq!(summary["total_savings"].as_f64().unwrap() > 0.0, recovered);
        let edges: Vec<(String, String, String)> = sqlx::query_as(relationships)
            .bind(org)
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(edges.len(), 8);
        for (src, kind, dst) in [
            ("acceptance", "contains", "empty"),
            ("web", "contains", "web-pod"),
            ("agent", "contains", "agent-pod"),
            ("web-pod", "run_on", node),
            ("agent-pod", "run_on", "node-b"),
        ] {
            assert!(
                edges
                    .iter()
                    .any(|edge| (edge.0.as_str(), edge.1.as_str(), edge.2.as_str())
                        == (src, kind, dst)),
                "missing {src} {kind} {dst}"
            );
        }
        rescheduled.store(true, Ordering::Relaxed);
    }
    server.abort();
}

#[tokio::test]
async fn rightsizing_scope_uses_all_namespaces_and_matches_the_workload_filter() {
    let Some((app, pool)) = setup().await else {
        return;
    };
    let (token, org_id) = register_and_org(&app).await;
    let org: Uuid = org_id.parse().unwrap();
    let east = Uuid::new_v4();
    let west = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO k8s_clusters (id, organization_id, name) VALUES ($1,$3,'east'),($2,$3,'west')",
    )
    .bind(east)
    .bind(west)
    .bind(org)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO k8s_workload_metrics (organization_id, cluster_id, namespace, workload_name, monthly_cost, potential_savings)
         SELECT $1, $2, 'apps', 'api-' || i, 10, 8 FROM generate_series(1, 51) i
         UNION ALL SELECT $1, $2, 'shared', 'dns-east', 4, 1
         UNION ALL SELECT $1, $3, 'shared', 'dns-west', 6, 2",
    )
    .bind(org).bind(east).bind(west).execute(&pool).await.unwrap();
    let base = format!("/api/v1/orgs/{org}/k8s");
    let (status, clusters) = send(
        &app,
        Method::GET,
        &format!("{base}/clusters"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(clusters["data"][0]["namespaces"], json!(["apps", "shared"]));
    assert_eq!(clusters["data"][1]["namespaces"], json!(["shared"]));

    let scope = format!("cluster_id={east}&namespace=shared");
    let (status, summary) = send(
        &app,
        Method::GET,
        &format!("{base}/summary?{scope}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, workloads) = send(
        &app,
        Method::GET,
        &format!("{base}/workloads?{scope}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(workloads["meta"]["total"], 1);
    assert_eq!(summary["workload_count"], workloads["meta"]["total"]);
    assert_eq!(summary["total_cost"].as_f64(), Some(4.0));
    assert_eq!(summary["total_savings"].as_f64(), Some(1.0));
    assert_eq!(summary["top_namespaces"].as_array().unwrap().len(), 1);
    assert_eq!(summary["top_namespaces"][0]["namespace"], "shared");
    assert_eq!(
        summary["cluster_totals"][east.to_string()]["workload_count"],
        1
    );
    assert!(summary["cluster_totals"].get(west.to_string()).is_none());

    let (_, both) = send(
        &app,
        Method::GET,
        &format!("{base}/summary?namespace=shared"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(both["cluster_count"], 2);
    assert_eq!(both["total_savings"].as_f64(), Some(3.0));
    let (_, empty) = send(
        &app,
        Method::GET,
        &format!("{base}/summary?cluster_id={west}&namespace=apps"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(empty["cluster_count"], 0);
    assert_eq!(empty["cluster_totals"], json!({}));
    assert_eq!(empty["top_namespaces"], json!([]));

    sqlx::query(
        "UPDATE organizations SET settings=jsonb_build_object('currency','CNY') WHERE id=$1",
    )
    .bind(org)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO exchange_rates(organization_id,from_currency,to_currency,rate) VALUES($1,'USD','CNY',7.25)",
    )
    .bind(org)
    .execute(&pool)
    .await
    .unwrap();
    let (status, converted) = send(
        &app,
        Method::GET,
        &format!("{base}/summary?{scope}&reporting_currency=true"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{converted}");
    assert_eq!(converted["currency"], "CNY");
    assert!(converted["currency_fallback"].is_null());
    assert_eq!(converted["total_cost"].as_f64(), Some(29.0));
    assert_eq!(converted["total_savings"].as_f64(), Some(7.25));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ack_service_cost_reserves_idle_and_already_attributed_cost() {
    let Some((app, pool)) = setup().await else {
        return;
    };
    let (_, org_id) = register_and_org(&app).await;
    let org = Uuid::parse_str(&org_id).expect("org id");
    let mut tx = pool.begin().await.expect("begin test");
    let account: Uuid = sqlx::query_scalar(
        r#"INSERT INTO cloud_accounts (organization_id,name,provider,credentials_enc)
           VALUES ($1,'ACK cost test','alibaba','fixture') RETURNING id"#,
    )
    .bind(org)
    .fetch_one(&mut *tx)
    .await
    .expect("test account");
    let cluster: Uuid = sqlx::query_scalar(
        r#"INSERT INTO k8s_clusters
              (organization_id,cloud_account_id,name,provider,total_vcpu,total_memory_gb,meta,last_synced_at)
           VALUES ($1,$2,'cost-test','alibaba',2,2,'{"cluster_id":"c-allocation-fixture"}',now())
           RETURNING id"#,
    )
    .bind(org)
    .bind(account)
    .fetch_one(&mut *tx)
    .await
    .expect("test cluster");
    sqlx::query(
        r#"INSERT INTO cis (organization_id,cloud_account_id,ci_type_id,cloud_resource_id,name,meta,discovered_at)
           SELECT $1,$2,ty.id,asset.resource_id,asset.name,asset.meta::jsonb,now()
           FROM (VALUES
             ('k8s_cluster','ack:c-allocation-fixture','Cost cluster','{}'),
             ('k8s_workload','k8s/wl/cost-test/default/a/Deployment','A',
              '{"replicas":1,"cpu_request_m":500,"mem_request_mi":512}'),
             ('k8s_workload','k8s/wl/cost-test/default/b/Deployment','B',
              '{"replicas":1,"cpu_request_m":500,"mem_request_mi":512}')
           ) asset(kind,resource_id,name,meta)
           JOIN ci_types ty ON ty.name=asset.kind AND ty.organization_id IS NULL"#,
    )
    .bind(org)
    .bind(account)
    .execute(&mut *tx)
    .await
    .expect("workload inventory");
    sqlx::query(
        r#"INSERT INTO expenses (organization_id,cloud_account_id,cloud_resource_id,service_name,date,cost,currency)
           VALUES ($1,$2,'c-allocation-fixture','csk',(now() AT TIME ZONE 'Asia/Shanghai')::date,100,'CNY')"#,
    )
    .bind(org)
    .bind(account)
    .execute(&mut *tx)
    .await
    .expect("actual provider cost");

    let totals_sql = r#"SELECT source_cost::float8,workload_cost::float8,unallocated_cost::float8,workload_count
                        FROM service_cost_k8s_coverage WHERE organization_id=$1 AND cluster_id=$2"#;
    let initial: (f64, f64, f64, i64) = sqlx::query_as(totals_sql)
        .bind(org)
        .bind(cluster)
        .fetch_one(&mut *tx)
        .await
        .expect("coverage includes idle");
    assert_eq!(initial, (100.0, 50.0, 50.0, 2));

    sqlx::query(
        r#"INSERT INTO expenses (organization_id,cloud_account_id,cloud_resource_id,service_name,date,cost,currency)
           VALUES ($1,$2,'k8s/wl/cost-test/default/b/Deployment','csk',
                   (now() AT TIME ZONE 'Asia/Shanghai')::date,4,'CNY')"#,
    )
    .bind(org)
    .bind(account)
    .execute(&mut *tx)
    .await
    .expect("directly billed workload");
    let adjusted: (f64, f64, f64, i64) = sqlx::query_as(totals_sql)
        .bind(org)
        .bind(cluster)
        .fetch_one(&mut *tx)
        .await
        .expect("direct bill keeps its share out of allocation");
    assert_eq!(adjusted, (100.0, 25.0, 75.0, 1));

    sqlx::query(
        r#"WITH owner AS (
               INSERT INTO services (organization_id,name) VALUES ($1,'ACK direct owner') RETURNING id
           )
           INSERT INTO service_cis (service_id,ci_id)
           SELECT owner.id,c.id FROM owner,cis c WHERE c.organization_id=$1
             AND c.cloud_resource_id='ack:c-allocation-fixture'"#,
    )
    .bind(org)
    .execute(&mut *tx)
    .await
    .expect("explicit cluster charge owner");
    let reassigned: Option<(f64, f64, f64, i64)> = sqlx::query_as(totals_sql)
        .bind(org)
        .bind(cluster)
        .fetch_optional(&mut *tx)
        .await
        .expect("assigned source stays direct");
    assert!(reassigned.is_none());
    tx.rollback().await.expect("discard fixture");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn k8s_pipeline_persists_and_recomputes() {
    let Some((app, pool)) = setup().await else {
        return; // DB unreachable and no explicit DATABASE_URL — skipped
    };

    // Org + kubernetes account (provider enum includes 'kubernetes').
    let (token, org_id) = register_and_org(&app).await;
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("/api/v1/orgs/{org_id}/cloud-accounts"),
        Some(&token),
        Some(json!({
            "name": "k8s-prod",
            "provider": "kubernetes",
            "credentials": { "server": "https://cluster.example", "token": "secret" },
            "config": { "cluster_name": "prod-cluster" },
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create account: {body}");
    let account_id: Uuid = body["data"]["id"].as_str().unwrap().parse().unwrap();
    let org: Uuid = org_id.parse().unwrap();

    // ── upsert cluster (create) ───────────────────────────────────────────
    let nodes = vec![
        K8sNodeInfo {
            name: "node-1".into(),
            cpu_cores: 8.0,
            memory_gb: 32.0,
            region: Some("cn-hangzhou".into()),
            provider: "on-prem".into(),
        },
        K8sNodeInfo {
            name: "node-2".into(),
            cpu_cores: 4.0,
            memory_gb: 16.0,
            region: Some("cn-hangzhou".into()),
            provider: "on-prem".into(),
        },
    ];
    let cluster_id = upsert_cluster(&pool, org, account_id, "prod-cluster", &nodes, 0.04, 0.005)
        .await
        .unwrap();
    let row: (i32, f64, f64) = sqlx::query_as(
        "SELECT node_count, total_vcpu::float8, total_memory_gb::float8 FROM k8s_clusters WHERE id = $1",
    )
    .bind(cluster_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0, 2, "node_count");
    assert_eq!(row.1, 12.0, "total_vcpu");
    assert_eq!(row.2, 48.0, "total_memory_gb");

    // ── upsert workloads (create + update requests) ───────────────────────
    let wl = |cpu: i64, mem: i64, usage: Option<(f64, f64)>| K8sWorkload {
        namespace: "prod".into(),
        name: "web".into(),
        kind: "Deployment".into(),
        cpu_request_m: cpu,
        mem_request_mi: mem,
        cpu_limit_m: None,
        mem_limit_mi: None,
        pod_names: vec!["web-abc".into()],
        usage,
    };
    let workloads = vec![wl(1000, 1024, Some((600.0, 800.0)))];
    let ids = upsert_workloads(&pool, org, cluster_id, &workloads)
        .await
        .unwrap();
    assert_eq!(ids.len(), 1, "one workload id");

    // ── samples + recompute ───────────────────────────────────────────────
    let inserted = record_samples(&pool, org, cluster_id, &workloads, &ids)
        .await
        .unwrap();
    assert_eq!(inserted, 1, "one sample inserted");
    let updated = recompute_recommendations(&pool, cluster_id, &workloads, &ids, 0.04, 0.005, 14)
        .await
        .unwrap();
    assert_eq!(updated, 1, "one workload recomputed");

    let row: (f64, f64, i32, i32, f64, f64) = sqlx::query_as(
        "SELECT cpu_p95_m::float8, mem_p95_mi::float8, cpu_rec_m, mem_rec_mi,
                monthly_cost::float8, potential_savings::float8
         FROM k8s_workload_metrics WHERE cluster_id = $1 AND workload_name = 'web'",
    )
    .bind(cluster_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0, 600.0, "cpu_p95_m (1 sample -> latest)");
    assert_eq!(row.2, 600, "cpu_rec_m");
    assert!(
        (row.4 - 32.85).abs() < 0.01,
        "monthly_cost {}, want ~32.85",
        row.4
    );
    assert!(row.5 > 0.0, "potential_savings {}", row.5);

    // ── no-usage path (metrics-server absent) leaves rec columns NULL ─────
    let workloads2 = vec![K8sWorkload {
        namespace: "prod".into(),
        name: "worker".into(),
        kind: "Job".into(),
        cpu_request_m: 200,
        mem_request_mi: 256,
        cpu_limit_m: None,
        mem_limit_mi: None,
        pod_names: vec![],
        usage: None,
    }];
    let ids2 = upsert_workloads(&pool, org, cluster_id, &workloads2)
        .await
        .unwrap();
    let updated2 =
        recompute_recommendations(&pool, cluster_id, &workloads2, &ids2, 0.04, 0.005, 14)
            .await
            .unwrap();
    assert_eq!(updated2, 0, "no samples -> skipped");

    // ── pure math sanity (unit behaviour double-checked here) ─────────────
    let samples = vec![100.0, 200.0, 300.0, 400.0, 500.0, 600.0];
    let (p95_cpu, p95_mem, rec_cpu, rec_mem, cost, savings) =
        compute_recommendation(1000, 1024, &samples, &samples, 0.04, 0.005);
    assert_eq!(p95_cpu, 600.0);
    assert_eq!(p95_mem, 600.0);
    assert_eq!(rec_cpu, 600);
    assert_eq!(rec_mem, 600);
    assert!((cost - 32.85).abs() < 1e-9, "cost {cost}");
    assert!(savings > 10.0 && savings < 15.0, "savings {savings}");
}
