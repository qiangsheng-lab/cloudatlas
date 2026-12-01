use super::{
    send, setup,
    workspace_environment::{identity, organization},
};
use axum::{
    http::{Method, StatusCode},
    Router,
};
use serde_json::{json, Value};
use uuid::Uuid;
async fn req(app: &Router, token: &str, method: Method, url: &str, body: Option<Value>) -> Value {
    let (status, v) = send(app, method, url, Some(token), body).await;
    assert_eq!(status, StatusCode::OK, "{url}: {v}");
    v
}

#[tokio::test]
async fn governance_scope_costs_queue_concurrency_and_replay() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let other = organization(&app, &token).await;
    let (_, outsider) = identity(&app).await;
    let base = format!("/api/v1/orgs/{org}");
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre'),($3,$2,'prod')").bind(org).bind(ws).bind(other).execute(&db).await.unwrap();
    let service: Uuid = sqlx::query_scalar(
        "INSERT INTO workspace_services(workspace_id,name) VALUES($1,'App') RETURNING id",
    )
    .bind(ws)
    .fetch_one(&db)
    .await
    .unwrap();
    let dep: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'unmapped') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let ty: Uuid = sqlx::query_scalar(
        "SELECT id FROM ci_types WHERE organization_id IS NULL AND name='cloud_instance' LIMIT 1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let acct:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'source','mock','fixture') RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    let ci:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,cloud_account_id,cloud_resource_id,name,cloud_region) VALUES($1,$2,$3,'v-1','Host','east') RETURNING id").bind(org).bind(ty).bind(acct).fetch_one(&db).await.unwrap();
    let foreign: Uuid = sqlx::query_scalar(
        "INSERT INTO cis(organization_id,ci_type_id,name) VALUES($1,$2,'Foreign') RETURNING id",
    )
    .bind(other)
    .bind(ty)
    .fetch_one(&db)
    .await
    .unwrap();
    let qurl = format!("{base}/cmdb/quality");
    let list = |metric: &str, status: &str| format!("{qurl}/items?metric={metric}&status={status}");
    let preview = format!("{base}/cmdb/ownership/preview");
    let apply = format!("{base}/cmdb/ownership/apply");
    let cfg = format!("{base}/cmdb/ownership/policies");
    let initial = req(&app, &token, Method::GET, &qurl, None).await;
    assert!(initial["data"]["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["metric"] == "ownership" && m["counts"]["unknown"] == 1));
    for metric in ["no_deployment", "unmapped"] {
        assert_eq!(
            req(&app, &token, Method::GET, &list(metric, "issue"), None).await["meta"]["total"],
            1
        );
    }
    let policy = json!({"ci_type_id":ty,"mode":"direct","roles":["owner"]});
    req(&app, &token, Method::PUT, &cfg, Some(policy)).await;
    assert_eq!(
        req(&app, &token, Method::GET, &list("ownership", "issue"), None).await["data"][0]["id"],
        json!(ci)
    );
    let planned = req(
        &app,
        &token,
        Method::POST,
        &preview,
        Some(
            json!({"ci_ids":[ci,foreign],"action":"bind","catalog_service":service,"role":"owner"}),
        ),
    )
    .await;
    assert_eq!(planned["data"]["creates_default"], true);
    assert_eq!(
        req(
            &app,
            &token,
            Method::GET,
            &list("no_deployment", "issue"),
            None
        )
        .await["meta"]["total"],
        1
    );
    let op = json!({"operation_id":planned["data"]["operation_id"]});
    let first = req(&app, &token, Method::POST, &apply, Some(op.clone()));
    let second = req(&app, &token, Method::POST, &apply, Some(op.clone()));
    let (one, two) = tokio::join!(first, second);
    assert_eq!(one, two);
    assert_eq!(one["data"]["results"][0]["status"], "applied");
    assert_eq!(one["data"]["results"][1]["status"], "rejected");
    assert_eq!(
        req(&app, &token, Method::GET, &list("ownership", "ok"), None).await["meta"]["total"],
        1
    );
    assert_eq!(
        req(
            &app,
            &token,
            Method::GET,
            &list("no_deployment", "issue"),
            None
        )
        .await["meta"]["total"],
        0
    );
    let default_id:Uuid=sqlx::query_scalar("SELECT deployment_id FROM workspace_service_deployments WHERE catalog_service_id=$1 AND is_default").bind(service).fetch_one(&db).await.unwrap();
    let candidate = json!({"ci_ids":[ci],"action":"transfer","from_deployment":default_id,"to_deployment":dep,"role":"owner"});
    let stale = req(&app, &token, Method::POST, &preview, Some(candidate)).await;
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'shared')")
        .bind(dep)
        .bind(ci)
        .execute(&db)
        .await
        .unwrap();
    let conflicted = req(
        &app,
        &token,
        Method::POST,
        &apply,
        Some(json!({"operation_id":stale["data"]["operation_id"]})),
    )
    .await;
    assert_eq!(conflicted["data"]["results"][0]["status"], "conflict");
    let none = req(
        &app,
        &token,
        Method::GET,
        &format!("{base}/catalog/costs?by=root"),
        None,
    )
    .await;
    assert_eq!(none["data"]["amount"], Value::Null);
    assert_eq!(none["data"]["service_cost"], Value::Null);
    sqlx::query("INSERT INTO expenses(organization_id,cloud_account_id,cloud_resource_id,cost,date,currency) VALUES($1,$2,'v-1',17,current_date,'USD')").bind(org).bind(acct).execute(&db).await.unwrap();
    for suffix in [
        "by=root".into(),
        format!("by=deployment&subject={dep}"),
        format!("by=service&subject={service}"),
    ] {
        let cost = req(
            &app,
            &token,
            Method::GET,
            &format!("{base}/catalog/costs?{suffix}"),
            None,
        )
        .await;
        assert_eq!(cost["data"]["amount"].as_f64(), Some(17.));
        assert_eq!(cost["data"]["service_cost"].as_f64(), Some(17.));
        assert_eq!(cost["data"]["breakdown"]["direct"].as_f64(), Some(17.));
        assert_eq!(cost["data"]["matched_bills"], 1);
    }
    sqlx::query("UPDATE expenses SET cost=0 WHERE organization_id=$1 AND cloud_account_id=$2 AND cloud_resource_id='v-1'").bind(org).bind(acct).execute(&db).await.unwrap();
    let measured_zero = req(
        &app,
        &token,
        Method::GET,
        &format!("{base}/catalog/costs?by=root"),
        None,
    )
    .await;
    assert_eq!(measured_zero["data"]["amount"].as_f64(), Some(0.));
    assert_eq!(measured_zero["data"]["service_cost"].as_f64(), Some(0.));
    assert_eq!(measured_zero["data"]["matched_bills"], 1);
    // One resource/day contains both a prepaid payment and a metered charge.
    // The payment remains in the billed ledger and is absent from operational cost.
    sqlx::query("UPDATE expenses SET cost=25 WHERE organization_id=$1 AND cloud_account_id=$2 AND cloud_resource_id='v-1'")
        .bind(org).bind(acct).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO raw_expenses(organization_id,cloud_account_id,external_id,billing_period,cloud_resource_id,cost,currency,cloud_specific)
        VALUES($1,$2,'v-1',CURRENT_DATE,'v-1',25,'USD',$3)")
        .bind(org).bind(acct).bind(json!({"line_items":[
            {"source":"ListConsumeSummary","line_item_type":"订阅预付费用","workspace_cost":12},
            {"source":"ListConsumeSummary","line_item_type":"云资源按量费用","workspace_cost":13}
        ]})).execute(&db).await.unwrap();
    let split = req(
        &app,
        &token,
        Method::GET,
        &format!("{base}/catalog/costs?by=service&subject={service}"),
        None,
    )
    .await;
    assert_eq!(split["data"]["billed_amount"].as_f64(), Some(25.));
    assert_eq!(split["data"]["service_cost"].as_f64(), Some(13.));
    assert_eq!(split["data"]["coverage"]["prepaid_unresolved"], 1);
    let drawer = req(
        &app,
        &token,
        Method::GET,
        &format!("{base}/services/{default_id}/costs"),
        None,
    )
    .await;
    assert_eq!(drawer["data"]["total_cost"].as_f64(), Some(25.));
    assert_eq!(
        drawer["data"]["ci_costs"][0]["service_cost"].as_f64(),
        Some(13.)
    );
    let hist = req(
        &app,
        &token,
        Method::GET,
        &format!("{base}/catalog/activity?by=service&subject={service}"),
        None,
    )
    .await;
    assert!(hist["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["action"] == "ownership" && r["records"] == 1));
    assert_eq!(
        send(&app, Method::GET, &qurl, Some(&outsider), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, Method::POST, &apply, Some(&outsider), Some(op))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn governance_quality_distinguishes_inheritance_and_partial_evidence() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let pre = format!("/api/v1/orgs/{org}");
    let acct:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'test','alibaba','integration-only') RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    let host: Uuid = sqlx::query_scalar(
        "SELECT id FROM ci_types WHERE is_builtin AND name='cloud_instance' LIMIT 1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let disk: Uuid = sqlx::query_scalar(
        "SELECT id FROM ci_types WHERE is_builtin AND name='cloud_snapshot' LIMIT 1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let dep: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'owned') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let root: Uuid = sqlx::query_scalar(
        "INSERT INTO cis(organization_id,ci_type_id,name) VALUES($1,$2,'root') RETURNING id",
    )
    .bind(org)
    .bind(host)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'responsible')")
        .bind(dep)
        .bind(root)
        .execute(&db)
        .await
        .unwrap();
    let child:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name,cloud_account_id,cloud_region,parent_ci_id) VALUES($1,$2,'orphan snapshot',$3,'east',$4) RETURNING id").bind(org).bind(disk).bind(acct).bind(root).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO cis(organization_id,ci_type_id,name,cloud_account_id,cloud_region) VALUES($1,$2,'unknown snapshot',$3,'east')").bind(org).bind(disk).bind(acct).execute(&db).await.unwrap();
    let cfg = format!("{pre}/cmdb/ownership/policies");
    req(&app,&token,Method::PUT,&cfg,Some(json!({"ci_type_id":disk,"mode":"inherit","roles":["responsible"],"ancestor_kinds":["parent"]}))).await;
    let list = |metric: &str, st: &str| {
        format!("{pre}/cmdb/quality/items?metric={metric}&status={st}&ci_type_id={disk}&cloud_account_id={acct}&region=east")
    };
    let accepted = req(&app, &token, Method::GET, &list("ownership", "ok"), None).await;
    assert_eq!(accepted["data"][0]["id"], json!(child));
    let run = Uuid::new_v4();
    sqlx::query("INSERT INTO ci_relation_scopes(organization_id,scope_key,rule,account_id,region,generation,run_id,complete) VALUES($1,'east-1','snapshot_source_disk',$2,'east',1,$3,false)").bind(org).bind(acct).bind(run).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO ci_relation_pending(organization_id,scope_key,rule,source_resource_id,target_resource_id,src_ci_id,reason,run_id) VALUES($1,'east-1','snapshot_source_disk','snap-1','vol-unknown',$2,'target_missing',$3)").bind(org).bind(child).bind(run).execute(&db).await.unwrap();
    let counts = req(
        &app,
        &token,
        Method::GET,
        &format!("{pre}/cmdb/quality?ci_type_id={disk}&cloud_account_id={acct}&region=east"),
        None,
    )
    .await;
    let metrics = counts["data"]["metrics"].as_array().unwrap();
    let val = |m: &str| metrics.iter().find(|x| x["metric"] == m).unwrap()["counts"].clone();
    assert_eq!(val("ownership")["eligible"], 2);
    assert_eq!(
        val("snapshot_relation"),
        json!({"eligible":1,"issue":1,"unknown":1,"exempt":0})
    );
    for st in ["issue", "unknown"] {
        assert_eq!(
            req(
                &app,
                &token,
                Method::GET,
                &list("snapshot_relation", st),
                None
            )
            .await["meta"]["total"],
            val("snapshot_relation")[st]
        );
    }
    let (reader, rt) = identity(&app).await;
    super::workspace_environment::reader(&db, org, reader).await;
    sqlx::query("INSERT INTO cmdb_business_readers(organization_id,user_id) VALUES($1,$2)")
        .bind(org)
        .bind(reader)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        send(&app, Method::GET, &list("ownership", "ok"), Some(&rt), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let hidden = req(
        &app,
        &rt,
        Method::GET,
        &format!("{pre}/catalog/costs"),
        None,
    )
    .await;
    assert_eq!(hidden["data"]["direct_cis"], 0);
    assert_eq!(
        req(
            &app,
            &rt,
            Method::GET,
            &format!("{pre}/catalog/activity"),
            None
        )
        .await["meta"]["total"],
        0
    );
}
