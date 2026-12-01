//! Compare raw registrations and configured forwarding through the real scoped HTTP endpoints.
use super::{
    send, setup,
    workspace_environment::{identity, organization, reader},
};
use axum::{
    http::{Method, StatusCode},
    Router,
};
use serde_json::{json, Value};
use uuid::Uuid;

async fn call(app: &Router, token: &str, method: Method, path: &str, want: StatusCode) -> Value {
    let (code, body) = send(app, method, path, Some(token), None).await;
    assert_eq!(code, want, "{path}: {body}");
    body
}
#[tokio::test]
async fn network_evidence_scope_pagination_forward_reverse_and_withdrawal() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let (user, limited) = identity(&app).await;
    let (_, outside) = identity(&app).await;
    reader(&db, org, user).await;
    let acct:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc,config) VALUES($1,'network','alibaba','fixture','{\"lb_backend_discovery\":true}') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    let mut ids = Vec::new();
    for (model, native) in [
        ("cloud_lb", "lb"),
        ("cloud_instance", "visible"),
        ("cloud_instance", "hidden"),
        ("cloud_lb", "untested"),
    ] {
        ids.push(sqlx::query_scalar::<_,Uuid>("INSERT INTO cis(organization_id,ci_type_id,cloud_account_id,name,cloud_resource_id) SELECT $1,id,$2,$4,$4 FROM ci_types WHERE organization_id IS NULL AND name=$3 RETURNING id")
            .bind(org).bind(acct).bind(model).bind(native).fetch_one(&db).await.unwrap());
    }
    let [lb, visible, hidden, untested] = ids[..] else {
        unreachable!()
    };
    let (ws,team,service):(Uuid,Uuid,Uuid)=sqlx::query_as("WITH w AS(INSERT INTO business_workspaces(name) VALUES($1) RETURNING id),
        t AS (INSERT INTO workspace_teams(workspace_id,name) SELECT id,'ops' FROM w RETURNING *),
        s AS(INSERT INTO workspace_services(workspace_id,team_id,name) SELECT workspace_id,id,'service' FROM t RETURNING *)
        SELECT w.id,t.id,s.id FROM w,t,s").bind(org.to_string()).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_environments VALUES($1,$2,'pre')")
        .bind(org)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();
    let dep: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'service') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let other: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'hidden service') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO workspace_service_deployments(deployment_id,workspace_id,organization_id,catalog_service_id) VALUES($1,$2,$3,$4)")
        .bind(dep).bind(ws).bind(org).bind(service).execute(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'ingress'),($3,$4,'primary')",
    )
    .bind(dep)
    .bind(lb)
    .bind(other)
    .bind(hidden)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO cmdb_business_readers VALUES($1,$2)")
        .bind(org)
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cmdb_business_grants VALUES($1,$2,'team',$3)")
        .bind(org)
        .bind(user)
        .bind(team)
        .execute(&db)
        .await
        .unwrap();
    let run = Uuid::new_v4();
    sqlx::query("INSERT INTO ci_network_lb_scans(organization_id,account_id,lb_ci_id,region,product,generation,run_id,complete,issues)
        VALUES($1,$2,$3,'east','clb',1,$4,false,'[\"private failure\"]')").bind(org).bind(acct).bind(lb).bind(run).execute(&db).await.unwrap();
    let key = format!("aliyun/{acct}/east/registrations/{lb}");
    let def:Uuid=sqlx::query_scalar("SELECT d.id FROM ci_object_associations d JOIN ci_association_kinds k ON k.id=d.association_kind_id
        JOIN cis s ON s.id=$1 AND s.ci_type_id=d.src_ci_type_id JOIN cis t ON t.id=$2 AND t.ci_type_id=d.dst_ci_type_id WHERE k.name='registered_backend' AND d.organization_id IS NULL")
        .bind(lb).bind(visible).fetch_one(&db).await.unwrap();
    let mut edges = Vec::new();
    for (target, group, route, forward) in [
        (visible, "group-a", "listener", true),
        (visible, "group-b", "rule", true),
        (hidden, "mirror", "mirror", false),
    ] {
        let edge: Uuid = sqlx::query_scalar(
            "SELECT ci_observe_relation($1,$2,$3,$4,$5,'lb_backend_inventory',$6,1,NULL,'{}')",
        )
        .bind(org)
        .bind(def)
        .bind(lb)
        .bind(target)
        .bind(&key)
        .bind(run)
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO ci_network_members(lb_ci_id,member_key,group_id,group_kind,target_type,target_id,server_ip,bindings,target_ci_id,edge_id,resolution,status,forwarding,generation,run_id)
            VALUES($1,$2,$2,'group','ecs','i-private','10.1.2.3',$3,$4,$5,'resolved','confirmed',$6,1,$7)")
            .bind(lb).bind(group).bind(json!([{"kind":route,"listener_id":"listener"}])).bind(target).bind(edge).bind(forward).bind(run).execute(&db).await.unwrap();
        edges.push(edge);
    }
    sqlx::query("SELECT ci_observe_relation($1,$2,$3,$4,'manual','manual',NULL,NULL,NULL,'{}')")
        .bind(org)
        .bind(def)
        .bind(lb)
        .bind(visible)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO ci_network_members(lb_ci_id,member_key,group_id,group_kind,target_type,target_id,bindings,resolution,status,generation,run_id)
        VALUES($1,'absent','private-group','group','ip','10.42.11.22','[]','target_missing','confirmed',1,$2)").bind(lb).bind(run).execute(&db).await.unwrap();
    let base = format!("/api/v1/orgs/{org}");
    let get = |t, p: String, want| {
        let app = &app;
        async move { call(app, t, Method::GET, &p, want).await }
    };
    let evidence = |id| format!("{base}/cmdb/network/edges/{id}/evidence");
    let detail = |id| format!("{base}/cis/{id}/network-evidence");
    let deps = format!(
        "{base}/cmdb/relationship-overview/dependencies?by=deployment&subject={dep}&hops=1"
    );
    let rev = |id| format!("{base}/cis/{id}/business-impact?hops=1&group=deployment");
    let ok = StatusCode::OK;
    let all = get(&owner, detail(lb), ok).await;
    assert_eq!(all["meta"]["pending"], 1);
    assert_eq!(all["meta"]["coverage"], "partial");
    assert_eq!(
        get(&owner, detail(untested), ok).await["meta"]["coverage"],
        "unknown"
    );
    assert_eq!(
        get(
            &owner,
            format!("{}?per_page=1&page=2", evidence(edges[0])),
            ok
        )
        .await["data"][0]["group_id"],
        "group-b"
    );
    // An LB-only ingress cannot confer ownership of any of its registered targets.
    assert_eq!(get(&owner, deps.clone(), ok).await["data"]["total_cis"], 1);
    assert_eq!(
        get(&owner, format!("{deps}&network_mode=forwarding"), ok).await["data"]["total_cis"],
        1
    );
    assert_eq!(
        get(
            &owner,
            format!("{}&network_mode=forwarding", rev(visible)),
            ok
        )
        .await["meta"]["total"],
        0
    );
    let raw = get(&owner, rev(hidden), ok).await;
    let routed = get(
        &owner,
        format!("{}&network_mode=forwarding", rev(hidden)),
        ok,
    )
    .await;
    assert!(!raw["data"].to_string().contains(&dep.to_string()), "{raw}");
    assert!(
        !routed["data"].to_string().contains(&dep.to_string()),
        "{routed}"
    );
    get(&outside, detail(lb), StatusCode::FORBIDDEN).await;
    get(&limited, evidence(edges[2]), StatusCode::NOT_FOUND).await;
    let public = get(&limited, detail(lb), ok).await;
    assert_eq!(public["meta"]["coverage"], "scoped");
    assert_eq!(public["meta"]["total"], 0);
    assert!(public["meta"].get("pending").is_none());
    for private in ["10.1.2.3", "private", "10.42.11.22", &hidden.to_string()] {
        assert!(!public.to_string().contains(private), "{public}");
    }
    sqlx::query("INSERT INTO ci_network_region_runs(organization_id,account_id,region,run_id,generation,complete,checked_lbs,complete_lbs,checked_at)
        VALUES($1,$2,'east',gen_random_uuid(),1,true,0,0,'2024-01-01 UTC'),($1,$2,'east',$3,2,false,1,0,'2024-01-02 UTC'),($1,$2,'west',gen_random_uuid(),3,true,0,0,'2024-01-02 UTC')")
        .bind(org).bind(acct).bind(run).execute(&db).await.unwrap();
    // Reconciliation also visits an old LB to withdraw its last registrations. It was absent from this listing.
    sqlx::query("INSERT INTO ci_network_lb_scans(organization_id,account_id,lb_ci_id,region,product,generation,run_id,complete,issues)
        VALUES($1,$2,$3,'east','clb',2,$4,true,'[]')")
        .bind(org).bind(acct).bind(untested).bind(run).execute(&db).await.unwrap();
    let account_report = format!("{base}/cloud-accounts/{acct}/network-evidence");
    get(&limited, account_report.clone(), StatusCode::FORBIDDEN).await;
    let summary = get(&owner, account_report.clone(), ok).await;
    let last_complete =
        chrono::DateTime::parse_from_rfc3339(summary["data"][0]["last_complete"].as_str().unwrap())
            .unwrap();
    assert_eq!(last_complete.timestamp(), 1_704_067_200);
    assert_eq!(summary["data"][0]["complete"], 0);
    assert_eq!(summary["data"][0]["backends"], 1);
    assert_eq!(summary["data"][0]["reasons"]["target_missing"], 1);
    assert_eq!(summary["data"][1]["checked"], 0);
    assert_eq!(summary["data"][1]["complete"], 0);
    assert_eq!(summary["data"][1]["region_complete"], true);
    // A second complete observation withdraws the unrelated pending registration. Subsequent
    // missing evidence must come directly from the target deletion or removed canonical edge.
    sqlx::query("UPDATE ci_network_lb_scans SET complete=true WHERE lb_ci_id=$1")
        .bind(lb)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE ci_network_members SET status='withdrawn' WHERE lb_ci_id=$1 AND member_key='absent'").bind(lb).execute(&db).await.unwrap();
    let paths = format!("{base}/cmdb/network/forwarding?by=deployment&subject={dep}");
    let healthy = get(&owner, paths.clone(), ok).await;
    assert_eq!(healthy["meta"]["total"], 1);
    assert!(healthy["data"][0]["target_id"].is_null());
    assert_eq!(healthy["data"][0]["coverage"], "complete");
    sqlx::query("UPDATE cis SET deleted_at=now() WHERE id=$1")
        .bind(visible)
        .execute(&db)
        .await
        .unwrap();
    let deleted = get(&owner, detail(lb), ok).await;
    assert_eq!(deleted["meta"]["resolved"], 1);
    assert_eq!(deleted["meta"]["pending"], 2);
    let deleted_summary = get(&owner, account_report.clone(), ok).await;
    assert_eq!(deleted_summary["data"][0]["backends"], 0);
    assert_eq!(
        deleted_summary["data"][0]["reasons"],
        json!({"target_missing":2})
    );
    let deleted_paths = get(&owner, paths.clone(), ok).await;
    assert!(deleted_paths["data"][0]["target_id"].is_null());
    assert_eq!(deleted_paths["data"][0]["coverage"], "pending");
    assert_eq!(
        get(&owner, format!("{deps}&network_mode=forwarding"), ok).await["data"]["total_cis"],
        1
    );
    get(
        &owner,
        format!("{}&network_mode=forwarding", rev(visible)),
        StatusCode::NOT_FOUND,
    )
    .await;
    for row in deleted["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["group_id"] == "group-a" || r["group_id"] == "group-b")
    {
        assert_eq!(row["resolution"], "target_missing");
        assert!(row["target_ci_id"].is_null() && row["edge_id"].is_null());
        assert_eq!(row["forwarding"], false);
    }
    assert_eq!(get(&limited, detail(lb), ok).await["meta"]["total"], 0);
    get(&owner, evidence(edges[0]), StatusCode::NOT_FOUND).await;
    sqlx::query("UPDATE cis SET deleted_at=NULL WHERE id=$1")
        .bind(visible)
        .execute(&db)
        .await
        .unwrap();
    // A new provider confirmation can recreate an orphaned canonical edge.
    sqlx::query("DELETE FROM ci_instance_associations WHERE id=$1")
        .bind(edges[0])
        .execute(&db)
        .await
        .unwrap();
    let orphan = get(&owner, detail(lb), ok).await;
    assert_eq!(orphan["meta"]["resolved"], 1);
    assert_eq!(orphan["meta"]["pending"], 2);
    let orphan_summary = get(&owner, account_report.clone(), ok).await;
    assert_eq!(orphan_summary["data"][0]["backends"], 0);
    assert_eq!(
        orphan_summary["data"][0]["reasons"],
        json!({"edge_missing":2})
    );
    let orphan_paths = get(&owner, paths.clone(), ok).await;
    assert!(orphan_paths["data"][0]["target_id"].is_null());
    assert_eq!(orphan_paths["data"][0]["coverage"], "pending");
    let scoped_paths = get(&limited, paths.clone(), ok).await;
    assert_eq!(scoped_paths["data"][0]["coverage"], "scoped");
    assert!(scoped_paths["data"][0]["target_id"].is_null());
    assert_eq!(
        get(&owner, format!("{deps}&network_mode=forwarding"), ok).await["data"]["total_cis"],
        1
    );
    assert_eq!(
        get(
            &owner,
            format!("{}&network_mode=forwarding", rev(visible)),
            ok
        )
        .await["meta"]["total"],
        0
    );
    assert!(orphan["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["group_id"] == "group-a"
            && r["resolution"] == "edge_missing"
            && r["forwarding"] == false
            && r["target_ci_id"].is_null()));
    assert_eq!(get(&limited, detail(lb), ok).await["meta"]["total"], 0);
    let replacement: Uuid = sqlx::query_scalar(
        "SELECT ci_observe_relation($1,$2,$3,$4,$5,'lb_backend_inventory',$6,2,NULL,'{}')",
    )
    .bind(org)
    .bind(def)
    .bind(lb)
    .bind(visible)
    .bind(&key)
    .bind(run)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("SELECT ci_observe_relation($1,$2,$3,$4,'manual','manual',NULL,NULL,NULL,'{}')")
        .bind(org)
        .bind(def)
        .bind(lb)
        .bind(visible)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE ci_network_members SET edge_id=$1 WHERE lb_ci_id=$2 AND target_ci_id=$3")
        .bind(replacement)
        .bind(lb)
        .bind(visible)
        .execute(&db)
        .await
        .unwrap();
    edges[0] = replacement;
    let withdraw = format!("{base}/cloud-accounts/{acct}/network-evidence/withdraw");
    call(&app, &owner, Method::POST, &withdraw, StatusCode::CONFLICT).await;
    sqlx::query("UPDATE cloud_accounts SET config='{}' WHERE id=$1")
        .bind(acct)
        .execute(&db)
        .await
        .unwrap();
    call(
        &app,
        &limited,
        Method::POST,
        &withdraw,
        StatusCode::FORBIDDEN,
    )
    .await;
    let counts = call(&app, &owner, Method::POST, &withdraw, ok).await;
    assert_eq!(
        counts["data"],
        json!({"removed_edges":1,"withdrawn_witnesses":2,"withdrawn_members":4})
    );
    let again = call(&app, &owner, Method::POST, &withdraw, ok).await;
    assert_eq!(
        again["data"],
        json!({"removed_edges":0,"withdrawn_witnesses":0,"withdrawn_members":0})
    );
    assert_eq!(
        get(&owner, evidence(edges[0]), ok).await["meta"]["total"],
        0
    );
    assert_eq!(
        get(&owner, detail(lb), ok).await["meta"]["coverage"],
        "unknown"
    );
}
