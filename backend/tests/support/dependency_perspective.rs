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

async fn get(app: &Router, path: &str, token: &str) -> Value {
    let (status, body) = send(app, Method::GET, path, Some(token), None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body
}

async fn deployment(db: &PgPool, org: Uuid, name: &str) -> Uuid {
    sqlx::query_scalar("INSERT INTO services(organization_id,name) VALUES ($1,$2) RETURNING id")
        .bind(org)
        .bind(name)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn ci(db: &PgPool, org: Uuid, kind: &str, name: &str, parent: Option<Uuid>) -> Uuid {
    sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name,cloud_resource_id,parent_ci_id)
        SELECT $1,id,$3,'resource-' || $3,$4 FROM ci_types WHERE organization_id IS NULL AND name=$2 RETURNING id")
        .bind(org).bind(kind).bind(name).bind(parent).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn catalog_perspectives_trace_real_environment_paths_and_filter_after_traversal() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let pre = organization(&app, &token).await;
    let prod = organization(&app, &token).await;
    let (ws, team, product, application, service): (Uuid,Uuid,Uuid,Uuid,Uuid) = sqlx::query_as("
        WITH w AS (INSERT INTO business_workspaces(name) VALUES ($1) RETURNING id),
        t AS (INSERT INTO workspace_teams(workspace_id,name) SELECT id,'Owners' FROM w RETURNING *),
        p AS (INSERT INTO workspace_products(workspace_id,team_id,code,name) SELECT workspace_id,id,'sku','Product' FROM t RETURNING *),
        a AS (INSERT INTO workspace_applications(workspace_id,product_id,code,name) SELECT workspace_id,id,'app','Application' FROM p RETURNING *),
        s AS (INSERT INTO workspace_services(workspace_id,application_id,code,name) SELECT workspace_id,id,'pay','Payments' FROM a RETURNING id)
        SELECT w.id,t.id,p.id,a.id,s.id FROM w,t,p,a,s")
        .bind(pre.to_string()).fetch_one(&db).await.unwrap();
    let first = deployment(&db, pre, "A deploy").await;
    let second = deployment(&db, pre, "B deploy").await;
    let unrelated = deployment(&db, pre, "Unmapped").await;
    let production = deployment(&db, prod, "A deploy").await;
    let base = format!("/api/v1/orgs/{pre}/cmdb/relationship-overview");
    let legacy = format!("{base}/dependencies?by=service&subject={first}");
    assert_eq!(get(&app, &legacy, &token).await["data"]["services"], 1);
    sqlx::query("INSERT INTO workspace_environments VALUES ($1,$3,'pre'),($2,$3,'prod')")
        .bind(pre)
        .bind(prod)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO workspace_service_deployments(deployment_id,workspace_id,organization_id,catalog_service_id)
        VALUES ($1,$4,$5,$7),($2,$4,$5,$7),($3,$4,$6,$7)")
        .bind(first).bind(second).bind(production).bind(ws).bind(pre).bind(prod).bind(service).execute(&db).await.unwrap();
    let empty: Uuid = sqlx::query_scalar("INSERT INTO workspace_services(workspace_id,name) VALUES ($1,'Future service') RETURNING id")
        .bind(ws).fetch_one(&db).await.unwrap();
    let upstream = ci(&db, pre, "k8s_cluster", "Ancestor", None).await;
    let root = ci(&db, pre, "cloud_instance", "Root", Some(upstream)).await;
    let mid = ci(&db, pre, "k8s_pod", "Middle", Some(root)).await;
    let leaf = ci(&db, pre, "k8s_node", "Leaf", Some(mid)).await;
    let peer = ci(&db, pre, "cloud_lb", "Peer", None).await;
    let excluded = ci(&db, pre, "k8s_node", "Other service only", None).await;
    let foreign = ci(&db, prod, "k8s_node", "Production only", Some(root)).await;
    let archived = ci(&db, pre, "k8s_node", "Deleted", Some(root)).await;
    sqlx::query("UPDATE cis SET deleted_at=now() WHERE id=$1")
        .bind(archived)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES
        ($1,$5,'primary'),($2,$5,'primary'),($3,$5,'primary'),($3,$6,'primary'),($1,$7,'bad-scope'),($4,$7,'primary')")
        .bind(first).bind(second).bind(unrelated).bind(production).bind(root).bind(excluded).bind(foreign).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO ci_instance_associations(organization_id,object_association_id,src_ci_id,dst_ci_id)
        SELECT $1,d.id,$2,$3 FROM ci_object_associations d JOIN ci_association_kinds k ON k.id=d.association_kind_id
        JOIN cis s ON s.ci_type_id=d.src_ci_type_id AND s.id=$2 JOIN cis t ON t.ci_type_id=d.dst_ci_type_id AND t.id=$3
        WHERE d.organization_id IS NULL AND k.name='connects_to' AND NOT k.is_directional")
        .bind(pre).bind(root).bind(peer).execute(&db).await.unwrap();

    let deps = format!("{base}/dependencies?by=service&subject={service}");
    for (by, id) in [
        ("service", service),
        ("application", application),
        ("product", product),
        ("team", team),
        ("deployment", first),
    ] {
        let count = if by == "deployment" { 1 } else { 2 };
        let choices = get(&app, &format!("{base}/subjects?by={by}"), &token).await;
        let option = choices["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == json!(id))
            .unwrap();
        assert_eq!(option["deployments"], count);
        let report = get(
            &app,
            &format!("{base}/dependencies?by={by}&subject={id}"),
            &token,
        )
        .await;
        assert_eq!(report["data"]["total_cis"], 4);
        assert_eq!(report["data"]["services"], count);
        assert_eq!(report["data"]["direct"], 1);
        assert_eq!(report["meta"]["total"], 4);
        let bindings: i64 = report["data"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|g| g["channel"] == "service")
            .map(|g| g["count"].as_i64().unwrap())
            .sum();
        assert_eq!(bindings, count);
    }
    let impact = |ci| format!("/api/v1/orgs/{pre}/cis/{ci}/business-impact");
    let reverse = get(&app, &impact(leaf), &token).await;
    assert_eq!(
        reverse["data"]["summary"],
        json!({"services":1,"deployments":3,"unmapped_deployments":1})
    );
    assert_eq!(reverse["meta"]["total"], 2);
    let logical = reverse["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == json!(service))
        .unwrap();
    assert_eq!(logical["min_hops"], 2);
    assert_eq!(logical["deployment_count"], 2);
    assert_eq!(logical["application_id"], json!(application));
    assert_eq!(logical["team_id"], json!(team));
    assert_eq!(logical["witness"]["steps"][2]["target_id"], json!(leaf));
    assert_eq!(logical["witness"]["steps"][1]["source_id"], json!(root));
    let second_page = get(
        &app,
        &format!(
            "{}?group=deployment&service_id={service}&page=2&per_page=1",
            impact(leaf)
        ),
        &token,
    )
    .await;
    assert_eq!(second_page["meta"]["total"], 2);
    assert_eq!(second_page["data"]["items"][0]["id"], json!(second));
    assert_eq!(
        get(&app, &format!("{}?distance=direct", impact(leaf)), &token).await["meta"]["total"],
        0
    );
    assert_eq!(
        get(&app, &format!("{}?hops=0", impact(root)), &token).await["meta"]["total"],
        2
    );
    let up_reverse = get(
        &app,
        &format!("{}?direction=upstream", impact(upstream)),
        &token,
    )
    .await;
    assert_eq!(
        up_reverse["data"]["items"][0]["witness"]["steps"][1]["reversed"],
        true
    );
    assert_eq!(
        get(&app, &format!("{}?hops=1", impact(peer)), &token).await["meta"]["total"],
        2
    );
    assert_eq!(
        send(&app, Method::GET, &impact(foreign), Some(&token), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, Method::GET, &impact(archived), Some(&token), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let inventory = format!("/api/v1/orgs/{pre}/cis?binding=unbound");
    assert_eq!(get(&app, &inventory, &token).await["meta"]["total"], 4);
    let leaf_type: Uuid = sqlx::query_scalar("SELECT ci_type_id FROM cis WHERE id=$1")
        .bind(leaf)
        .fetch_one(&db)
        .await
        .unwrap();
    let filtered =
        format!("{deps}&ci_type_id={leaf_type}&distance=indirect&search=RESOURCE-leaf&per_page=1");
    let response = get(&app, &filtered, &token).await;
    assert_eq!(response["meta"]["total"], 1);
    let item = &response["data"]["items"][0];
    assert_eq!(item["id"], json!(leaf));
    assert_eq!(item["depth"], 2);
    let path = item["path"].as_array().unwrap();
    assert_eq!(path.len(), 3);
    for (step, (from, to)) in path.iter().zip([(first, root), (root, mid), (mid, leaf)]) {
        assert_eq!(step["source_id"], json!(from));
        assert_eq!(step["target_id"], json!(to));
        assert_eq!(step["reversed"], false);
    }
    let past = get(&app, &format!("{filtered}&page=2"), &token).await;
    assert_eq!(past["meta"]["total"], 1);
    assert_eq!(past["data"]["items"], json!([]));
    let zero = get(&app, &format!("{deps}&hops=0"), &token).await;
    assert_eq!(zero["meta"]["total"], 1);
    let up = get(&app, &format!("{deps}&direction=upstream&hops=1"), &token).await;
    let items = up["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let ancestor = items.iter().find(|c| c["id"] == json!(upstream)).unwrap();
    assert_eq!(ancestor["path"][1]["source_id"], json!(upstream));
    assert_eq!(ancestor["path"][1]["reversed"], true);
    assert!(
        !items.iter().find(|c| c["id"] == json!(peer)).unwrap()["path"][1]["directed"]
            .as_bool()
            .unwrap()
    );
    // Add a second shortest route to Leaf and a cycle back to Root.
    sqlx::query("WITH k AS (INSERT INTO ci_association_kinds(organization_id,name,display_name) VALUES ($1,'uses','Uses') RETURNING id),
        endpoints AS (SELECT s.id AS src,t.id AS dst,s.ci_type_id AS st,t.ci_type_id AS dt FROM cis s JOIN cis t
            ON (s.id=$2 AND t.id=$3) OR (s.id=$3 AND t.id=$4)),
        d AS (INSERT INTO ci_object_associations(organization_id,src_ci_type_id,dst_ci_type_id,association_kind_id)
            SELECT $1,e.st,e.dt,k.id FROM endpoints e,k RETURNING *)
        INSERT INTO ci_instance_associations(organization_id,object_association_id,src_ci_id,dst_ci_id)
            SELECT $1,d.id,e.src,e.dst FROM d JOIN endpoints e ON (d.src_ci_type_id,d.dst_ci_type_id)=(e.st,e.dt)")
        .bind(pre).bind(peer).bind(leaf).bind(root).execute(&db).await.unwrap();
    let cycle = get(&app, &format!("{deps}&hops=4"), &token).await;
    assert_eq!(cycle["meta"]["total"], 4);
    let witness = &get(&app, &filtered, &token).await["data"]["items"][0]["path"];
    assert_eq!(witness.as_array().unwrap().len(), 3);
    assert_eq!(witness[1]["target_id"], json!(mid.min(peer)));
    assert_eq!(
        get(&app, &format!("{deps}&direction=both&hops=4"), &token).await["meta"]["total"],
        5
    );
    let no_deploy = get(
        &app,
        &format!("{base}/dependencies?by=service&subject={empty}"),
        &token,
    )
    .await;
    assert_eq!(no_deploy["data"]["services"], 0);
    assert_eq!(no_deploy["meta"]["total"], 0);
    assert_eq!(
        get(
            &app,
            &format!("{base}/dependencies?by=deployment&subject={unrelated}&hops=0"),
            &token
        )
        .await["meta"]["total"],
        2
    );
    let (_, outsider) = identity(&app).await;
    for url in [
        format!("{base}/subjects?by=service"),
        deps.clone(),
        impact(root),
    ] {
        assert_eq!(
            send(&app, Method::GET, &url, Some(&outsider), None).await.0,
            StatusCode::FORBIDDEN
        );
    }
    for url in [
        legacy,
        format!("{base}/dependencies?by=deployment&subject={production}"),
    ] {
        assert_eq!(
            send(&app, Method::GET, &url, Some(&token), None).await.0,
            StatusCode::NOT_FOUND
        );
    }
    for url in [
        format!("{deps}&hops=5"),
        format!("{deps}&direction=unbounded"),
        format!("{base}/subjects?by=other"),
    ] {
        assert!(send(&app, Method::GET, &url, Some(&token), None)
            .await
            .0
            .is_client_error());
    }
    // A direct binding in one deployment ranks its whole service as direct, while its
    // sibling deployment keeps its own two-hop witness. Other matched roots stay deduplicated.
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES ($1,$2,'dependency')")
        .bind(second)
        .bind(leaf)
        .execute(&db)
        .await
        .unwrap();
    let mixed = get(&app, &format!("{}?distance=direct", impact(leaf)), &token).await;
    let service_row = &mixed["data"]["items"][0];
    assert_eq!(mixed["meta"]["total"], 1);
    assert_eq!(service_row["id"], json!(service));
    assert_eq!(service_row["deployment_count"], 2);
    assert_eq!(service_row["witness"]["matched_roots"], 2);
    let details = get(
        &app,
        &format!("{}?group=deployment&service_id={service}", impact(leaf)),
        &token,
    )
    .await;
    let deployments = details["data"]["items"].as_array().unwrap();
    assert_eq!(deployments.len(), 2);
    assert_eq!(deployments[0]["id"], json!(second));
    assert_eq!(deployments[1]["id"], json!(first));
    assert_eq!(deployments[1]["min_hops"], 2);
}

#[tokio::test]
async fn model_field_groups_and_personal_columns_remain_scoped_and_versioned() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let (reader, reader_token) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let other_org = organization(&app, &owner).await;
    super::workspace_environment::reader(&db, org, reader).await;
    let (ty,attr):(Uuid,Uuid)=sqlx::query_as("SELECT t.id,a.id FROM ci_types t JOIN ci_attributes a ON a.ci_type_id=t.id WHERE t.organization_id IS NULL AND a.organization_id IS NULL LIMIT 1")
        .fetch_one(&db).await.unwrap();
    let base = format!("/api/v1/orgs/{org}/ci-types/{ty}");
    let groups = format!("{base}/field-groups");
    let columns = format!("{base}/columns");
    let visibility = format!("/api/v1/orgs/{org}/cmdb/visibility");
    let editor_view = get(&app, &visibility, &owner).await;
    assert!(editor_view["data"].is_string());
    assert_eq!(editor_view["meta"]["can_manage"], true);
    assert_eq!(
        get(&app, &visibility, &reader_token).await["meta"]["can_manage"],
        false
    );
    let group = json!({"id":Uuid::new_v4(),"name":"Runtime","attributes":[attr]});
    let body = json!({"revision":0,"groups":[group]});
    let (status, json) = send(&app, Method::PUT, &groups, Some(&owner), Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["revision"], 1);
    assert_eq!(
        send(&app, Method::PUT, &groups, Some(&owner), Some(body.clone()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(&app, Method::PUT, &groups, Some(&reader_token), Some(body))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&app, &groups, &reader_token).await["data"]["can_edit"],
        false
    );
    let defs = get(&app, &format!("{base}/attributes"), &owner).await;
    assert_eq!(
        defs["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == json!(attr))
            .unwrap()["group_name"],
        "Runtime"
    );
    assert_eq!(
        get(
            &app,
            &format!("/api/v1/orgs/{other_org}/ci-types/{ty}/field-groups"),
            &owner
        )
        .await["data"]["groups"],
        json!([])
    );
    let bad_group = json!({"revision":1,"groups":[{"id":Uuid::new_v4(),"name":"Network","attributes":[Uuid::new_v4()]}]});
    assert!(
        send(&app, Method::PUT, &groups, Some(&owner), Some(bad_group))
            .await
            .0
            .is_client_error()
    );
    assert_eq!(get(&app, &groups, &owner).await["data"]["revision"], 1);
    let column_keys = json!([format!("attr:{attr}"), "region"]);
    let (status, json) = send(
        &app,
        Method::PUT,
        &columns,
        Some(&reader_token),
        Some(json!({"revision":0,"columns":column_keys})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        get(&app, &columns, &reader_token).await["data"]["columns"],
        column_keys
    );
    assert_eq!(
        get(&app, &columns, &owner).await["data"]["columns"],
        json!(["provider", "region", "lifecycle", "tags"])
    );
    let invalid = json!({"revision":1,"columns":["region","region"]});
    assert!(send(
        &app,
        Method::PUT,
        &columns,
        Some(&reader_token),
        Some(invalid)
    )
    .await
    .0
    .is_client_error());
    let stale_columns = json!({"revision":0,"columns":["tags"]});
    assert_eq!(
        send(
            &app,
            Method::PUT,
            &columns,
            Some(&reader_token),
            Some(stale_columns)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            &app,
            Method::PUT,
            &columns,
            Some(&reader_token),
            Some(json!({"revision":1,"columns":[]}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        get(&app, &columns, &reader_token).await["data"]["columns"],
        json!([])
    );
    let (_, outsider) = identity(&app).await;
    assert_eq!(
        send(&app, Method::GET, &groups, Some(&outsider), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    sqlx::query("INSERT INTO cmdb_business_readers(organization_id,user_id) SELECT $1,m.user_id FROM organization_members m JOIN user_roles ur ON m.organization_id=ur.organization_id AND ur.user_id=m.user_id JOIN roles r ON r.id=ur.role_id WHERE m.organization_id=$1 AND r.name='Owner'").bind(org).execute(&db).await.unwrap();
    let restricted = get(&app, &visibility, &owner).await;
    assert_eq!(restricted["meta"]["can_manage"], false);
    assert_ne!(restricted["data"], editor_view["data"]);
    assert_eq!(
        send(&app, Method::GET, &visibility, Some(&outsider), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
}
