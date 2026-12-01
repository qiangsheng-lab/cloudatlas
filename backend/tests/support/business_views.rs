//! Exercise business-reader grants through the production application router and PostgreSQL projections.
use super::{
    send, setup,
    workspace_environment::{identity, organization, reader},
};
use axum::{
    http::{Method, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

async fn request(
    app: &Router,
    t: &str,
    method: Method,
    url: &str,
    input: Option<Value>,
    want: StatusCode,
) -> Value {
    let (status, v) = send(app, method, url, Some(t), input).await;
    assert_eq!(status, want, "{url}: {v}");
    v
}
async fn get(app: &Router, t: &str, url: &str) -> Value {
    request(app, t, Method::GET, url, None, StatusCode::OK).await
}
fn has(response: &Value, field: &str, value: Uuid) -> bool {
    response["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r[field] == json!(value))
}
#[derive(Clone, Copy)]
struct Business {
    team: Uuid,
    product: Uuid,
    app: Uuid,
    service: Uuid,
    deploy: Uuid,
}
async fn business(db: &PgPool, org: Uuid, ws: Uuid, name: &str) -> Business {
    let (team,product,app,service,deploy)=sqlx::query_as("
  WITH t AS (INSERT INTO workspace_teams(workspace_id,name) VALUES($1,$3) RETURNING *),
  p AS (INSERT INTO workspace_products(workspace_id,team_id,code,name) SELECT $1,id,$3,$3 FROM t RETURNING *),
  a AS (INSERT INTO workspace_applications(workspace_id,product_id,code,name) SELECT $1,id,$3,$3 FROM p RETURNING *),
  s AS (INSERT INTO workspace_services(workspace_id,application_id,name) SELECT $1,id,$3 FROM a RETURNING *),
  d AS (INSERT INTO services(organization_id,name) VALUES($2,$3) RETURNING id),
  m AS (INSERT INTO workspace_service_deployments(workspace_id,organization_id,catalog_service_id,deployment_id) SELECT $1,$2,s.id,d.id FROM s,d)
  SELECT t.id,p.id,a.id,s.id,d.id FROM t,p,a,s,d").bind(ws).bind(org).bind(name).fetch_one(db).await.unwrap();
    Business {
        team,
        product,
        app,
        service,
        deploy,
    }
}
async fn ci(db: &PgPool, org: Uuid, account: Uuid, name: &str, parent: Option<Uuid>) -> Uuid {
    sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,cloud_account_id,name,cloud_resource_id,parent_ci_id)
 SELECT $1,t.id,$2,$3,$3,$4 FROM ci_types t WHERE t.organization_id IS NULL AND t.name='cloud_instance' RETURNING id")
 .bind(org).bind(account).bind(name).bind(parent).fetch_one(db).await.unwrap()
}
async fn view(
    app: &Router,
    t: &str,
    url: &str,
    name: &str,
    shared: bool,
    by: &str,
    id: Uuid,
    expected: StatusCode,
) -> Value {
    request(
        app,
        t,
        Method::POST,
        url,
        Some(json!({"name":name,"shared":shared,"params":{"by":by,"subject":id}})),
        expected,
    )
    .await
}

#[tokio::test]
async fn business_views_scope_read_paths_writes_revocation_and_connection_reuse() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (owner_id, owner) = identity(&app).await;
    let (user, limited) = identity(&app).await;
    let (nonmember, outsider) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let other = organization(&app, &owner).await;
    reader(&db, org, user).await;
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre'),($3,$2,'prod')").bind(org).bind(ws).bind(other).execute(&db).await.unwrap();
    let a = business(&db, org, ws, "Visible department").await;
    let b = business(&db, org, ws, "Hidden department").await;
    let acct:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,provider,name,credentials_enc) VALUES($1,'mock','qa','fixture') RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    let ar = ci(&db, org, acct, "fixture-visible", None).await;
    let br = ci(&db, org, acct, "fixture-secret-root", Some(ar)).await;
    let ch = ci(&db, org, acct, "fixture-child", Some(ar)).await;
    let sh = ci(&db, org, acct, "fixture-shared", Some(br)).await;
    let blocked = ci(&db, org, acct, "fixture-secret-beyond", Some(br)).await;
    for (d, id) in [
        (a.deploy, ar),
        (b.deploy, br),
        (a.deploy, sh),
        (b.deploy, sh),
    ] {
        sqlx::query("INSERT INTO service_cis(service_id,ci_id) VALUES($1,$2)")
            .bind(d)
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO expenses(organization_id,cloud_account_id,cloud_resource_id,cost,date,currency)
  VALUES($1,$2,'fixture-visible',10,current_date,'USD'),($1,$2,'fixture-shared',5,current_date,'USD'),($1,$2,'fixture-secret-root',70,current_date,'USD')")
  .bind(org).bind(acct).execute(&db).await.unwrap();
    let group = |name: &str| {
        let name = name.to_owned();
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_,Uuid>("INSERT INTO ci_dynamic_groups(organization_id,name,conditions) VALUES($1,$2,'[]') RETURNING id").bind(org).bind(name).fetch_one(&db).await.unwrap()
        }
    };
    let pubg = group("Shared fixture group").await;
    let privg = group("Hidden fixture group").await;
    let base = format!("/api/v1/orgs/{org}");
    let sets = format!("{base}/cmdb/business-sets");
    let views = format!("{base}/cmdb/views");
    let scope = format!("{base}/cmdb/reader-scopes/{user}");
    let members = json!([{"by":"product","id":a.product},{"by":"application","id":a.app},{"by":"service","id":b.service}]);
    let mixed = request(
        &app,
        &owner,
        Method::POST,
        &sets,
        Some(json!({"name":"Mixed set","members":members})),
        StatusCode::OK,
    )
    .await["data"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let only_b = request(
        &app,
        &owner,
        Method::POST,
        &sets,
        Some(json!({"name":"Hidden set","members":[{"by":"service","id":b.service}]})),
        StatusCode::OK,
    )
    .await["data"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mixed_id = mixed.parse().unwrap();
    let overview = format!("{base}/cmdb/relationship-overview");
    let choices = get(&app, &owner, &format!("{overview}/subjects?by=set")).await;
    let choice = choices["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == mixed)
        .unwrap();
    assert_eq!(choice["deployments"], 2);
    let deps = get(
        &app,
        &owner,
        &format!("{overview}/dependencies?by=set&subject={mixed}&hops=0"),
    )
    .await;
    assert_eq!(deps["data"]["services"], 2);
    assert_eq!(deps["data"]["direct"], 3);
    // Membership replacement is atomic; a bad member must leave the previous definition intact.
    request(
        &app,
        &owner,
        Method::PUT,
        &format!("{sets}/{mixed}"),
        Some(json!({"name":"Rejected rename","members":[{"by":"service","id":Uuid::new_v4()}]})),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let renamed = request(
        &app,
        &owner,
        Method::PUT,
        &format!("{sets}/{mixed}"),
        Some(json!({"name":"Mixed set updated","members":members.clone()})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(renamed["data"]["id"], mixed);
    let v1 = view(
        &app,
        &owner,
        &views,
        "Visible team view",
        true,
        "team",
        a.team,
        StatusCode::OK,
    )
    .await["data"]["id"]
        .clone();
    view(
        &app,
        &owner,
        &views,
        "Hidden product view",
        true,
        "product",
        b.product,
        StatusCode::OK,
    )
    .await;
    view(
        &app,
        &owner,
        &views,
        "Share dynamic group",
        true,
        "group",
        pubg,
        StatusCode::OK,
    )
    .await;
    view(
        &app,
        &owner,
        &views,
        "Private owner's view",
        false,
        "product",
        a.product,
        StatusCode::OK,
    )
    .await;
    let req_grant =
        |dimension: &str, id: Uuid| json!({"restricted":true,"grants":[{"by":dimension,"id":id}]});
    request(
        &app,
        &owner,
        Method::PUT,
        &format!("{base}/cmdb/reader-scopes/{nonmember}"),
        Some(req_grant("team", a.team)),
        StatusCode::NOT_FOUND,
    )
    .await;
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(req_grant("team", a.team)),
        StatusCode::OK,
    )
    .await;
    let assert_private = |body: &Value| {
        let text = body.to_string();
        for forbidden in [
            "fixture-secret-root",
            "fixture-secret-beyond",
            "Hidden department",
            &br.to_string(),
            &blocked.to_string(),
            &b.service.to_string(),
            &b.deploy.to_string(),
        ] {
            assert!(
                !text.contains(forbidden),
                "private reference {forbidden} in {body}"
            );
        }
    };
    let all = get(&app, &limited, &format!("{base}/cis")).await;
    assert_eq!(all["meta"]["total"], 3);
    assert!(has(&all, "id", ar) && has(&all, "id", sh) && has(&all, "id", ch));
    assert_private(&all);
    let shared = get(&app, &limited, &format!("{base}/cis/{sh}")).await;
    assert!(shared["data"]["parent_ci_id"].is_null());
    assert_private(&shared);
    for url in [
        format!("{base}/cis/search?q=fixture"),
        format!("{base}/search?q=fixture"),
        format!("{base}/cis/export"),
        format!("{base}/ci-forest"),
        format!("{base}/catalog"),
        format!("{base}/cmdb/relationship-overview"),
    ] {
        let body = get(&app, &limited, &url).await;
        assert_private(&body);
    }
    for url in [
        format!("{base}/cis/search?q=fixture-visible"),
        format!("{base}/search?q=fixture-visible"),
    ] {
        assert!(
            get(&app, &limited, &url)
                .await
                .to_string()
                .contains("fixture-visible"),
            "{url} must search visible data too"
        );
    }
    let csv = get(&app, &limited, &format!("{base}/cis/export")).await;
    assert!(csv.as_str().unwrap().contains("fixture-visible"));
    for url in [
        format!("{base}/cis/{br}"),
        format!("{base}/cis/{br}/business-impact"),
        format!("{base}/catalog/costs?by=service&subject={}", b.service),
    ] {
        request(
            &app,
            &limited,
            Method::GET,
            &url,
            None,
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    let impact = get(
        &app,
        &limited,
        &format!("{base}/cis/{sh}/business-impact?hops=0"),
    )
    .await;
    assert_eq!(impact["data"]["items"].as_array().unwrap().len(), 1);
    assert_private(&impact);
    assert!(impact.to_string().contains(&a.service.to_string()));
    let owner_impact = get(
        &app,
        &owner,
        &format!("{base}/cis/{sh}/business-impact?hops=0"),
    )
    .await;
    assert_eq!(owner_impact["data"]["items"].as_array().unwrap().len(), 2);
    for (token, amount) in [(&owner, 85.), (&limited, 15.)] {
        let costs = get(
            &app,
            token,
            &format!("{base}/catalog/costs?by=set&subject={mixed}"),
        )
        .await;
        assert_eq!(
            costs["data"]["amount"].as_f64(),
            Some(amount),
            "overlapping product and application members must count each bill once"
        );
    }
    let allowed_sets = get(&app, &limited, &sets).await;
    assert_eq!(allowed_sets["data"].as_array().unwrap().len(), 1);
    assert!(has(&allowed_sets, "id", mixed_id));
    assert_private(&allowed_sets);
    assert_eq!(
        allowed_sets["data"][0]["members"].as_array().unwrap().len(),
        2
    );
    let views_list = get(&app, &limited, &views).await;
    assert!(views_list.to_string().contains("Visible team view"));
    assert!(!views_list.to_string().contains("Hidden product view"));
    assert!(!views_list.to_string().contains("Private owner's view"));
    let personal = view(
        &app,
        &limited,
        &views,
        "My product",
        false,
        "product",
        a.product,
        StatusCode::OK,
    )
    .await["data"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    view(
        &app,
        &limited,
        &views,
        "Foreign scope",
        false,
        "product",
        b.product,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    view(
        &app,
        &limited,
        &views,
        "Cannot share",
        true,
        "product",
        a.product,
        StatusCode::FORBIDDEN,
    )
    .await;
    request(
        &app,
        &limited,
        Method::DELETE,
        &format!("{views}/{}", v1.as_str().unwrap()),
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    for (method, url, body) in [
        (
            Method::POST,
            sets.clone(),
            Some(json!({"name":"denied","members":members})),
        ),
        (
            Method::PUT,
            scope.clone(),
            Some(json!({"restricted":false,"grants":[]})),
        ),
        (
            Method::PUT,
            format!("{base}/cis/{ar}"),
            Some(json!({"name":"denied"})),
        ),
        (Method::GET, format!("{base}/cloud-accounts"), None),
    ] {
        request(&app, &limited, method, &url, body, StatusCode::FORBIDDEN).await;
    }
    request(
        &app,
        &outsider,
        Method::GET,
        &views,
        None,
        StatusCode::FORBIDDEN,
    )
    .await;
    let dg = get(&app, &limited, &format!("{base}/ci-groups")).await;
    assert!(has(&dg, "id", pubg));
    assert!(!has(&dg, "id", privg));
    let executed = request(
        &app,
        &limited,
        Method::POST,
        &format!("{base}/ci-groups/{pubg}/execute"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(executed["meta"]["total"], 3);
    assert_private(&executed);
    request(
        &app,
        &limited,
        Method::POST,
        &format!("{base}/ci-groups/{privg}/execute"),
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(req_grant("product", b.product)),
        StatusCode::OK,
    )
    .await;
    let second = get(&app, &limited, &format!("{base}/cis")).await;
    assert!(has(&second, "id", br));
    assert!(!has(&second, "id", ar));
    let my_view = get(&app, &limited, &views).await["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == personal)
        .unwrap()
        .clone();
    assert_eq!(my_view["available"], false);
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(json!({"restricted":true,"grants":[]})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        get(&app, &limited, &format!("{base}/cis")).await["meta"]["total"],
        0
    );
    assert!(get(&app, &limited, &sets).await["data"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        get(&app, &limited, &format!("{base}/catalog/costs")).await["data"]["amount"],
        Value::Null
    );
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(json!({"restricted":false,"grants":[]})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        get(&app, &limited, &format!("{base}/cis")).await["meta"]["total"],
        5
    );
    request(
        &app,
        &owner,
        Method::DELETE,
        &format!("{sets}/{only_b}"),
        None,
        StatusCode::OK,
    )
    .await;
    request(
        &app,
        &limited,
        Method::DELETE,
        &format!("{views}/{personal}"),
        None,
        StatusCode::OK,
    )
    .await;

    // Force the same physical PostgreSQL connection alternately through a restricted and a full reader.
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(req_grant("product", a.product)),
        StatusCode::OK,
    )
    .await;
    let single = PgPoolOptions::new()
        .max_connections(1)
        .connect(&super::test_db_url())
        .await
        .unwrap();
    let mut pid = None;
    for (actor, expected) in [(user, 3i64), (owner_id, 5), (user, 3)] {
        // begin() also enforces an active organization membership on each transaction.
        let mut tx = cloudatlas_lib::modules::cmdb::scoped_read::begin(&single, org, actor)
            .await
            .unwrap();
        let (id, n): (i32, i64) =
            sqlx::query_as("SELECT pg_backend_pid(),count(*) FROM cis WHERE organization_id=$1")
                .bind(org)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(n, expected);
        if let Some(previous) = pid {
            assert_eq!(id, previous)
        }
        pid = Some(id);
        tx.commit().await.unwrap();
    }
    single.close().await;
}

#[tokio::test]
async fn scoped_owners_cannot_use_global_finops_aliases_to_bypass_the_environment() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, owner) = identity(&app).await;
    let (user, restricted) = identity(&app).await;
    let org = organization(&app, &owner).await;
    reader(&db, org, user).await;
    // Deliberately use a role powerful enough for legacy PUT/DELETE in the absence of a business restriction.
    sqlx::query("UPDATE user_roles SET role_id=(SELECT id FROM roles WHERE lower(name)='owner' AND (organization_id=$1 OR organization_id IS NULL) ORDER BY organization_id NULLS LAST LIMIT 1) WHERE organization_id=$1 AND user_id=$2")
        .bind(org).bind(user).execute(&db).await.unwrap();
    let center:Uuid=sqlx::query_scalar("INSERT INTO cost_centers(organization_id,code,name) VALUES($1,'CC','Private cost center') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    let cap:Uuid=sqlx::query_scalar("INSERT INTO business_capabilities(organization_id,cost_center_id,name) VALUES($1,$2,'Private capability') RETURNING id")
        .bind(org).bind(center).fetch_one(&db).await.unwrap();
    let center_path = format!("/api/v1/cost-centers/{center}");
    let expenses_path = format!("{center_path}/expenses");
    let cap_path = format!("/api/v1/business-capabilities/{cap}");
    let scope = format!("/api/v1/orgs/{org}/cmdb/reader-scopes/{user}");
    assert_eq!(
        get(&app, &restricted, &center_path).await["data"]["id"],
        json!(center)
    );
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(json!({"restricted":true,"grants":[]})),
        StatusCode::OK,
    )
    .await;
    for (method, path, payload) in [
        (Method::GET, &center_path, None),
        (Method::GET, &expenses_path, None),
        (
            Method::PUT,
            &center_path,
            Some(json!({"name":"Denied edit"})),
        ),
        (Method::DELETE, &center_path, None),
        (Method::PUT, &cap_path, Some(json!({"name":"Denied edit"}))),
        (Method::DELETE, &cap_path, None),
    ] {
        request(
            &app,
            &restricted,
            method,
            path,
            payload,
            StatusCode::FORBIDDEN,
        )
        .await;
    }
    assert_eq!(
        get(&app, &owner, &center_path).await["data"]["name"],
        "Private cost center"
    );
    get(&app, &owner, &expenses_path).await;
    let cap_name: String = sqlx::query_scalar("SELECT name FROM business_capabilities WHERE id=$1")
        .bind(cap)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(cap_name, "Private capability");
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(json!({"restricted":false,"grants":[]})),
        StatusCode::OK,
    )
    .await;
    get(&app, &restricted, &expenses_path).await;
}

#[tokio::test]
async fn confirmed_ingress_and_live_business_membership() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (owner_id, owner) = identity(&app).await;
    let (reader_id, viewer) = identity(&app).await;
    let (unrelated, outsider) = identity(&app).await;
    let org = organization(&app, &owner).await;
    reader(&db, org, reader_id).await;
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre')").bind(org).bind(ws).execute(&db).await.unwrap();
    let a = business(&db, org, ws, "Pilot frontend").await;
    let b = business(&db, org, ws, "Private database").await;
    let base = format!("/api/v1/orgs/{org}");
    let set_url = format!("{base}/cmdb/business-sets");
    let rule = json!({"service_class":"critical"});
    let mut v = request(
        &app,
        &owner,
        Method::POST,
        &set_url,
        Some(json!({"name":"Critical","rule":rule})),
        StatusCode::OK,
    )
    .await;
    let set = v["data"]["id"].as_str().unwrap();
    let query = format!("{set_url}/{set}/members");
    assert_eq!(get(&app, &owner, &query).await["meta"]["total"], 0);
    sqlx::query("UPDATE workspace_services SET service_class='critical' WHERE id=ANY($1)")
        .bind(vec![a.service, b.service])
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(get(&app, &owner, &query).await["meta"]["total"], 2);
    let scope = format!("{base}/cmdb/reader-scopes/{reader_id}");
    request(
        &app,
        &owner,
        Method::PUT,
        &scope,
        Some(json!({"restricted":true,"grants":[{"by":"team","id":a.team}]})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(get(&app, &viewer, &query).await["meta"]["total"], 1);
    assert_eq!(
        get(&app, &viewer, &format!("{query}?search=Private")).await["meta"]["total"],
        0
    );
    let csv = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .uri(format!("{query}?format=csv"))
                .header("authorization", format!("Bearer {viewer}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let raw = axum::body::to_bytes(csv.into_body(), 10000).await.unwrap();
    let content = std::str::from_utf8(&raw).unwrap();
    assert!(content.contains("Pilot frontend"));
    assert!(!content.contains("Private database"));
    sqlx::query("UPDATE workspace_services SET service_class='support' WHERE id=$1")
        .bind(a.service)
        .execute(&db)
        .await
        .unwrap();
    request(
        &app,
        &viewer,
        Method::GET,
        &query,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    request(
        &app,
        &viewer,
        Method::POST,
        &format!("{set_url}/preview"),
        Some(rule),
        StatusCode::FORBIDDEN,
    )
    .await;

    let lb:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name) SELECT $1,id,'pilot-lb' FROM ci_types WHERE name='cloud_lb' AND is_builtin RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    let non_lb:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name) SELECT $1,id,'not-an-entry-point' FROM ci_types WHERE name='cloud_instance' AND is_builtin RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    request(
        &app,
        &owner,
        Method::POST,
        &format!("{base}/services/{}/cis", a.deploy),
        Some(json!({"ci_id":non_lb,"role":"ingress"})),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let ingress = format!("{base}/services/{}/ingress", a.deploy);
    let before = get(&app, &owner, &ingress).await;
    let valid =
        json!({"owner_id":owner_id,"ingress_ids":[lb],"expected":before["data"]["version"]});
    request(
        &app,
        &outsider,
        Method::PUT,
        &ingress,
        Some(valid.clone()),
        StatusCode::FORBIDDEN,
    )
    .await;
    request(
        &app,
        &viewer,
        Method::PUT,
        &ingress,
        Some(valid.clone()),
        StatusCode::FORBIDDEN,
    )
    .await;
    request(
        &app,
        &owner,
        Method::PUT,
        &ingress,
        Some(json!({"owner_id":unrelated,"ingress_ids":[lb],"expected":before["data"]["version"]})),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    request(
        &app,
        &owner,
        Method::PUT,
        &ingress,
        Some(valid.clone()),
        StatusCode::OK,
    )
    .await;
    request(
        &app,
        &owner,
        Method::PUT,
        &ingress,
        Some(valid),
        StatusCode::CONFLICT,
    )
    .await;
    v = get(
        &app,
        &viewer,
        &format!(
            "{base}/cmdb/network/forwarding?by=service&subject={}",
            a.service
        ),
    )
    .await;
    assert_eq!(v["data"][0]["lb_id"], json!(lb));
    assert!(v["data"][0]["target_id"].is_null());
    assert_eq!(v["data"][0]["coverage"], "scoped");
    request(
        &app,
        &viewer,
        Method::GET,
        &format!(
            "{base}/cmdb/network/forwarding?by=service&subject={}",
            b.service
        ),
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    let after = get(&app, &owner, &ingress).await;
    request(
        &app,
        &owner,
        Method::PUT,
        &ingress,
        Some(json!({"owner_id":null,"ingress_ids":[],"expected":after["data"]["version"]})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        get(&app, &owner, &ingress).await["data"]["entries"],
        json!([])
    );
}
