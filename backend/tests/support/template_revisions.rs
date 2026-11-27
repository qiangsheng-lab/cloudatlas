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

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    actor: &str,
    body: Option<Value>,
    status: StatusCode,
) -> Value {
    let (actual, response) = send(app, method, path, Some(actor), body).await;
    assert_eq!(actual, status, "{path}: {response}");
    response["data"].clone()
}

#[tokio::test]
async fn publish_compare_pin_and_replay_service_requirements() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let (viewer, viewer_token) = identity(&app).await;
    let (_, outsider) = identity(&app).await;
    let org = organization(&app, &token).await;
    sqlx::query("INSERT INTO organization_members(organization_id,user_id) VALUES($1,$2)")
        .bind(org)
        .bind(viewer)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_roles(user_id,organization_id,role_id) SELECT $1,$2,id FROM roles WHERE name='Viewer' AND organization_id IS NULL LIMIT 1")
      .bind(viewer).bind(org).execute(&db).await.unwrap();
    let base = format!("/api/v1/orgs/{org}/service-templates");
    let t = call(
        &app,
        Method::POST,
        &base,
        &token,
        Some(json!({"name":"database-service","service_type":"database"})),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(t.is_null());
    let t = call(
        &app,
        Method::POST,
        &base,
        &token,
        Some(json!({"name":"database-service","service_type":"middleware"})),
        StatusCode::CREATED,
    )
    .await;
    let id = t["id"].as_str().unwrap();
    let kind: Uuid = sqlx::query_scalar(
        "SELECT id FROM ci_types WHERE name='cloud_instance' AND organization_id IS NULL",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let item=call(&app,Method::POST,&format!("{base}/{id}/items"),&token,Some(json!({"ci_type_id":kind,"role":"primary","min_count":1,"max_count":1,"is_required":true})),StatusCode::CREATED).await;
    let item_id = item["id"].as_str().unwrap();
    let revs = format!("{base}/{id}/revisions");
    call(
        &app,
        Method::POST,
        &revs,
        &viewer_token,
        None,
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &app,
        Method::GET,
        &revs,
        &outsider,
        None,
        StatusCode::FORBIDDEN,
    )
    .await;
    let rev = call(&app, Method::POST, &revs, &token, None, StatusCode::OK).await;
    assert_eq!(rev["revision"], 1);
    assert_eq!(
        call(&app, Method::POST, &revs, &token, None, StatusCode::OK).await["id"],
        rev["id"]
    );
    let rev_id = rev["id"].as_str().unwrap();
    let dep: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'pre deploy') RETURNING id",
    )
    .bind(org)
    .fetch_one(&db)
    .await
    .unwrap();
    let ci: Uuid = sqlx::query_scalar(
        "INSERT INTO cis(organization_id,ci_type_id,name) VALUES($1,$2,'root') RETURNING id",
    )
    .bind(org)
    .bind(kind)
    .fetch_one(&db)
    .await
    .unwrap();
    let url = format!("{revs}/{rev_id}/deployments/{dep}");
    let preview = call(
        &app,
        Method::GET,
        &format!("{url}/diff"),
        &viewer_token,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["items"][0]["missing"], 1);
    let foreign = organization(&app, &token).await;
    let foreign_deploy: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'also pre deploy') RETURNING id",
    )
    .bind(foreign)
    .fetch_one(&db)
    .await
    .unwrap();
    call(
        &app,
        Method::GET,
        &format!("{revs}/{rev_id}/deployments/{foreign_deploy}/diff"),
        &token,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    let op: Uuid = preview["operation_id"].as_str().unwrap().parse().unwrap();
    let request = json!({"operation_id":op,"fingerprint":preview["fingerprint"],"bindings":[{"ci_id":ci,"item_id":item_id}]});
    call(
        &app,
        Method::POST,
        &format!("{url}/apply"),
        &viewer_token,
        Some(request.clone()),
        StatusCode::FORBIDDEN,
    )
    .await;
    let extra: Uuid = sqlx::query_scalar(
        "INSERT INTO cis(organization_id,ci_type_id,name) VALUES($1,$2,'extra') RETURNING id",
    )
    .bind(org)
    .bind(kind)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'shared')")
        .bind(dep)
        .bind(extra)
        .execute(&db)
        .await
        .unwrap();
    call(
        &app,
        Method::POST,
        &format!("{url}/apply"),
        &token,
        Some(request.clone()),
        StatusCode::CONFLICT,
    )
    .await;
    let preview = call(
        &app,
        Method::GET,
        &format!("{url}/diff"),
        &token,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["additional_bindings"][0]["ci_id"], json!(extra));
    let mut request = request;
    request["fingerprint"] = preview["fingerprint"].clone();
    let result = call(
        &app,
        Method::POST,
        &format!("{url}/apply"),
        &token,
        Some(request.clone()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["added"], 1);
    assert_eq!(
        result,
        call(
            &app,
            Method::POST,
            &format!("{url}/apply"),
            &token,
            Some(request.clone()),
            StatusCode::OK
        )
        .await
    );
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM ci_audit_logs WHERE organization_id=$1 AND field_changes->>'operation_id'=$2").bind(org).bind(op.to_string()).fetch_one(&db).await.unwrap(),1);
    request["bindings"] = json!([]);
    call(
        &app,
        Method::POST,
        &format!("{url}/apply"),
        &token,
        Some(request),
        StatusCode::CONFLICT,
    )
    .await;
    let preview = call(
        &app,
        Method::GET,
        &format!("{url}/diff"),
        &token,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["current_revision"], rev["id"]);
    assert_eq!(preview["items"][0]["missing"], 0);
    sqlx::query("UPDATE service_template_items SET min_count=2,max_count=2 WHERE id=$1")
        .bind(item_id.parse::<Uuid>().unwrap())
        .execute(&db)
        .await
        .unwrap();
    let next = call(&app, Method::POST, &revs, &token, None, StatusCode::OK).await;
    assert_eq!(next["revision"], 2);
    assert_eq!(
        call(
            &app,
            Method::GET,
            &format!("{url}/diff"),
            &token,
            None,
            StatusCode::OK
        )
        .await["items"][0]["item"]["min_count"],
        1
    );
    let next_base = format!("{revs}/{}/deployments/{dep}", next["id"].as_str().unwrap());
    let v2 = call(
        &app,
        Method::GET,
        &format!("{next_base}/diff"),
        &token,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(v2["items"][0]["missing"], 1);
    call(
        &app,
        Method::POST,
        &format!("{next_base}/apply"),
        &token,
        Some(json!({"operation_id":Uuid::new_v4(),"fingerprint":v2["fingerprint"],"bindings":[]})),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        call(
            &app,
            Method::GET,
            &format!("{url}/diff"),
            &token,
            None,
            StatusCode::OK
        )
        .await["current_revision"],
        rev["id"]
    );
}
