//! Opt-in acceptance runner for a real pre-production account. The normal test
//! suite never reads credentials or calls a provider. stdin carries only the
//! chosen account's encrypted envelope and the runtime encryption key; neither
//! is written to the disposable inventory database.
use crate::modules::jobs;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[derive(Deserialize)]
struct Pilot {
    account: Uuid,
    region: String,
    envelope: String,
    encryption_key: String,
}

#[tokio::test]
#[ignore = "requires an authorized pre account and a disposable pre inventory copy"]
async fn real_pre_forwarding() -> anyhow::Result<()> {
    let db = sqlx::PgPool::connect(&std::env::var("TEST_DATABASE_URL")?).await?;
    let db_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&db)
        .await?;
    anyhow::ensure!(
        db_name.starts_with("pilot_pre_"),
        "Use a disposable pilot_pre_ inventory database"
    );
    let p: Pilot = serde_json::from_reader(std::io::stdin().lock())?;
    let org:Uuid=sqlx::query_scalar("SELECT a.organization_id FROM cloud_accounts a JOIN workspace_environments e ON e.organization_id=a.organization_id AND e.environment='pre' WHERE a.id=$1 AND a.provider='alibaba' AND a.deleted_at IS NULL AND coalesce(a.credentials_enc,'')=''")
        .bind(p.account).fetch_one(&db).await?;
    let active_webhooks: i64 = sqlx::query_scalar("SELECT count(*) FROM webhooks WHERE is_active")
        .fetch_one(&db)
        .await?;
    anyhow::ensure!(
        active_webhooks == 0,
        "Use an isolated copy without outbound webhook subscribers"
    );
    let config = json!({"region_id":p.region,"regions":[p.region],"lb_backend_discovery":true,"extended_inventory":false});
    sqlx::query("UPDATE cloud_accounts SET config=$1 WHERE id=$2")
        .bind(&config)
        .bind(p.account)
        .execute(&db)
        .await?;
    let job = jobs::insert_job(
        &db,
        org,
        p.account,
        jobs::KIND_DISCOVERY,
        json!({}),
        "pre-network-acceptance",
    )
    .await?;
    super::handlers::run_sync(
        db.clone(),
        job.id,
        p.account,
        org,
        "alibaba".into(),
        p.envelope,
        config,
        false,
        p.encryption_key,
    )
    .await;
    let status: String = sqlx::query_scalar("SELECT status::text FROM sync_jobs WHERE id=$1")
        .bind(job.id)
        .fetch_one(&db)
        .await?;
    println!("Pre discovery job {} ended with {}", job.id, status);
    anyhow::ensure!(
        matches!(status.as_str(), "succeeded" | "partial"),
        "Discovery did not collect results"
    );
    let scans:i64=sqlx::query_scalar("SELECT count(*) FROM ci_network_lb_scans WHERE organization_id=$1 AND account_id=$2 AND region=$3 AND run_id=$4").bind(org).bind(p.account).bind(&p.region).bind(job.id).fetch_one(&db).await?;
    println!("Real load balancers checked: {scans}");
    anyhow::ensure!(
        scans > 0,
        "No real load balancer coverage for the pilot region"
    );
    Ok(())
}
