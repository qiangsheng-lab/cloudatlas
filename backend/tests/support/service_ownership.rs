use super::{
    send, setup,
    workspace_environment::{identity, organization, reader},
};
use axum::{
    http::{Method, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

async fn api(
    app: &Router,
    actor: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
    code: StatusCode,
) -> Value {
    let (actual, response) = send(app, method, path, Some(actor), body).await;
    assert_eq!(actual, code, "{path}: {response}");
    response
}
async fn deployment(db: &PgPool, ws: Uuid, org: Uuid, service: Uuid) -> Uuid {
    let dep: Uuid =
        sqlx::query_scalar("INSERT INTO services(organization_id,name) VALUES($1,$2) RETURNING id")
            .bind(org)
            .bind(service.to_string())
            .fetch_one(db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_service_deployments(workspace_id,organization_id,catalog_service_id,deployment_id) VALUES($1,$2,$3,$4)")
        .bind(ws).bind(org).bind(service).bind(dep).execute(db).await.unwrap();
    dep
}
fn item<'a>(v: &'a Value, key: &str) -> &'a Value {
    v["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["item"] == key)
        .unwrap()
}
#[tokio::test]
async fn delegated_business_actions_follow_readable_deployments_and_audit_each_decision() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (admin, owner) = identity(&app).await;
    let (user, limited) = identity(&app).await;
    let (single, single_admin) = identity(&app).await;
    let pre = organization(&app, &owner).await;
    let prod = organization(&app, &owner).await;
    let (ws,team,service):(Uuid,Uuid,Uuid)=sqlx::query_as("WITH w AS(INSERT INTO business_workspaces(name) VALUES($1) RETURNING id), t AS(INSERT INTO workspace_teams(workspace_id,name) SELECT id,'ops' FROM w RETURNING *),
      s AS(INSERT INTO workspace_services(workspace_id,team_id,name) SELECT workspace_id,id,'gateway' FROM t RETURNING *) SELECT w.id,t.id,s.id FROM w,t,s").bind(pre.to_string()).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$3,'pre'),($2,$3,'prod')").bind(pre).bind(prod).bind(ws).execute(&db).await.unwrap();
    reader(&db, pre, single).await;
    sqlx::query("INSERT INTO user_roles(user_id,organization_id,role_id) SELECT $1,$2,id FROM roles WHERE organization_id IS NULL AND name='Owner' ON CONFLICT DO NOTHING")
        .bind(single).bind(pre).execute(&db).await.unwrap();
    let p = deployment(&db, ws, pre, service).await;
    let d = deployment(&db, ws, prod, service).await;
    for org in [pre, prod] {
        reader(&db, org, user).await;
        sqlx::query("INSERT INTO cmdb_business_readers VALUES($1,$2)")
            .bind(org)
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO cmdb_business_grants VALUES($1,$2,'team',$3)")
        .bind(pre)
        .bind(user)
        .bind(team)
        .execute(&db)
        .await
        .unwrap();
    let base = format!("/api/v1/orgs/{pre}/services/{p}/ownership");
    let other = format!("/api/v1/orgs/{prod}/services/{d}/ownership");
    let grant = format!("/api/v1/orgs/{pre}/catalog/services/{service}/maintenance-grants");
    let ok = StatusCode::OK;
    let forbidden = StatusCode::FORBIDDEN;
    let report = api(&app, &limited, Method::GET, &base, None, ok).await;
    let mut b = json!({"item":"owner","operation_id":Uuid::new_v4(),"expected_version":item(&report,"owner")["version"],"decision":"confirm","reason":"on-call roster","value_id":user});
    let decisions = format!("{base}/decisions");
    api(
        &app,
        &limited,
        Method::POST,
        &decisions,
        Some(b.clone()),
        forbidden,
    )
    .await;
    api(&app, &single_admin, Method::GET, &grant, None, forbidden).await;
    let state = api(&app, &owner, Method::GET, &grant, None, ok).await;
    let added=api(&app,&owner,Method::PUT,&grant,Some(json!({"expected_version":state["data"]["version"],"add":[{"user_id":user,"action":"maintain_owner"}]})),ok).await;
    api(
        &app,
        &limited,
        Method::GET,
        &other,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    api(
        &app,
        &limited,
        Method::PUT,
        &format!("/api/v1/orgs/{pre}/services/{p}/ingress"),
        Some(json!({})),
        forbidden,
    )
    .await;
    let mut wrong = b.clone();
    wrong["item"] = json!("internal");
    wrong["decision"] = json!("not_applicable");
    api(
        &app,
        &limited,
        Method::POST,
        &decisions,
        Some(wrong),
        forbidden,
    )
    .await;
    let first = api(
        &app,
        &limited,
        Method::POST,
        &decisions,
        Some(b.clone()),
        ok,
    )
    .await;
    assert_eq!(
        first,
        api(
            &app,
            &limited,
            Method::POST,
            &decisions,
            Some(b.clone()),
            ok
        )
        .await
    );
    let report = api(&app, &limited, Method::GET, &base, None, ok).await;
    assert_eq!(item(&report, "owner")["value_id"], json!(user));
    assert_eq!(item(&report, "owner")["state"], "confirmed");
    b["operation_id"] = json!(Uuid::new_v4());
    api(
        &app,
        &limited,
        Method::POST,
        &decisions,
        Some(b.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    b["expected_version"] = item(&report, "owner")["version"].clone();
    b["decision"] = json!("revoke");
    api(
        &app,
        &limited,
        Method::POST,
        &decisions,
        Some(b.clone()),
        forbidden,
    )
    .await;
    api(&app, &owner, Method::POST, &decisions, Some(b.clone()), ok).await;
    let revoked = api(&app, &owner, Method::GET, &base, None, ok).await;
    assert_eq!(item(&revoked, "owner")["state"], "revoked");
    assert!(item(&revoked, "owner")["value_id"].is_null());
    sqlx::query("INSERT INTO cmdb_business_grants VALUES($1,$2,'team',$3)")
        .bind(prod)
        .bind(user)
        .bind(team)
        .execute(&db)
        .await
        .unwrap();
    let prod_report = api(&app, &limited, Method::GET, &other, None, ok).await;
    assert_eq!(prod_report["data"]["access"]["can_owner"], true);
    assert_eq!(item(&prod_report, "owner")["state"], "missing");
    b["decision"] = json!("confirm");
    b["expected_version"] = item(&prod_report, "owner")["version"].clone();
    b["operation_id"] = json!(Uuid::new_v4());
    b["value_id"] = json!(single);
    api(
        &app,
        &limited,
        Method::POST,
        &format!("{other}/decisions"),
        Some(b.clone()),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    b["value_id"] = json!(admin);
    api(
        &app,
        &limited,
        Method::POST,
        &format!("{other}/decisions"),
        Some(b.clone()),
        ok,
    )
    .await;
    // Legacy deployment edits invalidate the original provenance.
    sqlx::query("UPDATE services SET owner_id=$2 WHERE id=$1")
        .bind(d)
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    let stale = api(&app, &limited, Method::GET, &other, None, ok).await;
    assert_eq!(item(&stale, "owner")["state"], "needs_review");
    let visibility = format!("/api/v1/orgs/{prod}/cmdb/visibility");
    let before = api(&app, &limited, Method::GET, &visibility, None, ok).await;
    api(&app,&owner,Method::PUT,&grant,Some(json!({"expected_version":added["data"]["version"],"remove":[{"user_id":user,"action":"maintain_owner"}]})),ok).await;
    assert_ne!(
        before["meta"]["access_revision"],
        api(&app, &limited, Method::GET, &visibility, None, ok).await["meta"]["access_revision"]
    );
    api(
        &app,
        &limited,
        Method::POST,
        &format!("{other}/decisions"),
        Some(b),
        forbidden,
    )
    .await;
    let n:i64=sqlx::query_scalar("SELECT count(*) FROM ci_audit_logs WHERE organization_id=$1 AND resource_type='service_ownership' AND resource_id=$2").bind(pre).bind(p.to_string()).fetch_one(&db).await.unwrap();
    assert_eq!(n, 2);
}

#[tokio::test]
async fn shared_alb_rule_scope_is_retained_in_audit_evidence_and_both_directions() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let acct:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'test','alibaba','fixture') RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    let dep: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'published') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let other: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'legacy-lb-only') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for (model, name) in [
        ("cloud_lb", "internal-alb"),
        ("k8s_pod", "own"),
        ("k8s_pod", "foreign"),
    ] {
        ids.push(sqlx::query_scalar::<_,Uuid>("INSERT INTO cis(organization_id,cloud_account_id,ci_type_id,cloud_resource_id,name,meta) SELECT $1,$2,id,$4,$4,'{\"address_type\":\"Intranet\"}' FROM ci_types WHERE organization_id IS NULL AND name=$3 RETURNING id")
            .bind(org).bind(acct).bind(model).bind(name).fetch_one(&db).await.unwrap());
    }
    let [lb, pod, foreign] = ids[..] else {
        unreachable!()
    };
    sqlx::query(
        "INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'workload'),($3,$4,'ingress')",
    )
    .bind(dep)
    .bind(pod)
    .bind(other)
    .bind(lb)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO ci_network_cluster_scans VALUES($1,$2,'east','vpc','ack',1,true)")
        .bind(org)
        .bind(acct)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cmdb_ack_route_scans(organization_id,account_id,cluster_id,region,vpc_id,generation,complete) VALUES($1,$2,'ack','east','vpc',1,true)").bind(org).bind(acct).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO ci_network_lb_scans(organization_id,account_id,lb_ci_id,region,vpc_id,product,generation,run_id,complete,issues) VALUES($1,$2,$3,'east','vpc','alb',1,gen_random_uuid(),true,'[]')").bind(org).bind(acct).bind(lb).execute(&db).await.unwrap();
    let def:Uuid=sqlx::query_scalar("SELECT a.id FROM ci_object_associations a JOIN ci_association_kinds k ON k.id=a.association_kind_id AND k.name='registered_backend'
        JOIN ci_types t ON t.id=a.dst_ci_type_id AND t.name='k8s_pod' WHERE a.organization_id IS NULL").fetch_one(&db).await.unwrap();
    let mut edges = vec![];
    for (idx, target) in [pod, foreign].into_iter().enumerate() {
        let uid = format!("uid-{idx}");
        let group = format!("group-{idx}");
        let e: Uuid = sqlx::query_scalar(
            "SELECT ci_observe_relation($1,$2,$3,$4,'manual','manual',NULL,NULL,NULL,'{}')",
        )
        .bind(org)
        .bind(def)
        .bind(lb)
        .bind(target)
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO ci_network_k8s_identities VALUES($1,$2,'ack',$3,$4,'pod','{}',NULL,1,true)").bind(org).bind(acct).bind(target).bind(&uid).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO ci_network_members(lb_ci_id,member_key,group_id,group_kind,target_type,target_id,port,bindings,target_uid,target_ci_id,edge_id,resolution,status,forwarding,generation,run_id)
            VALUES($1,$2,$2,'server_group','pod',$3,8080,$4,$3,$5,$6,'resolved','confirmed',true,1,gen_random_uuid())").bind(lb).bind(group).bind(&uid)
            .bind(json!([{"kind":"rule","rule_id":"allowed-rule","condition_types":["Host","Path"],"hosts":["gateway.test"],"paths":["/*"]},
                         {"kind":"rule","rule_id":"unrelated-rule","condition_types":["Host","Path"],"hosts":["other.test"],"paths":["/*"]}]))
            .bind(target).bind(e).execute(&db).await.unwrap();
        edges.push(e);
    }
    sqlx::query("INSERT INTO cmdb_ack_routes VALUES($1,$2,'ack','internal-alb','ingress-uid','ns','gateway','gateway.test','/','Prefix','gateway','uid-0',8080)").bind(org).bind(acct).execute(&db).await.unwrap();
    let base = format!("/api/v1/orgs/{org}");
    let ownership = format!("{base}/services/{dep}/ownership");
    let key = format!("internal:{lb}");
    let report = api(&app, &owner, Method::GET, &ownership, None, StatusCode::OK).await;
    assert_eq!(item(&report, &key)["basis"], "route");
    let submit = |which: &str, snapshot: &Value, action: &str| json!({"item":which,"expected_version":item(snapshot,which)["version"],"operation_id":Uuid::new_v4(),"decision":action,"reason":"reviewed deployment publication"});
    let decision_url = format!("{ownership}/decisions");
    api(
        &app,
        &owner,
        Method::POST,
        &decision_url,
        Some(submit(&key, &report, "reject")),
        StatusCode::OK,
    )
    .await;
    let omitted = api(&app, &owner, Method::GET, &ownership, None, StatusCode::OK).await;
    api(
        &app,
        &owner,
        Method::POST,
        &decision_url,
        Some(submit("internal", &omitted, "not_applicable")),
        StatusCode::OK,
    )
    .await;
    let empty = api(&app, &owner, Method::GET, &ownership, None, StatusCode::OK).await;
    assert_eq!(item(&empty, "internal")["state"], "not_applicable");
    sqlx::query("UPDATE cmdb_ack_routes SET ingress_uid='new-ingress' WHERE organization_id=$1")
        .bind(org)
        .execute(&db)
        .await
        .unwrap();
    let report = api(&app, &owner, Method::GET, &ownership, None, StatusCode::OK).await;
    assert_eq!(item(&report, &key)["state"], "needs_review");
    assert_eq!(item(&report, "internal")["state"], "needs_review");

    let body = json!({"item":key,"expected_version":item(&report,&key)["version"],"operation_id":Uuid::new_v4(),"decision":"confirm","reason":"ACK route and matching ALB registration"});
    api(
        &app,
        &owner,
        Method::POST,
        &format!("{ownership}/decisions"),
        Some(body),
        StatusCode::OK,
    )
    .await;
    let evidence = api(
        &app,
        &owner,
        Method::GET,
        &format!("{base}/cis/{lb}/network-evidence?deployment_id={dep}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(evidence["meta"]["total"], 1);
    assert!(evidence.to_string().contains("allowed-rule"));
    assert!(!evidence.to_string().contains("unrelated-rule"));
    let overview = api(
        &app,
        &owner,
        Method::GET,
        &format!("{base}/cmdb/network/forwarding?by=deployment&subject={dep}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(overview["data"][0]["target_id"], json!(pod));
    let other_paths = api(
        &app,
        &owner,
        Method::GET,
        &format!("{base}/cmdb/network/forwarding?by=deployment&subject={other}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert!(other_paths["data"][0]["target_id"].is_null());
    let deps = api(
        &app,
        &owner,
        Method::GET,
        &format!(
            "{base}/cmdb/relationship-overview/dependencies?by=deployment&subject={dep}&hops=1"
        ),
        None,
        StatusCode::OK,
    )
    .await;
    assert!(!deps.to_string().contains(&foreign.to_string()));
    for (target, total) in [(pod, 1), (foreign, 0)] {
        let rev = api(
            &app,
            &owner,
            Method::GET,
            &format!("{base}/cis/{target}/business-impact?hops=1&group=deployment"),
            None,
            StatusCode::OK,
        )
        .await;
        assert_eq!(rev["meta"]["total"], total);
        assert!(!rev.to_string().contains(&other.to_string()));
    }
    sqlx::query("UPDATE cmdb_ack_route_scans SET complete=false WHERE organization_id=$1")
        .bind(org)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        item(
            &api(&app, &owner, Method::GET, &ownership, None, StatusCode::OK).await,
            &key
        )["state"],
        "confirmed"
    );
    sqlx::query("DELETE FROM cmdb_ack_routes WHERE organization_id=$1")
        .bind(org)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE cmdb_ack_route_scans SET complete=true WHERE organization_id=$1")
        .bind(org)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("SELECT cmdb_review_changed_routes($1,$2)")
        .bind(org)
        .bind(acct)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        item(
            &api(&app, &owner, Method::GET, &ownership, None, StatusCode::OK).await,
            &key
        )["state"],
        "needs_review"
    );
}
