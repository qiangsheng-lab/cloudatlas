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

async fn api(
    app: &Router,
    user: &str,
    method: Method,
    url: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Value {
    let (code, v) = send(app, method.clone(), url, Some(user), body).await;
    assert_eq!(code, expected, "{method} {url}: {v}");
    v
}
async fn dep(db: &PgPool, w: Uuid, o: Uuid, s: Uuid, name: &str) -> Uuid {
    let d: Uuid =
        sqlx::query_scalar("INSERT INTO services(organization_id,name) VALUES($1,$2) RETURNING id")
            .bind(o)
            .bind(name)
            .fetch_one(db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_service_deployments(workspace_id,organization_id,catalog_service_id,deployment_id) VALUES($1,$2,$3,$4)")
 .bind(w).bind(o).bind(s).bind(d).execute(db).await.unwrap();
    d
}
async fn ci(db: &PgPool, o: Uuid, a: Uuid, name: &str) -> Uuid {
    sqlx::query_scalar("INSERT INTO cis(organization_id,cloud_account_id,ci_type_id,cloud_resource_id,name) SELECT $1,$2,id,$3,$3 FROM ci_types WHERE is_builtin AND name='cloud_instance' AND organization_id IS NULL RETURNING id")
 .bind(o).bind(a).bind(name).fetch_one(db).await.unwrap()
}
fn find<'a>(r: &'a Value, name: &str) -> &'a Value {
    r["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .unwrap()
}

#[tokio::test]
async fn gateway_paths_require_visible_deployments_and_exact_ingress_bindings() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let (viewer_id, viewer) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments VALUES($1,$2,'pre')")
        .bind(org)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO workspace_directory_members VALUES($1,$2,false)")
        .bind(ws)
        .bind(viewer_id)
        .execute(&db)
        .await
        .unwrap();
    let (product, service): (Uuid, Uuid) = sqlx::query_as(
        "WITH t AS (INSERT INTO workspace_teams(workspace_id,name) VALUES($1,'Platform') RETURNING id),
         p AS (INSERT INTO workspace_products(workspace_id,team_id,code,name)
            SELECT $1,id,'gateway','Gateway' FROM t RETURNING id),
         a AS (INSERT INTO workspace_applications(workspace_id,product_id,code,name)
            SELECT $1,id,'gateway','Gateway' FROM p RETURNING id,product_id),
         s AS (INSERT INTO workspace_services(workspace_id,name,application_id)
            SELECT $1,'Inner gateway',id FROM a RETURNING id)
         SELECT a.product_id,s.id FROM a,s",
    )
    .bind(ws)
    .fetch_one(&db)
    .await
    .unwrap();
    let hk = dep(&db, ws, org, service, "Hong Kong gateway").await;
    let us = dep(&db, ws, org, service, "US gateway").await;
    let mut endpoints = Vec::new();
    for (deployment, label, region) in [(hk, "HK", "cn-hongkong"), (us, "US", "us-west-1")] {
        let mut assets = Vec::new();
        for (model, role) in [("k8s_workload", "workload"), ("cloud_lb", "ingress")] {
            let id: Uuid = sqlx::query_scalar(
                "WITH c AS (
                    INSERT INTO cis(organization_id,ci_type_id,name,cloud_region)
                    SELECT $1,id,$2,$3 FROM ci_types WHERE name=$4 AND is_builtin AND organization_id IS NULL
                    RETURNING id
                ) INSERT INTO service_cis(service_id,ci_id,role) SELECT $5,id,$6 FROM c RETURNING ci_id",
            )
            .bind(org)
            .bind(format!("{label} {model}"))
            .bind(region)
            .bind(model)
            .bind(deployment)
            .bind(role)
            .fetch_one(&db)
            .await
            .unwrap();
            assets.push(id);
        }
        endpoints.push((assets[0], assets[1]));
    }
    let association_model: Uuid = sqlx::query_scalar(
        "WITH kind AS (
            INSERT INTO ci_association_kinds(organization_id,name,display_name,is_directional)
            VALUES($1,'forwards_to','Forwards to',true) RETURNING id
         )
         INSERT INTO ci_object_associations(organization_id,src_ci_type_id,association_kind_id,dst_ci_type_id)
         SELECT $1,w.id,kind.id,w.id FROM kind,ci_types w
         WHERE w.name='k8s_workload' AND w.is_builtin AND w.organization_id IS NULL RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let evidence = "Confirmed in pre-release routing configuration";
    let edge: Uuid = sqlx::query_scalar(
        "INSERT INTO ci_instance_associations(organization_id,src_ci_id,object_association_id,dst_ci_id,meta)
         VALUES($1,$2,$3,$4,$5) RETURNING id",
    )
    .bind(org)
    .bind(endpoints[0].0)
    .bind(association_model)
    .bind(endpoints[1].0)
    .bind(json!({"gateway_route":{
        "source_ingress_id": endpoints[0].1, "target_ingress_id": endpoints[1].1,
        "source_deployment_id": hk, "target_deployment_id": us, "evidence": evidence,
    }}))
    .fetch_one(&db)
    .await
    .unwrap();
    let url = format!("/api/v1/workspaces/{ws}/topology/services/{service}/gateway-paths");
    api(
        &app,
        &viewer,
        Method::GET,
        &url,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    sqlx::query(
        "INSERT INTO workspace_product_readers(workspace_id,product_id,user_id) VALUES($1,$2,$3)",
    )
    .bind(ws)
    .bind(product)
    .bind(viewer_id)
    .execute(&db)
    .await
    .unwrap();
    for token in [&owner, &viewer] {
        let response = api(&app, token, Method::GET, &url, None, StatusCode::OK).await;
        assert_eq!(
            response["data"],
            json!([{
                "id": edge, "environment": 2, "evidence": evidence,
                "source": {"deployment_id":hk,"name":"Hong Kong gateway","region":"cn-hongkong",
                    "ingress":{"id":endpoints[0].1,"name":"HK cloud_lb"}},
                "target": {"deployment_id":us,"name":"US gateway","region":"us-west-1",
                    "ingress":{"id":endpoints[1].1,"name":"US cloud_lb"}},
            }])
        );
    }
    sqlx::query("UPDATE service_cis SET role='dependency' WHERE service_id=$1 AND ci_id=$2")
        .bind(us)
        .bind(endpoints[1].1)
        .execute(&db)
        .await
        .unwrap();
    let response = api(&app, &viewer, Method::GET, &url, None, StatusCode::OK).await;
    assert_eq!(response["data"], json!([]));
    sqlx::query("UPDATE service_cis SET role='ingress' WHERE service_id=$1 AND ci_id=$2")
        .bind(us)
        .bind(endpoints[1].1)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "WITH selected_set AS (
             INSERT INTO cmdb_cluster_instances(id,organization_id,name,product_id,bk_set_env)
             VALUES(gen_random_uuid(),$1,'Production gateway',$2,3) RETURNING id
         ) INSERT INTO cmdb_cluster_slots(organization_id,instance_id,module_key,deployment_id)
         SELECT $1,id,'gateway',$3 FROM selected_set",
    )
    .bind(org)
    .bind(product)
    .bind(us)
    .execute(&db)
    .await
    .unwrap();
    let response = api(&app, &viewer, Method::GET, &url, None, StatusCode::OK).await;
    assert_eq!(response["data"], json!([]));
}

#[tokio::test]
async fn workspace_accounts_product_topology_and_independent_revocation() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (pre_user, pre_owner) = identity(&app).await;
    let (_, prod_owner) = identity(&app).await;
    let (admin, access_admin) = identity(&app).await;
    let (viewer, readonly) = identity(&app).await;
    let (_, outside) = identity(&app).await;
    let pre = organization(&app, &pre_owner).await;
    let prod = organization(&app, &prod_owner).await;
    let ok = StatusCode::OK;
    let forbid = StatusCode::FORBIDDEN;
    let notfound = StatusCode::NOT_FOUND;
    let account_body = |name: &str| json!({"name":name,"provider":"alibaba","credentials":{"access_key_id":"ExampleIdentifierAB12","access_key_secret":"fixture-only-private"}});
    let prod_legacy = format!("/api/v1/orgs/{prod}/cloud-accounts");
    let before = api(
        &app,
        &prod_owner,
        Method::POST,
        &prod_legacy,
        Some(account_body("Production connection")),
        StatusCode::CREATED,
    )
    .await;
    let prod_id: Uuid = before["data"]["id"].as_str().unwrap().parse().unwrap();
    let w: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(pre.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments VALUES($1,$3,'pre'),($2,$3,'prod')")
        .bind(pre)
        .bind(prod)
        .bind(w)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO workspace_directory_members VALUES($1,$2,true),($1,$3,false)")
        .bind(w)
        .bind(admin)
        .bind(viewer)
        .execute(&db)
        .await
        .unwrap();
    let (product,service):(Uuid,Uuid)=sqlx::query_as("WITH t AS(INSERT INTO workspace_teams(workspace_id,name) VALUES($1,'Platform') RETURNING id),
 p AS(INSERT INTO workspace_products(workspace_id,team_id,code,name) SELECT $1,id,'api','API gateway' FROM t RETURNING id),
 a AS(INSERT INTO workspace_applications(workspace_id,product_id,code,name) SELECT $1,id,'g','gateway' FROM p RETURNING id,product_id),
 s AS(INSERT INTO workspace_services(workspace_id,name,application_id) SELECT $1,'one-logical-service',id FROM a RETURNING id) SELECT a.product_id,s.id FROM a,s")
 .bind(w).fetch_one(&db).await.unwrap();
    let dp = dep(&db, w, pre, service, "HK pilot").await;
    let dl = dep(&db, w, prod, service, "Production deployment").await;
    let b = format!("/api/v1/workspaces/{w}");
    let accounts = format!("{b}/cloud-accounts");
    let topology = format!("{b}/topology");
    let p = api(
        &app,
        &pre_owner,
        Method::POST,
        &format!("/api/v1/orgs/{pre}/cloud-accounts"),
        Some(account_body("Pre connection")),
        StatusCode::CREATED,
    )
    .await;
    let pre_id: Uuid = p["data"]["id"].as_str().unwrap().parse().unwrap();
    let grants = |kind: &str, id: Uuid, who: Uuid| format!("{b}/read-grants/{kind}/{id}/{who}");
    api(&app, &outside, Method::GET, &accounts, None, notfound).await;
    api(
        &app,
        &pre_owner,
        Method::PUT,
        &grants("account", prod_id, pre_user),
        Some(json!({})),
        forbid,
    )
    .await;
    assert_eq!(
        api(&app, &readonly, Method::GET, &accounts, None, ok).await["meta"]["total"],
        0
    );
    assert_eq!(
        api(&app, &pre_owner, Method::GET, &accounts, None, ok).await["meta"]["total"],
        1
    );
    assert_eq!(
        api(&app, &access_admin, Method::GET, &accounts, None, ok).await["data"],
        json!([])
    );
    for (kind, id, who) in [
        ("account", prod_id, pre_user),
        ("account", prod_id, viewer),
        ("account", pre_id, viewer),
        ("product", product, viewer),
    ] {
        assert_eq!(
            api(
                &app,
                &access_admin,
                Method::PUT,
                &grants(kind, id, who),
                Some(json!({})),
                ok
            )
            .await["data"]["changed"],
            true
        );
        assert_eq!(
            api(
                &app,
                &access_admin,
                Method::PUT,
                &grants(kind, id, who),
                Some(json!({})),
                ok
            )
            .await["data"]["changed"],
            false
        );
    }
    let list = api(&app, &pre_owner, Method::GET, &accounts, None, ok).await;
    assert_eq!(list["meta"]["total"], 2);
    let summary = find(&list, "Production connection");
    assert_eq!(summary["can_manage"], false);
    assert_eq!(summary["access_key_tail"], "AB12");
    assert_eq!(summary["credential_status"], "configured");
    assert!(
        !summary.to_string().contains("fixture-only")
            && !summary.to_string().contains("ExampleIdentifier")
    );
    assert!(summary["resource_count"].is_number());
    assert!(summary.get("config").is_none());
    for (method, path, body) in [
        (Method::GET, format!("{accounts}/{prod_id}"), None),
        (
            Method::PUT,
            format!("{accounts}/{prod_id}"),
            Some(json!({"credentials":"__CLEAR__"})),
        ),
        (Method::GET, format!("/api/v1/orgs/{prod}/expenses"), None),
    ] {
        api(&app, &pre_owner, method, &path, body, forbid).await;
    }
    let native = api(
        &app,
        &pre_owner,
        Method::POST,
        &accounts,
        Some(account_body("Neutral connection")),
        StatusCode::CREATED,
    )
    .await;
    let id: Uuid = native["data"]["id"].as_str().unwrap().parse().unwrap();
    let neutral: Uuid = native["data"]["organization_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(neutral != prod && neutral != pre);
    api(
        &app,
        &pre_owner,
        Method::PUT,
        &format!("{accounts}/{id}"),
        Some(json!({"name":"should roll back","credentials":{"access_key_id":"bad"}})),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(
        api(
            &app,
            &pre_owner,
            Method::GET,
            &format!("{accounts}/{id}"),
            None,
            ok
        )
        .await["data"]["name"],
        "Neutral connection"
    );
    api(&app,&pre_owner,Method::PUT,&format!("{accounts}/{id}"),Some(json!({"credentials":{"access_key_id":"SecondKeyCD34","access_key_secret":"alternate-fixture"}})),ok).await;
    assert_eq!(
        find(
            &api(&app, &pre_owner, Method::GET, &accounts, None, ok).await,
            "Neutral connection"
        )["access_key_tail"],
        "CD34"
    );
    let c1 = ci(&db, pre, pre_id, "asset-a").await;
    let c2 = ci(&db, neutral, id, "asset-b").await;
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'component')")
        .bind(dp)
        .bind(c1)
        .execute(&db)
        .await
        .unwrap();
    let deploy = format!("{topology}/deployments/{dp}");
    api(
        &app,
        &readonly,
        Method::PUT,
        &format!("{deploy}/assets/{c2}"),
        Some(json!({})),
        forbid,
    )
    .await;
    api(
        &app,
        &pre_owner,
        Method::PUT,
        &format!("{deploy}/assets/{c2}"),
        Some(json!({})),
        ok,
    )
    .await;
    let get_tree = api(&app, &readonly, Method::GET, &topology, None, ok).await;
    assert_eq!(get_tree["data"]["services"].as_array().unwrap().len(), 1);
    assert_eq!(get_tree["data"]["deployments"].as_array().unwrap().len(), 2);
    api(
        &app,
        &readonly,
        Method::GET,
        &format!("{topology}/deployments/{dl}"),
        None,
        ok,
    )
    .await;
    api(
        &app,
        &pre_owner,
        Method::PUT,
        &format!("{deploy}/set"),
        Some(json!({"name":"HK","module_key":"gateway","bk_set_env":2})),
        ok,
    )
    .await;
    let prod_dep = format!("{topology}/deployments/{dl}");
    api(
        &app,
        &prod_owner,
        Method::PUT,
        &format!("{prod_dep}/set"),
        Some(json!({"name":"Live","module_key":"gateway","bk_set_env":3})),
        ok,
    )
    .await;
    let snapshot = api(&app, &readonly, Method::GET, &topology, None, ok).await;
    let envs: Vec<_> = snapshot["data"]["deployments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["bk_set_env"].as_i64())
        .collect();
    assert!(envs.contains(&Some(2)) && envs.contains(&Some(3)));
    let deps = api(
        &app,
        &readonly,
        Method::GET,
        &format!("{deploy}/dependencies"),
        None,
        ok,
    )
    .await;
    assert_eq!(deps["meta"]["total"], 2);
    assert_eq!(find(&deps, "asset-a")["source_account"], "Pre connection");
    assert!(find(&deps, "asset-b")["source_account"].is_null());
    api(
        &app,
        &readonly,
        Method::PUT,
        &format!("/api/v1/orgs/{prod}/services/{dl}/ingress"),
        Some(json!({})),
        forbid,
    )
    .await;
    // The directory is built from real CI permissions and business bindings, not the username's previously selected organization.
    let c3 = ci(&db, prod, prod_id, "production-bound").await;
    let private_ci = ci(&db, prod, prod_id, "production-private").await;
    let observed = ci(&db, prod, prod_id, "collected-current").await;
    let legacy = ci(&db, prod, prod_id, "collected-legacy").await;
    let hidden = ci(&db, neutral, id, "collected-hidden").await;
    sqlx::query(
        "UPDATE cis SET discovered_at=now(),cloud_region='cn-hongkong' WHERE id IN ($1,$2)",
    )
    .bind(observed)
    .bind(hidden)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO resources(organization_id,cloud_account_id,cloud_resource_id,ci_id) VALUES($1,$2,'collected-legacy',$3)")
        .bind(prod).bind(prod_id).bind(legacy).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'component')")
        .bind(dl)
        .bind(c3)
        .execute(&db)
        .await
        .unwrap();
    let directory_context = api(
        &app,
        &readonly,
        Method::GET,
        "/api/v1/workspaces/context",
        None,
        ok,
    )
    .await;
    assert_eq!(directory_context["data"]["organizations"], json!([]));
    let local_context = api(
        &app,
        &pre_owner,
        Method::GET,
        "/api/v1/workspaces/context",
        None,
        ok,
    )
    .await;
    assert!(!local_context["data"]["organizations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["workspace"].get("environment").is_some()));
    // Neutral storage now participates in business topology without assigning an environment to the account.
    let neutral_label:Option<String>=sqlx::query_scalar("SELECT legacy_environment FROM workspace_organizations WHERE organization_id=$1 AND workspace_id=$2")
        .bind(neutral).bind(w).fetch_one(&db).await.unwrap();
    assert!(neutral_label.is_none());
    let neutral_deployment = dep(&db, w, neutral, service, "Unclassified deployment").await;
    sqlx::query("SELECT workspace_assign_set($1,$2,$3,'Third Set',1::smallint,'main',NULL)")
        .bind(neutral)
        .bind(product)
        .bind(neutral_deployment)
        .execute(&db)
        .await
        .unwrap();
    let actual:(Option<i16>,Option<Uuid>)=sqlx::query_as("SELECT i.bk_set_env,i.product_id FROM cmdb_cluster_slots s JOIN cmdb_cluster_instances i ON i.id=s.instance_id WHERE s.deployment_id=$1").bind(neutral_deployment).fetch_one(&db).await.unwrap();
    assert_eq!(actual, (Some(1), Some(product)));
    let list = format!("{b}/inventory");
    let all = api(&app, &readonly, Method::GET, &list, None, ok).await;
    assert_eq!(all["meta"]["total"], 5);
    assert!(find(&all, "asset-b")["account_name"].is_null());
    assert!(find(&all, "production-bound")["local_org"].is_null());
    assert!(!all.to_string().contains("production-private"));
    assert!(!all.to_string().contains("collected-hidden"));
    let filtered = format!("{list}?cloud_account_id={prod_id}&q=collected&per_page=1");
    let first = api(&app, &readonly, Method::GET, &filtered, None, ok).await;
    assert_eq!(first["meta"]["total"], 2);
    assert_eq!(first["meta"]["total_pages"], 2);
    let row = &first["data"][0];
    assert_eq!(row["id"], observed.to_string());
    assert_eq!(row["account_id"], prod_id.to_string());
    assert_eq!(row["region"], "cn-hongkong");
    assert!(row["local_org"].is_null());
    let second = api(
        &app,
        &readonly,
        Method::GET,
        &format!("{filtered}&page=2"),
        None,
        ok,
    )
    .await;
    assert_eq!(second["data"][0]["id"], legacy.to_string());
    let search_collected = format!("{b}/search?q=collected");
    let hits = api(&app, &readonly, Method::GET, &search_collected, None, ok).await;
    assert_eq!(hits["data"]["cis"].as_array().unwrap().len(), 2);
    for (env, n) in [(1, 0), (2, 2), (3, 1)] {
        let url = format!("{list}?product_id={product}&service_id={service}&bk_set_env={env}");
        assert_eq!(
            api(&app, &readonly, Method::GET, &url, None, ok).await["meta"]["total"],
            n
        );
    }
    api(
        &app,
        &readonly,
        Method::GET,
        &format!("{list}?bk_set_env=4"),
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let graph = format!("{b}/relationships");
    let recorded = api(&app, &readonly, Method::GET, &graph, None, ok).await;
    assert_eq!(recorded["data"]["services"], 1);
    let group = recorded["data"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["relation"] == "component")
        .unwrap();
    let target = group["target"].as_str().unwrap();
    let pairs=api(&app,&readonly,Method::GET,&format!("{graph}/instances?channel=service&source=services&target={target}&relation=component&bk_set_env=3"),None,ok).await;
    assert_eq!(pairs["meta"]["total"], 1);
    assert_eq!(pairs["data"][0]["target_name"], "production-bound");
    let denied_focus = api(
        &app,
        &readonly,
        Method::GET,
        &format!("{graph}?focus_ci={private_ci}"),
        None,
        ok,
    )
    .await;
    assert_eq!(denied_focus["data"]["nodes"], json!([]));
    assert_eq!(
        api(
            &app,
            &readonly,
            Method::GET,
            &format!("{b}/search?q=production-private"),
            None,
            ok
        )
        .await["data"]["cis"],
        json!([])
    );
    assert_eq!(
        api(
            &app,
            &readonly,
            Method::GET,
            &format!("{b}/management-scopes"),
            None,
            ok
        )
        .await["data"],
        json!([])
    );
    let (dual_user, dual_token) = identity(&app).await;
    for org in [pre, prod] {
        super::workspace_environment::reader(&db, org, dual_user).await;
    }
    let dual = api(&app, &dual_token, Method::GET, &list, None, ok).await;
    assert_eq!(find(&dual, "asset-a")["local_org"], pre.to_string());
    assert_eq!(
        find(&dual, "production-private")["local_org"],
        prod.to_string()
    );
    assert_eq!(
        api(
            &app,
            &dual_token,
            Method::GET,
            &format!("{b}/management-scopes"),
            None,
            ok
        )
        .await["data"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let rev = api(
        &app,
        &readonly,
        Method::GET,
        &format!("{b}/visibility"),
        None,
        ok,
    )
    .await;
    api(
        &app,
        &access_admin,
        Method::DELETE,
        &grants("account", prod_id, viewer),
        None,
        ok,
    )
    .await;
    assert_ne!(
        rev["data"]["revision"],
        api(
            &app,
            &readonly,
            Method::GET,
            &format!("{b}/visibility"),
            None,
            ok
        )
        .await["data"]["revision"]
    );
    let left = api(&app, &readonly, Method::GET, &accounts, None, ok).await;
    assert_eq!(left["meta"]["total"], 1);
    assert_eq!(left["data"][0]["name"], "Pre connection");
    assert_eq!(
        api(&app, &readonly, Method::GET, &filtered, None, ok).await["meta"]["total"],
        0
    );
    assert_eq!(
        api(&app, &readonly, Method::GET, &search_collected, None, ok).await["data"]["cis"],
        json!([])
    );
    api(&app, &readonly, Method::GET, &prod_dep, None, ok).await;
    api(
        &app,
        &access_admin,
        Method::DELETE,
        &grants("product", product, viewer),
        None,
        ok,
    )
    .await;
    api(&app, &readonly, Method::GET, &prod_dep, None, notfound).await;
    assert_eq!(
        api(&app, &readonly, Method::GET, &list, None, ok).await["meta"]["total"],
        0
    );
    assert_eq!(
        api(&app, &readonly, Method::GET, &graph, None, ok).await["data"]["groups"],
        json!([])
    );

    assert_eq!(
        api(&app, &readonly, Method::GET, &topology, None, ok).await["data"]["deployments"],
        json!([])
    );
    assert_eq!(
        api(&app, &readonly, Method::GET, &accounts, None, ok).await["meta"]["total"],
        1
    );
    api(
        &app,
        &pre_owner,
        Method::PUT,
        &format!("{accounts}/{id}"),
        Some(json!({"credentials":"__CLEAR__"})),
        ok,
    )
    .await;
    let empty = api(&app, &pre_owner, Method::GET, &accounts, None, ok).await;
    assert_eq!(
        find(&empty, "Neutral connection")["credential_status"],
        "empty"
    );
    assert!(find(&empty, "Neutral connection")["access_key_tail"].is_null());
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workspace_access_audit WHERE workspace_id=$1 AND action='grant'",
    )
    .bind(w)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(n, 4);
}

#[tokio::test]
async fn discovery_snapshots_selected_pool_and_legacy_directory_grants_can_be_revoked() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let (view, viewer) = identity(&app).await;
    let (admin, grantor) = identity(&app).await;
    let org = organization(&app, &owner).await;
    super::workspace_environment::reader(&db, org, view).await;
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments VALUES($1,$2,'pre')")
        .bind(org)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO workspace_directory_members VALUES($1,$2,true)")
        .bind(ws)
        .bind(admin)
        .execute(&db)
        .await
        .unwrap();
    let old = format!("/api/v1/orgs/{org}/cloud-accounts");
    let base = format!("/api/v1/workspaces/{ws}/cloud-accounts");
    let row = api(
        &app,
        &owner,
        Method::POST,
        &old,
        Some(json!({"name":"Imported entitlement","provider":"mock","credentials":{}})),
        StatusCode::CREATED,
    )
    .await;
    let id = row["data"]["id"].as_str().unwrap();
    let (ok, no) = (StatusCode::OK, StatusCode::FORBIDDEN);
    assert_eq!(
        api(&app, &viewer, Method::GET, &old, None, ok).await["meta"]["total"],
        1
    );
    api(
        &app,
        &grantor,
        Method::DELETE,
        &format!("/api/v1/workspaces/{ws}/read-grants/account/{id}/{view}"),
        None,
        ok,
    )
    .await;
    assert_eq!(
        api(&app, &viewer, Method::GET, &base, None, ok).await["meta"]["total"],
        0
    );
    assert_eq!(
        api(&app, &viewer, Method::GET, &old, None, ok).await["meta"]["total"],
        0
    );
    api(
        &app,
        &viewer,
        Method::GET,
        &format!("{old}/{id}"),
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    api(
        &app,
        &viewer,
        Method::PUT,
        &format!("{base}/{id}/discovery-profile"),
        Some(json!({"regions":[]})),
        StatusCode::NOT_FOUND,
    )
    .await;
    api(
        &app,
        &viewer,
        Method::POST,
        &base,
        Some(json!({"name":"denied","provider":"mock"})),
        no,
    )
    .await;
    let profile = format!("{base}/{id}/discovery-profile");
    let configured = api(
        &app,
        &owner,
        Method::PUT,
        &profile,
        Some(json!({"regions":[],"new_directory":"QA discovered inventory"})),
        ok,
    )
    .await;
    let dir = configured["data"]["directory_id"].as_str().unwrap();
    let shared_pool = configured["data"]["pool_id"].as_str().unwrap();
    // A second storage partition can send discoveries to the same workspace pool.
    let (_, second_owner) = identity(&app).await;
    let second_org = organization(&app, &second_owner).await;
    sqlx::query("INSERT INTO workspace_environments VALUES($1,$2,'prod')")
        .bind(second_org)
        .bind(ws)
        .execute(&db)
        .await
        .unwrap();
    let second = api(
        &app,
        &second_owner,
        Method::POST,
        &format!("/api/v1/orgs/{second_org}/cloud-accounts"),
        Some(json!({"name":"Second connection","provider":"mock","credentials":{}})),
        StatusCode::CREATED,
    )
    .await;
    let other_profile = format!(
        "{base}/{}/discovery-profile",
        second["data"]["id"].as_str().unwrap()
    );
    let choices = api(&app, &second_owner, Method::GET, &other_profile, None, ok).await;
    assert!(choices["data"]["pools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == shared_pool));
    let other = api(
        &app,
        &second_owner,
        Method::PUT,
        &other_profile,
        Some(json!({"regions":[],"pool_id":shared_pool})),
        ok,
    )
    .await;
    assert_eq!(other["data"]["pool_id"], shared_pool);
    assert_ne!(other["data"]["directory_id"], dir);
    let outside:Uuid=sqlx::query_scalar("WITH w AS (INSERT INTO business_workspaces(name) VALUES($1) RETURNING id) INSERT INTO workspace_resource_pools(workspace_id,name) SELECT id,'Private' FROM w RETURNING id")
        .bind(Uuid::new_v4().to_string()).fetch_one(&db).await.unwrap();
    api(
        &app,
        &second_owner,
        Method::PUT,
        &other_profile,
        Some(json!({"regions":[],"pool_id":outside})),
        StatusCode::NOT_FOUND,
    )
    .await;
    let run = api(
        &app,
        &owner,
        Method::POST,
        &format!("{base}/{id}/sync"),
        Some(json!({})),
        StatusCode::ACCEPTED,
    )
    .await;
    assert_eq!(run["data"]["params"]["resource_pool_id"], dir);
    assert_eq!(run["data"]["params"]["workspace_pool_id"], shared_pool);
    // Changing the next discovery target cannot change placement for the running job.
    api(
        &app,
        &owner,
        Method::PUT,
        &profile,
        Some(json!({"regions":[]})),
        ok,
    )
    .await;
    let job: Uuid = run["data"]["id"].as_str().unwrap().parse().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(45), async {
        loop {
            let status: String =
                sqlx::query_scalar("SELECT status::text FROM sync_jobs WHERE id=$1")
                    .bind(job)
                    .fetch_one(&db)
                    .await
                    .unwrap();
            if !matches!(status.as_str(), "pending" | "running") {
                assert!(
                    matches!(status.as_str(), "succeeded" | "partial"),
                    "{status}"
                );
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(70)).await;
        }
    })
    .await
    .unwrap();
    let pool: Uuid = dir.parse().unwrap();
    let (hosts,other):(i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM cmdb_host_placements WHERE directory_id=$1),(SELECT count(*) FROM workspace_ci_pool_entries WHERE directory_id=$1)").bind(pool).fetch_one(&db).await.unwrap();
    assert!(hosts > 0 && other > 0, "hosts={hosts} other={other}");
}

#[tokio::test]
async fn workspace_collection_uses_account_visibility_and_preserves_local_maintenance_rights() {
    let Some((_, db)) = setup().await else { return };
    let mut cfg = super::config::Config::from_env().unwrap();
    cfg.cloud_mock_enabled = true;
    let app = super::routes::build_router(super::state::AppState::new(db.clone(), cfg));
    let (viewer, reader) = identity(&app).await;
    let (_, owner_a) = identity(&app).await;
    let (_, owner_b) = identity(&app).await;
    let pre = organization(&app, &owner_a).await;
    let prod = organization(&app, &owner_b).await;
    sqlx::query("UPDATE organizations SET settings=jsonb_build_object('currency','CNY'::text) WHERE id IN ($1,$2)").bind(pre).bind(prod).execute(&db).await.unwrap();
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(pre.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO workspace_organizations(organization_id,workspace_id) VALUES($1,$3),($2,$3)",
    )
    .bind(pre)
    .bind(prod)
    .bind(ws)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO workspace_directory_members VALUES($1,$2,false)")
        .bind(ws)
        .bind(viewer)
        .execute(&db)
        .await
        .unwrap();
    let path = format!("/api/v1/workspaces/{ws}");
    let history = format!("{path}/billing/history");
    let activity = format!("{path}/collection-jobs");
    let import = format!("{path}/billing/import");
    let ok = StatusCode::OK;
    let forbid = StatusCode::FORBIDDEN;
    let mut visible = vec![];
    for (org, owner, name, grant) in [
        (pre, &owner_a, "Aliyun pre", true),
        (prod, &owner_b, "Aliyun prod", true),
        (prod, &owner_b, "Hidden", false),
    ] {
        let created=api(&app,owner,Method::POST,&format!("/api/v1/orgs/{org}/cloud-accounts"),
            Some(json!({"name":name,"provider":"alibaba","credentials":{"access_key_id":"isolated-example-AB12","access_key_secret":"isolated-test-only"}})),StatusCode::CREATED).await;
        let id: Uuid = created["data"]["id"].as_str().unwrap().parse().unwrap();
        if grant {
            sqlx::query("SELECT workspace_set_reader($1,NULL,'account',$2,$3,true)")
                .bind(ws)
                .bind(id)
                .bind(viewer)
                .execute(&db)
                .await
                .unwrap();
            visible.push(id);
        } else {
            for action in ["test", "sync"] {
                api(
                    &app,
                    &reader,
                    Method::POST,
                    &format!("{path}/cloud-accounts/{id}/{action}"),
                    Some(json!({})),
                    StatusCode::NOT_FOUND,
                )
                .await;
            }
            api(
                &app,
                &reader,
                Method::POST,
                &import,
                Some(json!({"cloud_account_id":id})),
                StatusCode::NOT_FOUND,
            )
            .await;
        }
    }
    let mut submitted = vec![];
    for id in &visible {
        let account = format!("{path}/cloud-accounts/{id}");
        let connection = api(
            &app,
            &reader,
            Method::POST,
            &format!("{account}/test"),
            None,
            ok,
        )
        .await;
        assert_eq!(connection["data"]["success"], true);
        let discovery = api(
            &app,
            &reader,
            Method::POST,
            &format!("{account}/sync"),
            None,
            StatusCode::ACCEPTED,
        )
        .await;
        submitted.push((
            discovery["data"]["id"].as_str().unwrap().to_owned(),
            *id,
            "discovery",
        ));
        let payload = Some(json!({"cloud_account_id":id,"days":2}));
        let (a, b) = tokio::join!(
            send(&app, Method::POST, &import, Some(&reader), payload.clone()),
            send(&app, Method::POST, &import, Some(&reader), payload)
        );
        let (accepted, conflict) = if a.0 == StatusCode::ACCEPTED {
            (a, b)
        } else {
            (b, a)
        };
        assert_eq!(accepted.0, StatusCode::ACCEPTED);
        assert_eq!(conflict.0, StatusCode::CONFLICT);
        let run = accepted.1["data"]["id"].as_str().unwrap().to_owned();
        submitted.push((run, *id, "billing_import"));
        for (method, url, body) in [
            (
                Method::PUT,
                account.clone(),
                json!({"credentials":"__CLEAR__"}),
            ),
            (Method::DELETE, account.clone(), json!({})),
            (
                Method::PUT,
                format!("{account}/discovery-profile"),
                json!({"regions":[]}),
            ),
        ] {
            api(&app, &reader, method, &url, Some(body), forbid).await;
        }
    }
    for (job, id, kind) in &submitted {
        let detail = format!("{activity}/{job}");
        tokio::time::timeout(std::time::Duration::from_secs(45), async {
            loop {
                let data = api(&app, &reader, Method::GET, &detail, None, ok).await["data"].clone();
                assert_eq!(data["cloud_account_id"], id.to_string());
                if !matches!(data["status"].as_str(), Some("pending" | "running")) {
                    assert!(
                        matches!(data["status"].as_str(), Some("succeeded" | "partial")),
                        "{}",
                        data["status"]
                    );
                    if *kind == "billing_import" {
                        assert_eq!(data["result"]["days_imported"], 2);
                        assert!(data["result"]["raw_rows_inserted"].as_u64().unwrap() > 0);
                    }
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(75)).await;
            }
        })
        .await
        .unwrap();
    }
    for id in &visible {
        let url = format!("{path}/inventory?cloud_account_id={id}");
        let inventory = api(&app, &reader, Method::GET, &url, None, ok).await;
        assert!(inventory["meta"]["total"].as_u64().unwrap() > 0);
        assert!(inventory["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|ci| ci["account_id"] == id.to_string() && ci["local_org"].is_null()));
    }
    let rows = api(&app, &reader, Method::GET, &history, None, ok).await;
    assert_eq!(rows["meta"]["total"], 2);
    assert!(rows["data"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["raw_rows"].as_u64().unwrap() > 0 && a["expense_rows"].as_u64().unwrap() > 0));
    assert_eq!(
        api(
            &app,
            &reader,
            Method::GET,
            &format!("{activity}?kind=billing_import"),
            None,
            ok
        )
        .await["meta"]["total"],
        2
    );
    let cancelled: Uuid = sqlx::query_scalar(
        "INSERT INTO sync_jobs(organization_id,cloud_account_id,job_kind,status,triggered_by,params,result) VALUES($1,$2,'billing_import','pending','scheduler',$3,$4) RETURNING id",
    )
    .bind(prod)
    .bind(visible[1])
    .bind(json!({"opaque":"fixture-secret-value"}))
    .bind(json!({"opaque":"fixture-secret-value", "oss_split_days":2, "oss_split_rows":11, "oss_split_incomplete":true}))
    .fetch_one(&db)
    .await
    .unwrap();
    let job = format!("{activity}/{cancelled}");
    let masked = api(&app, &reader, Method::GET, &job, None, ok).await;
    assert_eq!(masked["data"]["can_cancel"], false);
    assert_eq!(
        masked["data"]["result"],
        json!({"oss_split_days": 2, "oss_split_rows": 11, "oss_split_incomplete": true})
    );
    assert!(!masked.to_string().contains("fixture-secret-value"));
    api(
        &app,
        &reader,
        Method::POST,
        &format!("{job}/cancel"),
        None,
        forbid,
    )
    .await;
    api(
        &app,
        &owner_b,
        Method::POST,
        &format!("{job}/cancel"),
        None,
        ok,
    )
    .await;
    api(
        &app,
        &reader,
        Method::GET,
        &format!("/api/v1/orgs/{prod}/expenses"),
        None,
        forbid,
    )
    .await;
    sqlx::query("SELECT workspace_set_reader($1,NULL,'account',$2,$3,false)")
        .bind(ws)
        .bind(visible[1])
        .bind(viewer)
        .execute(&db)
        .await
        .unwrap();
    api(
        &app,
        &reader,
        Method::GET,
        &job,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    api(
        &app,
        &reader,
        Method::POST,
        &import,
        Some(json!({"cloud_account_id":visible[1],"days":1})),
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(
        api(&app, &reader, Method::GET, &history, None, ok).await["meta"]["total"],
        1
    );
    assert_eq!(
        api(
            &app,
            &reader,
            Method::GET,
            &format!("{activity}?kind=billing_import"),
            None,
            ok
        )
        .await["meta"]["total"],
        1
    );
}
