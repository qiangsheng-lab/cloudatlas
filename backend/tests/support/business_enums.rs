use super::{
    send, setup,
    workspace_environment::{identity, organization, reader},
};
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;
async fn call(
    app: &Router,
    path: &str,
    method: Method,
    token: &str,
    body: Option<Value>,
    expected: u16,
) -> Value {
    let (status, v) = send(app, method.clone(), path, Some(token), body).await;
    assert_eq!(status.as_u16(), expected, "{method:?} {path}: {v}");
    v
}
async fn get(app: &Router, url: &str, t: &str) -> Value {
    call(app, url, Method::GET, t, None, 200).await
}
async fn csv(app: &Router, url: &str, t: &str) -> Vec<Vec<String>> {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(url)
                .header("Authorization", format!("Bearer {t}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = to_bytes(res.into_body(), 100_000).await.unwrap();
    csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(&bytes[..])
        .records()
        .map(|r| r.unwrap().iter().map(str::to_owned).collect())
        .collect()
}
#[tokio::test]
async fn workspace_enum_rules_live_membership_csv_scope_version_and_backward_compatibility() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (editor, owner) = identity(&app).await;
    let (viewer, limited) = identity(&app).await;
    let org = organization(&app, &owner).await;
    let other = organization(&app, &owner).await;
    let standalone = organization(&app, &owner).await;
    reader(&db, org, viewer).await;
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre'),($3,$2,'prod')").bind(org).bind(ws).bind(other).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO workspace_catalog_editors(workspace_id,user_id) VALUES($1,$2)")
        .bind(ws)
        .bind(editor)
        .execute(&db)
        .await
        .unwrap();
    let base = format!("/api/v1/orgs/{org}");
    let url = format!("{base}/catalog/enum-fields");
    let sets = format!("{base}/cmdb/business-sets");
    let services = format!("{base}/catalog/services");
    let preview = format!("{sets}/preview");
    let visibility = format!("{base}/cmdb/visibility");
    let shared = format!("/api/v1/orgs/{other}");
    let teams = format!("{base}/catalog/teams");
    let a = call(
        &app,
        &teams,
        Method::POST,
        &owner,
        Some(json!({"name":"Allowed"})),
        201,
    )
    .await["data"]["id"]
        .clone();
    let b = call(
        &app,
        &teams,
        Method::POST,
        &owner,
        Some(json!({"name":"Hidden"})),
        201,
    )
    .await["data"]["id"]
        .clone();
    let fields = json!([{"key":"region","label":"服务区域","choices":[{"code":"cn","label":"国内"},{"code":"eu","label":"欧洲"}]},
  {"key":"risk","label":"风险","choices":[{"code":"high","label":"高"},{"code":"low","label":"低"},{"code":"unused","label":"Unassigned"}]}]);
    assert_eq!(get(&app, &url, &owner).await["data"]["can_edit"], true);
    let empty = get(
        &app,
        &format!("/api/v1/orgs/{standalone}/catalog/enum-fields"),
        &owner,
    )
    .await;
    assert_eq!(
        empty["data"],
        json!({"version":0,"fields":[],"can_edit":false})
    );
    // An environment owner cannot change the shared dictionary without the workspace editor grant.
    let (secondary, second_token) = identity(&app).await;
    reader(&db, org, secondary).await;
    sqlx::query("INSERT INTO user_roles(organization_id,user_id,role_id) SELECT $1,$2,id FROM roles WHERE name='Owner' AND organization_id IS NULL LIMIT 1")
        .bind(org).bind(secondary).execute(&db).await.unwrap();
    call(
        &app,
        &url,
        Method::PUT,
        &second_token,
        Some(json!({"version":0,"fields":fields})),
        403,
    )
    .await;
    let (_, outsider) = identity(&app).await;
    call(&app, &url, Method::GET, &outsider, None, 403).await;
    let initial = json!({"version":0,"fields":fields});
    call(
        &app,
        &url,
        Method::PUT,
        &limited,
        Some(initial.clone()),
        403,
    )
    .await;
    let invalid =
        json!({"version":0,"fields":[{"key":"INVALID key","label":"Invalid","choices":[]}]});
    call(&app, &url, Method::PUT, &owner, Some(invalid), 422).await;
    let saved = call(&app, &url, Method::PUT, &owner, Some(initial.clone()), 200).await;
    assert_eq!(saved["data"]["version"], 1);
    call(&app, &url, Method::PUT, &owner, Some(initial), 409).await;
    assert_eq!(
        get(&app, &format!("{shared}/catalog/enum-fields"), &owner).await["data"]["fields"],
        fields
    );
    let mut ids = vec![];
    for (name, team, class, values) in [
        (
            "Visible China",
            a.clone(),
            "critical",
            json!({"region":"cn","risk":"high"}),
        ),
        (
            "Visible Europe",
            a.clone(),
            "critical",
            json!({"region":"eu","risk":"high"}),
        ),
        (
            "Visible low",
            a.clone(),
            "critical",
            json!({"region":"cn","risk":"low"}),
        ),
        (
            "Hidden China",
            b.clone(),
            "critical",
            json!({"region":"cn","risk":"high"}),
        ),
        ("Unclassified", a.clone(), "support", json!({})),
    ] {
        let record=call(&app,&services,Method::POST,&owner,Some(json!({"name":name,"team_id":team,"system_name":"Legacy billing","service_class":class,"enum_values":values})),201).await;
        ids.push(record["data"]["id"].as_str().unwrap().to_string());
    }
    // A service alone protects its choice even before any dynamic set is created.
    let mut service_only = fields.clone();
    service_only[1]["choices"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v["code"] != "low");
    call(
        &app,
        &url,
        Method::PUT,
        &owner,
        Some(json!({"version":1,"fields":service_only})),
        409,
    )
    .await;
    let patch = format!("{services}/{}", ids[0]);
    let assignment = |v: Value| Some(json!({"enum_values":v}));
    call(
        &app,
        &patch,
        Method::PUT,
        &owner,
        assignment(json!({"risk":"unknown"})),
        422,
    )
    .await;
    call(
        &app,
        &patch,
        Method::PUT,
        &owner,
        assignment(json!({"ghost":null})),
        422,
    )
    .await;
    call(
        &app,
        &patch,
        Method::PUT,
        &owner,
        Some(json!({"name":"Visible China renamed"})),
        204,
    )
    .await;
    let catalog = get(&app, &format!("{base}/catalog"), &owner).await;
    let first = catalog["data"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == ids[0])
        .unwrap();
    assert_eq!(first["enum_values"], json!({"region":"cn","risk":"high"}));
    assert_eq!(first["team_id"], a);
    assert_eq!(first["system_name"], "Legacy billing");
    let rule =
        json!({"service_class":"critical","enum_values":{"region":["cn","eu"],"risk":["high"]}});
    let mut with_team = rule.clone();
    with_team["team_id"] = a.clone();
    let peek = call(&app, &preview, Method::POST, &owner, Some(with_team), 200).await;
    assert_eq!(peek["total"], 2);
    for wrong in [
        json!({"risk":[]}),
        json!({"risk":["other"]}),
        json!({"foreign":["cn"]}),
        json!({"region":["cn","cn"]}),
    ] {
        call(
            &app,
            &preview,
            Method::POST,
            &owner,
            Some(json!({"enum_values":wrong})),
            422,
        )
        .await;
    }
    let id = call(
        &app,
        &sets,
        Method::POST,
        &owner,
        Some(json!({"name":"Custom enum matching","rule":rule})),
        200,
    )
    .await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let set = format!("{sets}/{id}");
    let members = format!("{set}/members");
    assert_eq!(get(&app, &members, &owner).await["meta"]["total"], 3);
    let legacy = call(
        &app,
        &sets,
        Method::POST,
        &owner,
        Some(json!({"name":"Legacy","rule":{"service_class":"critical"}})),
        200,
    )
    .await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        get(&app, &format!("{sets}/{legacy}/members"), &owner).await["meta"]["total"],
        4
    );
    let search = get(&app, &format!("{members}?search=Europe"), &owner).await;
    assert_eq!(search["meta"]["total"], 1);
    assert_eq!(search["data"][0]["enum_values"]["region"], "eu");
    let rows = csv(&app, &format!("{members}?format=csv&search=Europe"), &owner).await;
    assert_eq!(
        rows[0],
        ["id", "name", "service_class", "enum.region", "enum.risk"]
    );
    assert_eq!(rows[1][1..], ["Visible Europe", "critical", "eu", "high"]);
    let before = get(&app, &visibility, &owner).await["data"].clone();
    call(
        &app,
        &patch,
        Method::PUT,
        &owner,
        assignment(json!({"risk":"low"})),
        204,
    )
    .await;
    assert_ne!(before, get(&app, &visibility, &owner).await["data"]);
    assert_eq!(get(&app, &members, &owner).await["meta"]["total"], 2);
    call(
        &app,
        &patch,
        Method::PUT,
        &owner,
        assignment(json!({"risk":null})),
        204,
    )
    .await;
    let current = get(&app, &format!("{base}/catalog"), &owner).await;
    let removed = current["data"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == ids[0])
        .unwrap();
    assert_eq!(removed["enum_values"], json!({"region":"cn"}));
    assert_eq!(removed["service_class"], "critical");
    // Old dynamic-set clients omit the new key. Saving a name/class must not widen their previous enum scope.
    call(
        &app,
        &set,
        Method::PUT,
        &owner,
        Some(json!({"name":"Renamed enum set","rule":{"service_class":"critical"}})),
        200,
    )
    .await;
    assert_eq!(get(&app, &members, &owner).await["meta"]["total"], 2);
    let mut bad = fields.clone();
    bad.as_array_mut().unwrap().remove(0);
    call(
        &app,
        &url,
        Method::PUT,
        &owner,
        Some(json!({"version":1,"fields":bad})),
        409,
    )
    .await;
    // This choice is absent from all services but used by a rule in the sibling environment.
    let sibling = call(
        &app,
        &format!("{shared}/cmdb/business-sets"),
        Method::POST,
        &owner,
        Some(json!({"name":"Unused slot guard","rule":{"enum_values":{"risk":["unused"]}}})),
        200,
    )
    .await["data"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut fewer = fields.clone();
    fewer[1]["choices"].as_array_mut().unwrap().pop();
    call(
        &app,
        &url,
        Method::PUT,
        &owner,
        Some(json!({"version":1,"fields":fewer})),
        409,
    )
    .await;
    call(
        &app,
        &format!("{shared}/cmdb/business-sets/{sibling}"),
        Method::DELETE,
        &owner,
        None,
        200,
    )
    .await;
    let mut renamed = fewer.clone();
    renamed[0]["choices"][0]["label"] = json!("中国");
    let next = call(
        &app,
        &url,
        Method::PUT,
        &owner,
        Some(json!({"version":1,"fields":renamed})),
        200,
    )
    .await;
    assert_eq!(next["data"]["version"], 2);
    assert_eq!(get(&app, &members, &owner).await["meta"]["total"], 2);
    // A restricted reader sees the shared vocabulary and only granted service values and set members.
    let grants = format!("{base}/cmdb/reader-scopes/{viewer}");
    call(
        &app,
        &grants,
        Method::PUT,
        &owner,
        Some(json!({"restricted":true,"grants":[{"by":"team","id":a}]})),
        200,
    )
    .await;
    assert_eq!(get(&app, &url, &limited).await["data"]["can_edit"], false);
    let visible = get(&app, &members, &limited).await;
    assert_eq!(visible["meta"]["total"], 1);
    assert_eq!(visible["data"][0]["id"], ids[1]);
    assert_eq!(
        csv(&app, &format!("{members}?format=csv"), &limited)
            .await
            .len(),
        2
    );
    let visible_catalog = get(&app, &format!("{base}/catalog"), &limited).await;
    assert!(!visible_catalog["data"]["services"]
        .to_string()
        .contains(&ids[3]));
    let prior = get(&app, &visibility, &limited).await["data"].clone();
    call(
        &app,
        &grants,
        Method::PUT,
        &owner,
        Some(json!({"restricted":true,"grants":[]})),
        200,
    )
    .await;
    assert_ne!(prior, get(&app, &visibility, &limited).await["data"]);
    call(&app, &members, Method::GET, &limited, None, 404).await;
    call(
        &app,
        &format!("{members}?format=csv"),
        Method::GET,
        &limited,
        None,
        404,
    )
    .await;
    call(
        &app,
        &url,
        Method::PUT,
        &limited,
        Some(json!({"version":2,"fields":[]})),
        403,
    )
    .await;
    call(
        &app,
        &set,
        Method::PUT,
        &owner,
        Some(json!({"name":"Explicit clear","rule":{"service_class":"critical","enum_values":{}}})),
        200,
    )
    .await;
    assert_eq!(get(&app, &members, &owner).await["meta"]["total"], 4);
    let mut left = renamed.clone();
    left[0]["label"] = json!("Left");
    let mut right = renamed;
    right[0]["label"] = json!("Right");
    let (one, two) = tokio::join!(
        send(
            &app,
            Method::PUT,
            &url,
            Some(&owner),
            Some(json!({"version":2,"fields":left}))
        ),
        send(
            &app,
            Method::PUT,
            &url,
            Some(&owner),
            Some(json!({"version":2,"fields":right}))
        )
    );
    let mut statuses = [one.0.as_u16(), two.0.as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(get(&app, &url, &owner).await["data"]["version"], 3);
}

#[tokio::test]
async fn enum_codes_are_workspace_local_and_vocab_removal_serializes_with_new_assignments() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (user, token) = identity(&app).await;
    let home = organization(&app, &token).await;
    let foreign = organization(&app, &token).await;
    let mut endpoints = Vec::new();
    for (org, code) in [(home, "amber"), (foreign, "green")] {
        let ws: Uuid =
            sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
                .bind(org.to_string())
                .fetch_one(&db)
                .await
                .unwrap();
        sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre')").bind(org).bind(ws).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO workspace_catalog_editors(workspace_id,user_id) VALUES($1,$2)")
            .bind(ws)
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
        let base = format!("/api/v1/orgs/{org}");
        let field_url = format!("{base}/catalog/enum-fields");
        call(&app,&field_url,Method::PUT,&token,Some(json!({"version":0,"fields":[{"key":"risk","label":"Risk","choices":[{"code":code,"label":code}]}]})),200).await;
        let svc = call(
            &app,
            &format!("{base}/catalog/services"),
            Method::POST,
            &token,
            Some(json!({"name":"Service"})),
            201,
        )
        .await["data"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        endpoints.push((
            base.clone(),
            field_url,
            format!("{base}/catalog/services/{svc}"),
            svc,
        ));
    }
    let (base, fields, service, id) = &endpoints[0];
    call(
        &app,
        service,
        Method::PUT,
        &token,
        Some(json!({"enum_values":{"risk":"green"}})),
        422,
    )
    .await;
    call(
        &app,
        &format!("{base}/cmdb/business-sets/preview"),
        Method::POST,
        &token,
        Some(json!({"enum_values":{"risk":["green"]}})),
        422,
    )
    .await;
    let (deleted, assigned) = tokio::join!(
        send(
            &app,
            Method::PUT,
            fields,
            Some(&token),
            Some(json!({"version":1,"fields":[]}))
        ),
        send(
            &app,
            Method::PUT,
            service,
            Some(&token),
            Some(json!({"enum_values":{"risk":"amber"}}))
        )
    );
    let status = (deleted.0.as_u16(), assigned.0.as_u16());
    assert!(
        matches!(status, (200, 422) | (409, 204)),
        "unexpected delete/assign statuses: {status:?}"
    );
    let data = get(&app, &format!("{base}/catalog"), &token).await;
    let value = &data["data"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == *id)
        .unwrap()["enum_values"];
    if status.0 == 200 {
        assert_eq!(value, &json!({}))
    } else {
        assert_eq!(value, &json!({"risk":"amber"}))
    }
    call(
        &app,
        &endpoints[1].2,
        Method::PUT,
        &token,
        Some(json!({"enum_values":{"risk":"green"}})),
        204,
    )
    .await;
}
