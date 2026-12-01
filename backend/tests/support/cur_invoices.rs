use super::{cleanup, fixture, get, StatusCode};
use uuid::Uuid;

#[tokio::test]
async fn financial_readers_see_only_their_organizations_signed_and_usage_totals() {
    let Some((state, org, account, reader)) = fixture().await else {
        return;
    };
    let url = |id| {
        format!(
            "/api/v1/orgs/{org}/expenses/explorer/cur-invoices?month=2026-10&cloud_account_id={id}"
        )
    };
    let read = |id| {
        let state = &state;
        let route = url(id);
        async move { get(state, &route, Some(reader)).await }
    };
    assert_eq!(read(account).await.0, StatusCode::FORBIDDEN);
    sqlx::query("WITH r AS (INSERT INTO roles(organization_id,name) VALUES($1,'Financial Reader') RETURNING id)
        INSERT INTO user_roles(user_id,organization_id,role_id) SELECT $2,$1,id FROM r")
        .bind(org).bind(reader).execute(&state.db).await.unwrap();
    let (status, empty) = read(account).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert!(empty["data"]["report"].is_null());
    let other: Uuid = sqlx::query_scalar(
        "INSERT INTO organizations(name,slug) VALUES('Other CUR org',$1) RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(&state.db)
    .await
    .unwrap();
    let foreign_account = super::account(&state, other, "Other CUR").await;
    assert_eq!(read(foreign_account).await.0, StatusCode::NOT_FOUND);
    sqlx::query("INSERT INTO aws_cur_reports(organization_id,cloud_account_id,period_start,period_end,assembly_id,manifest_key,manifest_etag,manifest_modified_at,shard_count,line_count,manifest)
        VALUES($1,$2,'2026-10-01','2026-11-01','v1','report/key','v1',now(),2,2,'{}')")
        .bind(org).bind(account).execute(&state.db).await.unwrap();
    sqlx::query(r#"INSERT INTO aws_cur_line_items(organization_id,cloud_account_id,period_start,shard_key,row_number,usage_start,usage_date,posting_date,line_type,currency,billed_cost,resource_id,resource_type,service,tags,columns)
        SELECT $1,$2,'2026-10-01',kind,1,'2026-10-01','2026-10-01','2026-10-01',kind,'USD',cost,'i-1','instance','EC2','{}','{"bill/PayerAccountId":"123","bill/InvoiceId":"INV-1"}'::jsonb
        FROM (VALUES ('Usage',100.25),('Refund',-1.21)) charge(kind,cost)"#)
        .bind(org).bind(account).execute(&state.db).await.unwrap();
    sqlx::query("INSERT INTO aws_cur_import_attempts(organization_id,cloud_account_id,period_start,job_id,status,started_at,error_message)
        VALUES($1,$2,'2026-10-01',gen_random_uuid(),'incomplete',now(),'missing shard')")
        .bind(org).bind(account).execute(&state.db).await.unwrap();
    let (status, response) = read(account).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let data = &response["data"];
    assert_eq!(data["report"]["assembly_id"], "v1");
    assert_eq!(data["period_attempt"]["status"], "incomplete");
    assert_eq!(data["invoices"][0]["usage_cost"], "100.25");
    assert_eq!(data["invoices"][0]["billed_cost"], "99.04");
    sqlx::query("DELETE FROM user_roles WHERE organization_id=$1 AND user_id=$2")
        .bind(org)
        .bind(reader)
        .execute(&state.db)
        .await
        .unwrap();
    assert_eq!(read(account).await.0, StatusCode::FORBIDDEN);
    sqlx::query("DELETE FROM organizations WHERE id=$1")
        .bind(other)
        .execute(&state.db)
        .await
        .unwrap();
    cleanup(&state, org, reader).await;
}
