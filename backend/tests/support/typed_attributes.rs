use super::{
    send, setup,
    workspace_environment::{identity, organization},
};
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

#[tokio::test]
async fn partial_attribute_edit_preserves_legacy_values_and_rejects_stale_fields() {
    let Some((app, db)) = setup().await else {
        return;
    };
    let (_, token) = identity(&app).await;
    let org = organization(&app, &token).await;
    let ty:Uuid=sqlx::query_scalar("INSERT INTO ci_types(organization_id,name,display_name) VALUES($1,'member','Member') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO ci_attributes(organization_id,ci_type_id,name,display_name,attribute_type,is_required) VALUES($1,$2,'enabled','Enabled','boolean',true),($1,$2,'count','Count','integer',false)")
        .bind(org).bind(ty).execute(&db).await.unwrap();
    let ci:Uuid=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name,meta) VALUES ($1,$2,'example',$3) RETURNING id")
        .bind(org).bind(ty).bind(json!({"enabled":true,"legacy":{"persist":1}})).fetch_one(&db).await.unwrap();
    let uri = format!("/api/v1/orgs/{org}/cis/{ci}");
    let write = |patch: Value, expected: Value| {
        send(
            &app,
            Method::PUT,
            &uri,
            Some(&token),
            Some(json!({"meta_patch":patch,"expected_meta_fields":expected})),
        )
    };
    assert_eq!(
        write(
            json!({"enabled":false,"count":0}),
            json!({"enabled":true,"count":null})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        write(json!({"count":3}), json!({"count":null})).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        write(json!({"enabled":null}), json!({"enabled":false}))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        write(json!({"count":null}), json!({"count":0})).await.0,
        StatusCode::OK
    );
    let after: Value = sqlx::query_scalar("SELECT meta FROM cis WHERE id=$1")
        .bind(ci)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(after, json!({"enabled":false,"legacy":{"persist":1}}));
}
