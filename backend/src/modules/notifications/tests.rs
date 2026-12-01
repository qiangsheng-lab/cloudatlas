use super::handlers::create_job_notification;
use crate::modules::jobs::get_job_row;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

async fn terminal(
    db: &PgPool,
    org: Uuid,
    account: Uuid,
    status: &str,
    trigger: &str,
    scopes: &[&str],
) -> Uuid {
    let id = sqlx::query_scalar(
        "INSERT INTO sync_jobs (organization_id,cloud_account_id,job_kind,triggered_by,status,completed_at,result)
         VALUES ($1,$2,'discovery',$3,$4::sync_status,clock_timestamp(),$5) RETURNING id",
    )
    .bind(org)
    .bind(account)
    .bind(trigger)
    .bind(status)
    .bind(json!({"resources_failed": 0, "incomplete_sources": scopes}))
    .fetch_one(db)
    .await
    .unwrap();
    if status != "succeeded" {
        let row = get_job_row(db, org, id).await.unwrap();
        create_job_notification(db, &row, status, "diagnostic").await;
    }
    id
}

#[tokio::test]
async fn discovery_inbox_preserves_reads_and_starts_new_incidents_on_change_or_recovery() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        return;
    };
    let db = PgPool::connect(&url).await.unwrap();
    let org: Uuid = sqlx::query_scalar(
        "INSERT INTO organizations (name,slug) VALUES ('inbox test',$1) RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(&db)
    .await
    .unwrap();
    let account: Uuid = sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES ($1,'account','mock','x') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();

    let first = terminal(
        &db,
        org,
        account,
        "partial",
        "scheduler",
        &["A, request abc", "B"],
    )
    .await;
    sqlx::query("UPDATE notifications SET read_at=NOW() WHERE sync_job_id=$1")
        .bind(first)
        .execute(&db)
        .await
        .unwrap();
    let repeat = terminal(
        &db,
        org,
        account,
        "partial",
        "scheduler",
        &["B", "A, request xyz"],
    )
    .await;
    let repeat_job = get_job_row(&db, org, repeat).await.unwrap();
    create_job_notification(&db, &repeat_job, "partial", "retry").await;
    terminal(&db, org, account, "partial", "operator", &["A", "B"]).await;
    terminal(&db, org, account, "partial", "scheduler", &["C"]).await;
    terminal(&db, org, account, "succeeded", "scheduler", &[]).await;
    terminal(&db, org, account, "partial", "scheduler", &["C"]).await;
    terminal(&db, org, account, "failed", "scheduler", &["C"]).await;

    let rows: Vec<(String, i64, bool)> = sqlx::query_as("SELECT job_status,occurrences,read_at IS NOT NULL FROM notification_inbox WHERE organization_id=$1 ORDER BY created_at")
        .bind(org).fetch_all(&db).await.unwrap();
    assert_eq!(
        rows,
        vec![
            ("partial".into(), 2, true),
            ("partial".into(), 1, false),
            ("partial".into(), 1, false),
            ("partial".into(), 1, false),
            ("failed".into(), 1, false)
        ]
    );
    sqlx::query("DELETE FROM organizations WHERE id=$1")
        .bind(org)
        .execute(&db)
        .await
        .unwrap();
}
