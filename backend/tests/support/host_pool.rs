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
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
    status: StatusCode,
) -> Value {
    let (got, response) = send(app, method, path, Some(token), body).await;
    assert_eq!(got, status, "{path}: {response}");
    response
}
async fn post(app: &Router, token: &str, path: &str, body: Value) -> Value {
    api(app, token, Method::POST, path, Some(body), StatusCode::OK).await["data"].clone()
}
async fn host(db: &PgPool, org: Uuid, kind: &str, name: &str, meta: Value) -> Uuid {
    sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name,meta) SELECT $1,id,$2,$3 FROM ci_types WHERE organization_id IS NULL AND name=$4 RETURNING id")
 .bind(org).bind(name).bind(meta).bind(kind).fetch_one(db).await.unwrap()
}
async fn dep(db: &PgPool, org: Uuid, name: &str) -> Uuid {
    sqlx::query_scalar("INSERT INTO services(organization_id,name) VALUES($1,$2) RETURNING id")
        .bind(org)
        .bind(name)
        .fetch_one(db)
        .await
        .unwrap()
}
fn op(ids: &[Uuid], action: &str, target: Value, replace: bool) -> Value {
    json!({"ci_ids":ids,"action":action,"target":target,"replace_existing":replace})
}
async fn preview_apply(app: &Router, t: &str, base: &str, body: Value) -> (Value, Value) {
    let p = post(app, t, &format!("{base}/preview"), body).await;
    let r = post(
        app,
        t,
        &format!("{base}/apply"),
        json!({"operation_id":p["operation_id"]}),
    )
    .await;
    (p, r)
}

#[tokio::test]
async fn public_idle_module_reclaim_rules_conflicts_and_replay() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let base = format!("/api/v1/orgs/{org}/cmdb/host-pool");
    let another = organization(&app, &token).await;
    let origin = dep(&db, org, "module A").await;
    let dest = dep(&db, org, "module B").await;
    let foreign = dep(&db, another, "other environment").await;
    let first = host(
        &db,
        org,
        "cloud_instance",
        "first",
        json!({"cpu_count":2,"old_field":false}),
    )
    .await;
    let other = host(&db, another, "cloud_instance", "other", json!({})).await;
    let bucket = host(&db, org, "cloud_bucket", "unsupported", json!({})).await;
    let ty: Uuid = sqlx::query_scalar("SELECT ci_type_id FROM cis WHERE id=$1")
        .bind(first)
        .fetch_one(&db)
        .await
        .unwrap();
    let dir = post(
        &app,
        &token,
        &format!("{base}/directories"),
        json!({"name":"Awaiting assignment"}),
    )
    .await["id"]
        .clone();
    let list = api(&app, &token, Method::GET, &base, None, StatusCode::OK).await;
    assert_eq!(list["meta"]["total"], 1);
    assert_eq!(list["data"]["items"][0]["stage"], "public");
    let (p, res) = preview_apply(
        &app,
        &token,
        &base,
        op(
            &[first, bucket, other],
            "move",
            json!({"stage":"public","directory_id":dir}),
            false,
        ),
    )
    .await;
    assert_eq!(res["items"][0]["status"], "applied");
    for i in [1, 2] {
        assert_eq!(p["items"][i]["conflicts"][0]["code"], "unavailable");
    }
    api(
        &app,
        &token,
        Method::DELETE,
        &format!("{base}/directories/{}", dir.as_str().unwrap()),
        None,
        StatusCode::CONFLICT,
    )
    .await;
    let target = json!({"stage":"deployed","deployment_id":origin});
    let idle = json!({"stage":"idle","business_id":org});
    let (bad, _) = preview_apply(
        &app,
        &token,
        &base,
        op(&[first], "move", target.clone(), false),
    )
    .await;
    assert_eq!(bad["items"][0]["conflicts"][0]["code"], "idle_first");
    api(
        &app,
        &token,
        Method::POST,
        &format!("{base}/preview"),
        Some(op(
            &[first],
            "move",
            json!({"stage":"deployed","deployment_id":foreign}),
            false,
        )),
        StatusCode::NOT_FOUND,
    )
    .await;
    let (_, r) = preview_apply(
        &app,
        &token,
        &base,
        op(&[first], "move", idle.clone(), false),
    )
    .await;
    assert_eq!(r["items"][0]["status"], "applied");
    let rules = format!("{base}/rules");
    api(
        &app,
        &token,
        Method::POST,
        &rules,
        Some(json!({"ci_type_id":ty,"deployment_id":origin,"attributes":{"cpu_count":"wrong"}})),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    post(
        &app,
        &token,
        &rules,
        json!({"ci_type_id":ty,"deployment_id":origin,"attributes":{"cpu_count":4}}),
    )
    .await;
    let (conflict, r) = preview_apply(
        &app,
        &token,
        &base,
        op(&[first], "move", target.clone(), false),
    )
    .await;
    assert_eq!(
        conflict["items"][0]["conflicts"][0]["code"],
        "existing_value"
    );
    assert_eq!(r["items"][0]["status"], "rejected");
    let p = post(
        &app,
        &token,
        &format!("{base}/preview"),
        op(&[first], "move", target.clone(), true),
    )
    .await;
    assert_eq!(p["items"][0]["changes"][0]["after"], 4);
    assert_eq!(p["items"][0]["changes"][0]["before"], 2);
    let apply_path = format!("{base}/apply");
    let body = json!({"operation_id":p["operation_id"]});
    let (one, two) = tokio::join!(
        post(&app, &token, &apply_path, body.clone()),
        post(&app, &token, &apply_path, body.clone())
    );
    assert_eq!(one, two);
    assert_eq!(one["items"][0]["status"], "applied");
    let meta: Value = sqlx::query_scalar("SELECT meta FROM cis WHERE id=$1")
        .bind(first)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(meta, json!({"cpu_count":4,"old_field":false}));
    let audits:i64=sqlx::query_scalar("SELECT count(*) FROM ci_audit_logs WHERE organization_id=$1 AND field_changes->>'operation_id'=$2").bind(org).bind(p["operation_id"].as_str().unwrap()).fetch_one(&db).await.unwrap();
    assert_eq!(audits, 1);
    let edit=post(&app,&token,&rules,json!({"ci_type_id":ty,"deployment_id":origin,"attributes":{"cpu_count":8},"expected_revision":1})).await;
    assert_eq!(edit["revision"], 2);
    let (re, r) = preview_apply(
        &app,
        &token,
        &base,
        op(&[first], "reapply", target.clone(), true),
    )
    .await;
    assert_eq!(re["items"][0]["changes"][0]["before"], 4);
    assert_eq!(r["items"][0]["status"], "applied");
    let stale = post(
        &app,
        &token,
        &format!("{base}/preview"),
        op(
            &[first],
            "move",
            json!({"stage":"deployed","deployment_id":dest}),
            true,
        ),
    )
    .await;
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'dependency')")
        .bind(dest)
        .bind(first)
        .execute(&db)
        .await
        .unwrap();
    let r = post(
        &app,
        &token,
        &apply_path,
        json!({"operation_id":stale["operation_id"]}),
    )
    .await;
    assert_eq!(r["items"][0]["status"], "conflict");
    let (p, r) = preview_apply(
        &app,
        &token,
        &base,
        op(
            &[first],
            "move",
            json!({"stage":"deployed","deployment_id":dest}),
            false,
        ),
    )
    .await;
    assert_eq!(p["items"][0]["removes_binding"], true);
    assert_eq!(p["items"][0]["adds_binding"], false);
    assert_eq!(r["items"][0]["status"], "applied");
    let (p, r) = preview_apply(
        &app,
        &token,
        &base,
        op(
            &[first],
            "move",
            json!({"stage":"public","directory_id":dir}),
            false,
        ),
    )
    .await;
    assert_eq!(p["items"][0]["removes_binding"], false);
    assert_eq!(r["items"][0]["status"], "applied");
    let retained: String =
        sqlx::query_scalar("SELECT role FROM service_cis WHERE service_id=$1 AND ci_id=$2")
            .bind(dest)
            .bind(first)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(retained, "dependency");
    let (_, r) = preview_apply(
        &app,
        &token,
        &base,
        op(&[first], "move", json!({"stage":"public"}), false),
    )
    .await;
    assert_eq!(r["items"][0]["status"], "applied");
    api(
        &app,
        &token,
        Method::DELETE,
        &format!("{base}/directories/{}", dir.as_str().unwrap()),
        None,
        StatusCode::OK,
    )
    .await;
    let (viewer, rt) = identity(&app).await;
    reader(&db, org, viewer).await;
    assert_eq!(
        api(&app, &rt, Method::GET, &base, None, StatusCode::OK).await["data"]["writable"],
        false
    );
    api(
        &app,
        &rt,
        Method::POST,
        &apply_path,
        Some(body),
        StatusCode::FORBIDDEN,
    )
    .await;
    sqlx::query("INSERT INTO cmdb_business_readers(organization_id,user_id) VALUES($1,$2)")
        .bind(org)
        .bind(viewer)
        .execute(&db)
        .await
        .unwrap();
    api(&app, &rt, Method::GET, &base, None, StatusCode::FORBIDDEN).await;
}

#[tokio::test]
async fn host_pool_templates_existing_members_policy_conflicts_and_business_boundaries() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let base = format!("/api/v1/orgs/{org}/cmdb/host-pool");
    let ws: Uuid =
        sqlx::query_scalar("INSERT INTO business_workspaces(name) VALUES($1) RETURNING id")
            .bind(org.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO workspace_environments(organization_id,workspace_id,environment) VALUES($1,$2,'pre')").bind(org).bind(ws).execute(&db).await.unwrap();
    let new_biz = |name: &str| {
        let name = name.to_string();
        let db = db.clone();
        async move {
            sqlx::query_as::<_,(Uuid,Uuid)>("WITH t AS (INSERT INTO workspace_teams(workspace_id,name) VALUES($1,$2) RETURNING *),
        p AS (INSERT INTO workspace_products(workspace_id,team_id,code,name) SELECT $1,id,$2,$2 FROM t RETURNING *),
        a AS (INSERT INTO workspace_applications(workspace_id,product_id,code,name) SELECT $1,id,$2,$2 FROM p RETURNING *),
        l AS (INSERT INTO workspace_services(workspace_id,application_id,name) SELECT $1,id,$2 FROM a RETURNING *),
        d AS (INSERT INTO services(organization_id,name) VALUES($3,$2) RETURNING id),
        m AS (INSERT INTO workspace_service_deployments(workspace_id,organization_id,catalog_service_id,deployment_id) SELECT $1,$3,l.id,d.id FROM l,d)
        SELECT a.id,d.id FROM a,d").bind(ws).bind(name).bind(org).fetch_one(&db).await.unwrap()
        }
    };
    let (a, mod_a) = new_biz("app A").await;
    let (b, mod_b) = new_biz("app B").await;
    let ty: Uuid = sqlx::query_scalar(
        "SELECT id FROM ci_types WHERE name='cloud_instance' AND organization_id IS NULL",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let h = host(&db, org, "cloud_instance", "already attached", json!({})).await;
    let h2 = host(&db, org, "cloud_instance", "new host", json!({})).await;
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'primary')")
        .bind(mod_a)
        .bind(h)
        .execute(&db)
        .await
        .unwrap();
    let template:Uuid=sqlx::query_scalar("INSERT INTO service_templates(organization_id,name) VALUES($1,'test template') RETURNING id").bind(org).fetch_one(&db).await.unwrap();
    let revision:Uuid=sqlx::query_scalar("INSERT INTO service_template_revisions(organization_id,template_id,revision,snapshot) VALUES($1,$2,1,'{}') RETURNING id").bind(org).bind(template).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO service_deployment_revisions(organization_id,deployment_id,revision_id) VALUES($1,$2,$3)").bind(org).bind(mod_a).bind(revision).execute(&db).await.unwrap();
    let current = api(
        &app,
        &token,
        Method::GET,
        &format!("{base}?template={template}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(current["meta"]["total"], 1);
    assert_eq!(current["data"]["items"][0]["id"], json!(h));
    let none = api(
        &app,
        &token,
        Method::GET,
        &format!("{base}?template={}", Uuid::new_v4()),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(none["meta"]["total"], 0);
    let target = json!({"stage":"deployed","deployment_id":mod_a});
    let rules = format!("{base}/rules");
    let r = post(
        &app,
        &token,
        &rules,
        json!({"ci_type_id":ty,"template_id":template,"attributes":{"cpu_count":4}}),
    )
    .await;
    let (p, applied) = preview_apply(
        &app,
        &token,
        &base,
        op(&[h], "reapply", target.clone(), false),
    )
    .await;
    assert_eq!(p["items"][0]["before"]["stage"], "legacy");
    assert_eq!(applied["items"][0]["status"], "applied");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM cmdb_host_placements WHERE ci_id=$1")
        .bind(h)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    preview_apply(
        &app,
        &token,
        &base,
        op(
            &[h2],
            "move",
            json!({"stage":"idle","business_id":b}),
            false,
        ),
    )
    .await;
    let (foreign, _) =
        preview_apply(&app, &token, &base, op(&[h2], "move", target.clone(), true)).await;
    assert_eq!(
        foreign["items"][0]["conflicts"][0]["code"],
        "move_business_first"
    );
    preview_apply(
        &app,
        &token,
        &base,
        op(
            &[h2],
            "move",
            json!({"stage":"idle","business_id":a}),
            false,
        ),
    )
    .await;
    let stale = post(
        &app,
        &token,
        &format!("{base}/preview"),
        op(&[h2], "move", target.clone(), false),
    )
    .await;
    let local = post(
        &app,
        &token,
        &rules,
        json!({"ci_type_id":ty,"deployment_id":mod_a,"attributes":{"cpu_count":8}}),
    )
    .await;
    let outcome = post(
        &app,
        &token,
        &format!("{base}/apply"),
        json!({"operation_id":stale["operation_id"]}),
    )
    .await;
    assert_eq!(outcome["items"][0]["status"], "conflict");
    let (both, rr) =
        preview_apply(&app, &token, &base, op(&[h2], "move", target.clone(), true)).await;
    assert_eq!(both["items"][0]["conflicts"][0]["code"], "rule_conflict");
    let change = &both["items"][0]["changes"][0];
    assert_eq!(change["after"], Value::Null);
    let mut proposed: Vec<_> = change["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["value"].as_i64().unwrap())
        .collect();
    proposed.sort_unstable();
    assert_eq!(proposed, [4, 8]);
    assert_eq!(rr["items"][0]["status"], "rejected");
    api(
        &app,
        &token,
        Method::DELETE,
        &format!("{rules}/{}?revision=9", local["id"].as_str().unwrap()),
        None,
        StatusCode::CONFLICT,
    )
    .await;
    api(
        &app,
        &token,
        Method::DELETE,
        &format!("{rules}/{}?revision=1", local["id"].as_str().unwrap()),
        None,
        StatusCode::OK,
    )
    .await;
    let (future, ok) = preview_apply(
        &app,
        &token,
        &base,
        op(&[h2], "move", target.clone(), false),
    )
    .await;
    assert_eq!(
        future["items"][0]["changes"][0]["sources"][0]["rule_id"],
        r["id"]
    );
    assert_eq!(ok["items"][0]["status"], "applied");
    sqlx::query("INSERT INTO ci_unique_constraints(organization_id,ci_type_id,name,attr_names) VALUES($1,$2,'host label',ARRAY['os_version'])").bind(org).bind(ty).execute(&db).await.unwrap();
    post(
        &app,
        &token,
        &rules,
        json!({"ci_type_id":ty,"deployment_id":mod_a,"attributes":{"os_version":"unique-label"}}),
    )
    .await;
    let (unique, rejected) = preview_apply(
        &app,
        &token,
        &base,
        op(&[h, h2], "reapply", target.clone(), true),
    )
    .await;
    for i in 0..2 {
        assert!(unique["items"][i]["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "batch_unique"));
        assert_eq!(rejected["items"][i]["status"], "rejected");
    }
    let unrelated = post(
        &app,
        &token,
        &format!("{base}/preview"),
        op(
            &[h],
            "reapply",
            json!({"stage":"deployed","deployment_id":mod_b}),
            false,
        ),
    )
    .await;
    assert_eq!(unrelated["items"][0]["conflicts"][0]["code"], "not_member");
    let shared = dep(&db, org, "unrelated shared deployment").await;
    let shared_binding: Uuid = sqlx::query_scalar(
        "INSERT INTO service_cis(service_id,ci_id,role) VALUES ($1,$2,'observer') RETURNING id",
    )
    .bind(shared)
    .bind(h2)
    .fetch_one(&db)
    .await
    .unwrap();
    let (transfer, applied) = preview_apply(
        &app,
        &token,
        &base,
        op(
            &[h2],
            "move",
            json!({"stage":"idle","business_id":b}),
            false,
        ),
    )
    .await;
    assert_eq!(applied["items"][0]["status"], "applied");
    let step = &transfer["items"][0];
    assert_eq!(step["before"]["business_id"], json!(a));
    assert_eq!(step["before"]["deployment_id"], json!(mod_a));
    assert_eq!(step["target"]["business_id"], json!(b));
    assert_eq!(step["removes_binding"], true);
    assert_eq!(step["retained_bindings"][0]["id"], json!(shared_binding));
    let (_, placed) = preview_apply(
        &app,
        &token,
        &base,
        op(
            &[h2],
            "move",
            json!({"stage":"deployed","deployment_id":mod_b}),
            false,
        ),
    )
    .await;
    assert_eq!(placed["items"][0]["status"], "applied");
    let links: Vec<(Uuid, Uuid, String)> =
        sqlx::query_as("SELECT id,service_id,role FROM service_cis WHERE ci_id=$1 ORDER BY role")
            .bind(h2)
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].1, mod_b);
    assert_eq!(links[0].2, "host_pool");
    assert_eq!(links[1], (shared_binding, shared, "observer".to_string()));
    let audit:Value=sqlx::query_scalar("SELECT field_changes FROM ci_audit_logs WHERE ci_id=$1 AND field_changes->>'operation_id'=$2")
        .bind(h2).bind(transfer["operation_id"].as_str().unwrap()).fetch_one(&db).await.unwrap();
    assert_eq!(audit["before"], step["before"]);
    assert_eq!(audit["after"], step["target"]);

    api(
        &app,
        &token,
        Method::DELETE,
        &format!("{rules}/{}?revision=1", r["id"].as_str().unwrap()),
        None,
        StatusCode::OK,
    )
    .await;
}
