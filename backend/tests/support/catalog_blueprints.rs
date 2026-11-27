use super::{
    setup,
    workspace_environment::{identity, organization, reader, request},
};
use axum::http::{Method, StatusCode};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use uuid::Uuid;

#[tokio::test]
async fn versioned_hierarchy_preserves_canonical_identity_and_scoped_members() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (u, token) = identity(&app).await;
    let (read, rt) = identity(&app).await;
    let org = organization(&app, &token).await;
    reader(&db, org, read).await;
    let(ws,team,product,application,service):(Uuid,Uuid,Uuid,Uuid,Uuid)=sqlx::query_as("WITH w AS(INSERT INTO business_workspaces(name) VALUES($1) RETURNING id),
 t AS(INSERT INTO workspace_teams(workspace_id,name) SELECT id,'Ops' FROM w RETURNING *), p AS(INSERT INTO workspace_products(workspace_id,team_id,name,code) SELECT workspace_id,id,'Platform','core' FROM t RETURNING *),
 a AS(INSERT INTO workspace_applications(workspace_id,product_id,name,code) SELECT workspace_id,id,'Checkout','checkout' FROM p RETURNING *),
 s AS(INSERT INTO workspace_services(workspace_id,application_id,name,code) SELECT workspace_id,id,'Orders','orders' FROM a RETURNING id)
 SELECT w.id,t.id,p.id,a.id,s.id FROM w,t,p,a,s").bind(org.to_string()).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre')").bind(org).bind(ws).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_catalog_editors VALUES($1,$2)")
        .bind(ws)
        .bind(u)
        .execute(&db)
        .await
        .unwrap();
    let (level, nested, node, leaf) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let cfg = json!({"version":0,"levels":[{"id":level,"name":"Domain","boundary":"application_service"},{"id":nested,"name":"Group","boundary":"application_service"}],
 "nodes":[{"id":node,"level_id":level,"name":"Payments","anchor_id":application},{"id":leaf,"level_id":nested,"name":"Settlement","anchor_id":application,"parent_id":node}],"placements":[{"node_id":leaf,"child_id":service}]});
    let base = format!("/api/v1/orgs/{org}");
    let url = format!("{base}/catalog/hierarchy");
    request(
        &app,
        Method::PUT,
        &url,
        &rt,
        Some(cfg.clone()),
        StatusCode::FORBIDDEN,
    )
    .await;
    let saved = request(
        &app,
        Method::PUT,
        &url,
        &token,
        Some(cfg.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved["version"], 1);
    request(
        &app,
        Method::PUT,
        &url,
        &token,
        Some(cfg.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    let mut wrong = cfg.clone();
    wrong["version"] = json!(1);
    wrong["nodes"][1]["parent_id"] = json!(leaf);
    request(
        &app,
        Method::PUT,
        &url,
        &token,
        Some(wrong),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let data = request(
        &app,
        Method::GET,
        &format!("{base}/catalog"),
        &token,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(data["hierarchy"]["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(data["services"][0]["application_id"], json!(application));
    assert_eq!(data["products"][0]["team_id"], json!(team));
    assert_eq!(data["applications"][0]["product_id"], json!(product));
    let dep: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'pre') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO workspace_service_deployments(deployment_id,organization_id,workspace_id,catalog_service_id) VALUES($1,$2,$3,$4)").bind(dep).bind(org).bind(ws).bind(service).execute(&db).await.unwrap();
    for id in [node, leaf] {
        let r = request(
            &app,
            Method::GET,
            &format!("{base}/cmdb/relationship-overview/dependencies?by=node&subject={id}"),
            &token,
            None,
            StatusCode::OK,
        )
        .await;
        assert_eq!(r["services"], 1)
    }
    sqlx::query("INSERT INTO cmdb_business_readers(organization_id,user_id) VALUES($1,$2)")
        .bind(org)
        .bind(read)
        .execute(&db)
        .await
        .unwrap();
    let hidden = request(&app, Method::GET, &url, &rt, None, StatusCode::OK).await;
    assert!(hidden["nodes"].as_array().unwrap().is_empty());
    sqlx::query("INSERT INTO cmdb_business_grants(organization_id,user_id,dimension,subject_id) VALUES($1,$2,'product',$3)").bind(org).bind(read).bind(product).execute(&db).await.unwrap();
    let visible = request(&app, Method::GET, &url, &rt, None, StatusCode::OK).await;
    assert_eq!(visible["nodes"].as_array().unwrap().len(), 2);
}

fn report(key: &SigningKey, payload: &Value) -> Value {
    let bytes = serde_json::to_vec(payload).unwrap();
    json!({"payload_b64":STANDARD.encode(&bytes),"signature_b64":STANDARD.encode(key.sign(&bytes).to_bytes())})
}
#[tokio::test]
async fn signed_process_inventory_and_atomic_cluster_rollout() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let (r, rt) = identity(&app).await;
    let org = organization(&app, &token).await;
    reader(&db, org, r).await;
    let base = format!("/api/v1/orgs/{org}");
    let dep: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'orders-a') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let dep2: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'orders-b') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let host:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,name,ci_type_id) SELECT $1,'host-a',id FROM ci_types WHERE name='cloud_instance' AND organization_id IS NULL RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO service_cis(service_id,ci_id) VALUES($1,$2)")
        .bind(dep)
        .bind(host)
        .execute(&db)
        .await
        .unwrap();
    let template = request(
        &app,
        Method::POST,
        &format!("{base}/service-templates"),
        &token,
        Some(json!({"name":"orders","service_type":"application"})),
        StatusCode::CREATED,
    )
    .await;
    let id = template["id"].as_str().unwrap();
    let service_url = format!("{base}/service-templates/{id}");
    let cfg = json!({"version":0,"processes":[{"key":"http","binary":"orders","protocol":"tcp","address":"*","port":9443}]});
    request(
        &app,
        Method::PUT,
        &format!("{service_url}/processes"),
        &token,
        Some(cfg.clone()),
        StatusCode::OK,
    )
    .await;
    request(
        &app,
        Method::PUT,
        &format!("{service_url}/processes"),
        &token,
        Some(cfg),
        StatusCode::CONFLICT,
    )
    .await;
    let rev = request(
        &app,
        Method::POST,
        &format!("{service_url}/revisions"),
        &token,
        None,
        StatusCode::OK,
    )
    .await;
    let base_c = format!("{base}/cmdb/cluster-templates");
    let cluster = request(
        &app,
        Method::POST,
        &base_c,
        &token,
        Some(json!({"name":"Orders stack"})),
        StatusCode::OK,
    )
    .await;
    let cid = cluster["id"].as_str().unwrap();
    let c_url = format!("{base_c}/{cid}/revisions");
    let modules =
        json!({"modules":[{"key":"api","name":"Orders API","service_revision_id":rev["id"]}]});
    let c_rev = request(
        &app,
        Method::POST,
        &c_url,
        &token,
        Some(modules.clone()),
        StatusCode::OK,
    )
    .await;
    let cr = c_rev["id"].as_str().unwrap();
    assert_eq!(
        request(
            &app,
            Method::POST,
            &c_url,
            &token,
            Some(modules),
            StatusCode::OK
        )
        .await["created"],
        false
    );
    let preview_url = format!("{c_url}/{cr}/preview");
    let apply_url = format!("{c_url}/{cr}/apply");
    let targets = json!([{"id":Uuid::new_v4(),"name":"Blue","deployments":{"api":dep}},{"id":Uuid::new_v4(),"name":"Green","deployments":{"api":dep2}}]);
    let mut body = json!({"targets":targets});
    request(
        &app,
        Method::POST,
        &preview_url,
        &rt,
        Some(body.clone()),
        StatusCode::FORBIDDEN,
    )
    .await;
    let preview = request(
        &app,
        Method::POST,
        &preview_url,
        &token,
        Some(body.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["targets"][0]["modules"][0]["instances"], 1);
    assert_eq!(preview["blocked"], false);
    body["fingerprint"] = preview["fingerprint"].clone();
    body["operation_id"] = preview["operation_id"].clone();
    sqlx::query("INSERT INTO service_cis(service_id,ci_id) VALUES($1,$2)")
        .bind(dep2)
        .bind(host)
        .execute(&db)
        .await
        .unwrap();
    request(
        &app,
        Method::POST,
        &apply_url,
        &token,
        Some(body.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM cmdb_cluster_instances WHERE organization_id=$1"
        )
        .bind(org)
        .fetch_one(&db)
        .await
        .unwrap(),
        0
    );
    let fresh = request(
        &app,
        Method::POST,
        &preview_url,
        &token,
        Some(json!({"targets":targets})),
        StatusCode::OK,
    )
    .await;
    body["operation_id"] = fresh["operation_id"].clone();
    body["fingerprint"] = fresh["fingerprint"].clone();
    let applied = request(
        &app,
        Method::POST,
        &apply_url,
        &token,
        Some(body.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(applied["applied"], 2);
    assert_eq!(
        request(
            &app,
            Method::POST,
            &apply_url,
            &token,
            Some(body),
            StatusCode::OK
        )
        .await,
        applied
    );
    let url = format!("{base}/services/{dep}/process-instances");
    let hosts = format!("{base}/cis/{host}");
    assert_eq!(
        request(&app, Method::GET, &url, &token, None, StatusCode::OK).await["items"][0]["status"],
        "unreported"
    );
    let key = SigningKey::from_bytes(&[17; 32]);
    let wrong = SigningKey::from_bytes(&[19; 32]);
    let enroll = json!({"version":0,"public_key":STANDARD.encode(key.verifying_key().as_bytes())});
    request(
        &app,
        Method::PUT,
        &format!("{hosts}/process-observer"),
        &token,
        Some(enroll),
        StatusCode::OK,
    )
    .await;
    let post = format!("{hosts}/process-observations");
    let mut payload = json!({"schema":1,"org_id":org,"ci_id":host,"report_id":Uuid::new_v4(),"observed_at":chrono::Utc::now(),"complete":true,"listeners":[{"binary":"orders","protocol":"tcp","address":"127.0.0.1","port":9443,"pid":881}]});
    request(
        &app,
        Method::POST,
        &post,
        &token,
        Some(report(&wrong, &payload)),
        StatusCode::FORBIDDEN,
    )
    .await;
    for _ in 0..2 {
        request(
            &app,
            Method::POST,
            &post,
            &token,
            Some(report(&key, &payload)),
            StatusCode::OK,
        )
        .await;
    }
    assert_eq!(
        request(&app, Method::GET, &url, &token, None, StatusCode::OK).await["items"][0]["status"],
        "matched"
    );
    payload["listeners"][0]["port"] = json!(8181);
    request(
        &app,
        Method::POST,
        &post,
        &token,
        Some(report(&key, &payload)),
        StatusCode::CONFLICT,
    )
    .await;
    for (complete, listeners, age, expected) in [
        (true, payload["listeners"].clone(), 0, "mismatch"),
        (false, json!([]), 0, "partial"),
        (true, json!([]), 0, "absent"),
    ] {
        payload["report_id"] = json!(Uuid::new_v4());
        payload["observed_at"] = json!(chrono::Utc::now() - chrono::Duration::hours(age));
        payload["complete"] = json!(complete);
        payload["listeners"] = listeners;
        request(
            &app,
            Method::POST,
            &post,
            &token,
            Some(report(&key, &payload)),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            request(&app, Method::GET, &url, &token, None, StatusCode::OK).await["items"][0]
                ["status"],
            expected
        );
    }
    sqlx::query("UPDATE cmdb_process_observations SET observed_at=observed_at-interval '2 days' WHERE organization_id=$1").bind(org).execute(&db).await.unwrap();
    assert_eq!(
        request(&app, Method::GET, &url, &token, None, StatusCode::OK).await["items"][0]["status"],
        "stale"
    );
    let mut scope = payload.clone();
    scope["ci_id"] = json!(Uuid::new_v4());
    request(
        &app,
        Method::POST,
        &post,
        &token,
        Some(report(&key, &scope)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    sqlx::query("INSERT INTO cmdb_business_readers(organization_id,user_id) VALUES($1,$2)")
        .bind(org)
        .bind(r)
        .execute(&db)
        .await
        .unwrap();
    request(&app, Method::GET, &post, &rt, None, StatusCode::FORBIDDEN).await;
    request(&app, Method::GET, &url, &rt, None, StatusCode::NOT_FOUND).await;

    // The same host can serve a second application. Restricted readers see only expected sockets.
    let(ws,team,product,application,logical):(Uuid,Uuid,Uuid,Uuid,Uuid)=sqlx::query_as("WITH w AS(INSERT INTO business_workspaces(name) VALUES($1) RETURNING id),
 t AS(INSERT INTO workspace_teams(workspace_id,name) SELECT id,'Ops' FROM w RETURNING *),p AS(INSERT INTO workspace_products(workspace_id,team_id,name,code) SELECT workspace_id,id,'Shop','shop' FROM t RETURNING *),
 a AS(INSERT INTO workspace_applications(workspace_id,product_id,name,code) SELECT workspace_id,id,'Orders','orders' FROM p RETURNING *),
 s AS(INSERT INTO workspace_services(workspace_id,application_id,name) SELECT workspace_id,id,'Api' FROM a RETURNING id)
 SELECT w.id,t.id,p.id,a.id,s.id FROM w,t,p,a,s").bind(format!("signed {org}")).fetch_one(&db).await.unwrap();
    let _ = (team, application);
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre')").bind(org).bind(ws).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_service_deployments(organization_id,workspace_id,catalog_service_id,deployment_id) VALUES($1,$2,$3,$4)").bind(org).bind(ws).bind(logical).bind(dep).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO cmdb_business_grants(organization_id,user_id,dimension,subject_id) VALUES($1,$2,'product',$3)").bind(org).bind(r).bind(product).execute(&db).await.unwrap();
    payload["listeners"] = json!([{"binary":"orders","protocol":"tcp","address":"127.0.0.1","port":9443,"pid":880},{"binary":"orders","protocol":"tcp","address":"127.0.0.1","port":8181,"pid":881}]);
    payload["observed_at"] = json!(chrono::Utc::now());
    payload["report_id"] = json!(Uuid::new_v4());
    request(
        &app,
        Method::POST,
        &post,
        &token,
        Some(report(&key, &payload)),
        StatusCode::OK,
    )
    .await;
    let restricted = request(&app, Method::GET, &url, &rt, None, StatusCode::OK).await;
    assert_eq!(
        restricted["items"][0]["actual"].as_array().unwrap().len(),
        1
    );
    assert_eq!(restricted["items"][0]["actual"][0]["port"], 9443);
    request(
        &app,
        Method::GET,
        &format!("{base}/services/{dep2}/process-instances"),
        &rt,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    request(&app, Method::GET, &post, &rt, None, StatusCode::FORBIDDEN).await;
    // An additional immutable cluster revision can rename the module; removing its older key
    // changes membership only and leaves the independently pinned deployment intact.
    let next=request(&app,Method::POST,&c_url,&token,Some(json!({"modules":[{"key":"edge","name":"Orders Edge","service_revision_id":rev["id"]}]})),StatusCode::OK).await;
    let upgraded = json!([{"id":targets[0]["id"],"name":"Blue","deployments":{"edge":dep}}]);
    let verify_url = format!("{c_url}/{}", next["id"].as_str().unwrap());
    let diff = request(
        &app,
        Method::POST,
        &format!("{verify_url}/preview"),
        &token,
        Some(json!({"targets":upgraded})),
        StatusCode::OK,
    )
    .await;
    let rows = diff["targets"][0]["modules"].as_array().unwrap();
    assert_eq!(
        rows.iter().find(|v| v["action"] == "remove").unwrap()["instances"],
        1
    );
    request(&app,Method::POST,&format!("{verify_url}/apply"),&token,Some(json!({"targets":upgraded,"fingerprint":diff["fingerprint"],"operation_id":diff["operation_id"]})),StatusCode::OK).await;
    assert_eq!(
        request(&app, Method::GET, &url, &token, None, StatusCode::OK).await["revision_id"],
        rev["id"]
    );
}

#[tokio::test]
async fn cluster_first_instantiation_into_empty_catalog_service_creates_only_reviewed_deployments()
{
    let Some((app, db)) = setup().await else {
        return;
    };
    let (user, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let base = format!("/api/v1/orgs/{org}");
    let(ws,application,logical):(Uuid,Uuid,Uuid)=sqlx::query_as("WITH w AS (INSERT INTO business_workspaces(name) VALUES ($1) RETURNING id),
 t AS (INSERT INTO workspace_teams(workspace_id,name) SELECT id,'Owners' FROM w RETURNING *),
 p AS (INSERT INTO workspace_products(workspace_id,team_id,code,name) SELECT workspace_id,id,'unit','Unit' FROM t RETURNING *),
 a AS (INSERT INTO workspace_applications(workspace_id,product_id,code,name) SELECT workspace_id,id,'shop','Shop' FROM p RETURNING *),
 s AS (INSERT INTO workspace_services(workspace_id,application_id,name) SELECT workspace_id,id,'Checkout' FROM a RETURNING id)
 SELECT w.id,a.id,s.id FROM w,a,s").bind(org.to_string()).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre')").bind(org).bind(ws).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_catalog_editors(workspace_id,user_id) VALUES($1,$2)")
        .bind(ws)
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    let node = Uuid::new_v4();
    let level = Uuid::new_v4();
    let hierarchy = json!({"version":0,"levels":[{"name":"Domain","id":level,"boundary":"application_service"}],"nodes":[{"id":node,"name":"Payments","level_id":level,"anchor_id":application}],"placements":[{"node_id":node,"child_id":logical}]});
    request(
        &app,
        Method::PUT,
        &format!("{base}/catalog/hierarchy"),
        &token,
        Some(hierarchy),
        StatusCode::OK,
    )
    .await;
    let service = request(
        &app,
        Method::POST,
        &format!("{base}/service-templates"),
        &token,
        Some(json!({"name":"api","service_type":"application"})),
        StatusCode::CREATED,
    )
    .await;
    let service_url = format!(
        "{base}/service-templates/{}",
        service["id"].as_str().unwrap()
    );
    let rev = request(
        &app,
        Method::POST,
        &format!("{service_url}/revisions"),
        &token,
        None,
        StatusCode::OK,
    )
    .await;
    let tpl = request(
        &app,
        Method::POST,
        &format!("{base}/cmdb/cluster-templates"),
        &token,
        Some(json!({"name":"Checkout stack"})),
        StatusCode::OK,
    )
    .await;
    let url = format!(
        "{base}/cmdb/cluster-templates/{}/revisions",
        tpl["id"].as_str().unwrap()
    );
    let mut modules = json!({"modules":[{"key":"api","name":"API","service_revision_id":rev["id"],"catalog_node_id":node}]});
    let r = request(
        &app,
        Method::POST,
        &url,
        &token,
        Some(modules.clone()),
        StatusCode::OK,
    )
    .await;
    let stable = Uuid::new_v4();
    let target = Uuid::new_v4();
    let batch = json!({"targets":[{"id":target,"name":"Pre checkout","deployments":{"api":stable},"create_deployments":{"api":{"name":"checkout-pre","catalog_service_id":logical}}}]});
    let prefix = format!("{url}/{}", r["id"].as_str().unwrap());
    let arr = request(
        &app,
        Method::POST,
        &format!("{prefix}/preview"),
        &token,
        Some(batch.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(arr["blocked"], false);
    assert_eq!(
        arr["targets"][0]["modules"][0]["create_deployment"]["catalog_service_id"],
        json!(logical)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM services WHERE organization_id=$1")
            .bind(org)
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    // A second logical service is a real workspace member but is outside the pinned directory node.
    let sibling:Uuid=sqlx::query_scalar("INSERT INTO workspace_services(workspace_id,application_id,name) VALUES($1,$2,'Other') RETURNING id").bind(ws).bind(application).fetch_one(&db).await.unwrap();
    let mut wrong = batch.clone();
    wrong["targets"][0]["create_deployments"]["api"]["catalog_service_id"] = json!(sibling);
    let bad = request(
        &app,
        Method::POST,
        &format!("{prefix}/preview"),
        &token,
        Some(wrong),
        StatusCode::OK,
    )
    .await;
    assert_eq!(bad["blocked"], true);
    assert_eq!(bad["targets"][0]["modules"][0]["outside_node"], true);
    let mut foreign = batch.clone();
    foreign["targets"][0]["create_deployments"]["api"]["catalog_service_id"] =
        json!(Uuid::new_v4());
    request(
        &app,
        Method::POST,
        &format!("{prefix}/preview"),
        &token,
        Some(foreign),
        StatusCode::NOT_FOUND,
    )
    .await;
    // A published requirement with no selected inputs produces a structured missing count.
    let kind: Uuid = sqlx::query_scalar(
        "SELECT id FROM ci_types WHERE name='cloud_instance' AND organization_id IS NULL",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    request(
        &app,
        Method::POST,
        &format!("{service_url}/items"),
        &token,
        Some(json!({"ci_type_id":kind,"min_count":1,"is_required":true})),
        StatusCode::CREATED,
    )
    .await;
    let required = request(
        &app,
        Method::POST,
        &format!("{service_url}/revisions"),
        &token,
        None,
        StatusCode::OK,
    )
    .await;
    modules["modules"][0]["service_revision_id"] = required["id"].clone();
    let two = request(
        &app,
        Method::POST,
        &url,
        &token,
        Some(modules),
        StatusCode::OK,
    )
    .await;
    let prefix2 = format!("{url}/{}", two["id"].as_str().unwrap());
    let unmet = request(
        &app,
        Method::POST,
        &format!("{prefix2}/preview"),
        &token,
        Some(batch.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(unmet["blocked"], true);
    assert_eq!(
        unmet["targets"][0]["modules"][0]["comparison"]["items"][0]["missing"],
        1
    );
    let mut blocked = batch.clone();
    blocked["fingerprint"] = unmet["fingerprint"].clone();
    blocked["operation_id"] = unmet["operation_id"].clone();
    request(
        &app,
        Method::POST,
        &format!("{prefix2}/apply"),
        &token,
        Some(blocked),
        StatusCode::CONFLICT,
    )
    .await;
    let mut confirmed = batch;
    confirmed["fingerprint"] = arr["fingerprint"].clone();
    confirmed["operation_id"] = arr["operation_id"].clone();
    for _ in 0..2 {
        request(
            &app,
            Method::POST,
            &format!("{prefix}/apply"),
            &token,
            Some(confirmed.clone()),
            StatusCode::OK,
        )
        .await;
    }
    let actual:(Uuid,Uuid,Uuid)=sqlx::query_as("SELECT d.id,m.catalog_service_id,p.revision_id FROM services d JOIN workspace_service_deployments m ON m.deployment_id=d.id JOIN service_deployment_revisions p ON p.deployment_id=d.id WHERE d.organization_id=$1").bind(org).fetch_one(&db).await.unwrap();
    assert_eq!(
        actual,
        (
            stable,
            logical,
            rev["id"].as_str().unwrap().parse().unwrap()
        )
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cis WHERE organization_id=$1")
            .bind(org)
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
}
