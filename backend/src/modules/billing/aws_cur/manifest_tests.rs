use super::{
    manifest::{download, invalid, timestamp, Object, Store},
    publish::publish,
};
use crate::error::AppResult;
use chrono::NaiveDate;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::{collections::BTreeMap, io::Write};
use uuid::Uuid;

const DIR: &str = "test/report/20261101-20261201";
const HEADER:&str="lineItem/UsageStartDate,lineItem/UsageEndDate,lineItem/LineItemType,lineItem/UnblendedCost,lineItem/CurrencyCode,bill/PayerAccountId,bill/InvoiceId,lineItem/ResourceId,product/ProductName,savingsPlan/SavingsPlanARN\n";

#[derive(Default)]
struct Fixture {
    objects: BTreeMap<String, (Object, Vec<u8>)>,
    unstable: Option<String>,
}
impl Fixture {
    fn put(&mut self, key: &str, body: Vec<u8>) {
        self.objects.insert(
            key.into(),
            (
                Object {
                    key: key.into(),
                    etag: format!("{:x}", fixture_etag(&body)),
                    modified: timestamp("2026-12-01T00:10:00Z").unwrap(),
                },
                body,
            ),
        );
    }
    fn assembly(&mut self, version: &str, shards: &[(&str, &str)]) {
        let mut keys = Vec::new();
        for (file, rows) in shards {
            let key = format!("{DIR}/{version}/{file}");
            let data = format!("{HEADER}{rows}").into_bytes();
            if file.ends_with(".gz") {
                let mut gzip =
                    flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
                gzip.write_all(&data).unwrap();
                self.put(&key, gzip.finish().unwrap());
            } else {
                self.put(&key, data)
            }
            keys.push(key)
        }
        self.put(&format!("{DIR}/report-Manifest.json"),serde_json::to_vec(&json!({"bucket":"cur-fixture",
            "assemblyId":version,"billingPeriod":{"start":"20261101T000000.000Z","end":"20261201T000000.000Z"},"reportKeys":keys})).unwrap());
    }
}
fn fixture_etag(data: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

impl Store for Fixture {
    async fn list_manifests(&self, prefix: &str) -> AppResult<Vec<Object>> {
        Ok(self
            .objects
            .values()
            .filter(|(o, _)| o.key.starts_with(prefix) && o.key.ends_with("-Manifest.json"))
            .map(|(o, _)| o.clone())
            .collect())
    }
    async fn read(&self, key: &str, etag: Option<&str>) -> AppResult<(Object, tempfile::TempPath)> {
        let (obj, bytes) = self
            .objects
            .get(key)
            .ok_or_else(|| invalid("missing shard"))?;
        if etag.is_some_and(|e| e != obj.etag) {
            return Err(invalid("Changed ETag"));
        }
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(bytes).unwrap();
        Ok((obj.clone(), file.into_temp_path()))
    }
    async fn verify(&self, obj: &Object) -> AppResult<()> {
        if self.unstable.as_ref() == Some(&obj.key)
            || self
                .objects
                .get(&obj.key)
                .is_none_or(|(o, _)| o.etag != obj.etag)
        {
            return Err(invalid("ETag changed"));
        }
        Ok(())
    }
}
fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
const USAGE:&str="2026-11-01T00:00:00Z,2026-11-02T00:00:00Z,Usage,100.123456,USD,111,nov-1,instance-a,Amazon EC2,\n";
const COVERED:&str="2026-11-02T00:00:00Z,2026-11-03T00:00:00Z,SavingsPlanCoveredUsage,20,USD,111,nov-1,instance-b,Amazon EC2,example-sp\n";
const TAX: &str = "2026-11-02T00:00:00Z,2026-11-03T00:00:00Z,Tax,5,USD,111,nov-1,,EC2,\n";
const REFUND: &str = "2026-10-25T00:00:00Z,2026-10-26T00:00:00Z,Refund,-7,USD,111,nov-1,,EC2,\n";

#[tokio::test]
async fn manifests_require_every_period_and_shard_and_confine_keys() {
    let mut f = Fixture::default();
    f.assembly("v1", &[("1.csv", USAGE), ("2.csv.gz", TAX)]);
    let get = |s: &str| date(s);
    assert!(download(
        &f,
        "cur-fixture",
        "test/",
        None,
        get("2026-10-31"),
        get("2026-11-06"),
        |_, _| true
    )
    .await
    .is_err());
    let old = format!("{DIR}/old/report-Manifest.json");
    f.put(&old, b"bad historical manifest".to_vec());
    assert_eq!(
        download(
            &f,
            "cur-fixture",
            "test/",
            None,
            get("2026-11-01"),
            get("2026-11-01"),
            |_, _| true
        )
        .await
        .unwrap()
        .len(),
        1
    );
    f.objects.remove(&format!("{DIR}/v1/1.csv"));
    assert!(download(
        &f,
        "cur-fixture",
        "test/",
        None,
        get("2026-11-01"),
        get("2026-11-01"),
        |_, _| true
    )
    .await
    .is_err());
    let key = format!("{DIR}/report-Manifest.json");
    let mut bad: Value = serde_json::from_slice(&f.objects[&key].1).unwrap();
    bad["reportKeys"] = json!(["wrong/folder/fake.csv"]);
    f.put(&key, serde_json::to_vec(&bad).unwrap());
    assert!(download(
        &f,
        "cur-fixture",
        "test/",
        None,
        get("2026-11-01"),
        get("2026-11-01"),
        |_, _| true
    )
    .await
    .is_err());
}

async fn run(f: &Fixture, db: &PgPool, org: Uuid, account: Uuid) -> AppResult<u32> {
    let reports = download(
        f,
        "cur-fixture",
        "test/",
        None,
        date("2026-11-10"),
        date("2026-11-12"),
        |_, _| true,
    )
    .await?;
    publish(f, db, org, account, reports, None, |_, _| true).await
}

#[tokio::test]
async fn cur_revisions_publish_all_shards_signed_invoices_and_daily_costs_together() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        return;
    };
    let db = PgPool::connect(&url).await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let org: Uuid = sqlx::query_scalar(
        "INSERT INTO organizations(name,slug) VALUES('Manifest test',$1) RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(&db)
    .await
    .unwrap();
    let account:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'CUR','aws','fixture') RETURNING id")
        .bind(org).fetch_one(&db).await.unwrap();
    let mut f = Fixture::default();
    f.assembly("v1", &[("a.csv", USAGE), ("b.csv.gz", COVERED)]);
    assert_eq!(run(&f, &db, org, account).await.unwrap(), 2);
    f.assembly(
        "v2",
        &[("a.csv", USAGE), ("b.csv.gz", &format!("{TAX}{REFUND}"))],
    );
    assert_eq!(run(&f, &db, org, account).await.unwrap(), 3);
    assert_eq!(run(&f, &db, org, account).await.unwrap(), 3);
    let row:(String,String,String,i64,NaiveDate)=sqlx::query_as("SELECT r.assembly_id,i.billed_cost::text,i.usage_cost::text,r.line_count,
        r.covered_through FROM aws_cur_reports r JOIN aws_cur_invoice_totals i USING(cloud_account_id,period_start) WHERE r.cloud_account_id=$1")
        .bind(account).fetch_one(&db).await.unwrap();
    assert_eq!(
        row,
        (
            "v2".into(),
            "98.123456".into(),
            "100.123456".into(),
            3,
            date("2026-11-30")
        )
    );
    let state = || async {
        sqlx::query_as::<_,(String,i64,bool)>("SELECT sum(cost)::text,count(*),bool_or(cloud_resource_id='instance-b') FROM expenses WHERE cloud_account_id=$1")
          .bind(account).fetch_one(&db).await.unwrap()
    };
    let expected = ("98.123456".to_string(), 3, false);
    assert_eq!(state().await, expected);
    f.assembly("v3", &[("a.csv", COVERED), ("b.csv", "invalid,row\n")]);
    assert!(run(&f, &db, org, account).await.is_err());
    assert_eq!(state().await, expected);
    f.assembly("v3", &[("a.csv", COVERED)]);
    f.unstable = Some(format!("{DIR}/v3/a.csv"));
    assert!(run(&f, &db, org, account).await.is_err());
    assert_eq!(state().await, expected);
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT assembly_id FROM aws_cur_reports WHERE cloud_account_id=$1"
        )
        .bind(account)
        .fetch_one(&db)
        .await
        .unwrap(),
        "v2"
    );
    // Foreign currency without a configured conversion cannot erase a published month.
    f.unstable = None;
    f.assembly("v3", &[("batch.csv", &USAGE.replace(",USD,", ",EUR,"))]);
    assert!(run(&f, &db, org, account).await.is_err());
    assert_eq!(state().await, expected);
    f.assembly("v3", &[("a.csv", COVERED)]);
    let job: Uuid=sqlx::query_scalar("INSERT INTO sync_jobs(organization_id,cloud_account_id,job_kind,status) VALUES($1,$2,'billing_import','running') RETURNING id")
        .bind(org).bind(account).fetch_one(&db).await.unwrap();
    super::publish::start_attempts(
        &db,
        org,
        account,
        job,
        date("2026-10-30"),
        date("2026-11-10"),
    )
    .await
    .unwrap();
    f.unstable = None;
    f.objects.remove(&format!("{DIR}/v3/a.csv"));
    let missing = run(&f, &db, org, account).await.unwrap_err();
    super::publish::incomplete_attempts(&db, org, account, job, &missing)
        .await
        .unwrap();
    let attempts:i64=sqlx::query_scalar("SELECT count(*) FROM aws_cur_import_attempts WHERE job_id=$1 AND status='incomplete' AND error_message LIKE '%missing shard%' AND finished_at IS NOT NULL").bind(job).fetch_one(&db).await.unwrap();
    assert_eq!(attempts, 2);
    assert_eq!(state().await, expected);
    f.assembly("v4", &[("c.csv", USAGE)]);
    super::publish::start_attempts(
        &db,
        org,
        account,
        job,
        date("2026-11-01"),
        date("2026-11-10"),
    )
    .await
    .unwrap();
    let reports = download(
        &f,
        "cur-fixture",
        "test/",
        None,
        date("2026-11-01"),
        date("2026-11-10"),
        |_, _| true,
    )
    .await
    .unwrap();
    publish(&f, &db, org, account, reports, Some(job), |_, _| true)
        .await
        .unwrap();
    assert_eq!(sqlx::query_scalar::<_,String>("SELECT status FROM aws_cur_import_attempts WHERE cloud_account_id=$1 AND period_start='2026-11-01'")
        .bind(account).fetch_one(&db).await.unwrap(),"published");
    // An AWS credit and a real zero-priced item (including storage) are invoice evidence.
    f.assembly(
        "v5",
        &[(
            "last.csv",
            &format!(
                "{}{}",
                USAGE.replace("Usage,100.123456", "Credit,-2.50"),
                COVERED
                    .replace("SavingsPlanCoveredUsage,20", "Usage,0")
                    .replace("Amazon EC2", "Amazon Simple Storage Service")
            ),
        )],
    );
    run(&f, &db, org, account).await.unwrap();
    let signed:(i64,bool)=sqlx::query_as("SELECT count(*),sum(billed_cost)=-2.50 AND count(*) FILTER(WHERE billed_cost=0)=1 FROM aws_cur_line_items WHERE cloud_account_id=$1")
        .bind(account).fetch_one(&db).await.unwrap();
    assert_eq!(signed, (2, true));
    sqlx::query("DELETE FROM organizations WHERE id=$1")
        .bind(org)
        .execute(&db)
        .await
        .unwrap();
}

/// Exercise SDK pagination, conditional GET and end-of-import HEAD with a real
/// loopback S3 protocol fixture. The wanted manifest is only on page two.
#[tokio::test]
async fn s3_pages_and_current_manifest_drive_the_object_reads() {
    use axum::{
        body::Body,
        extract::State,
        http::{Method, Request, Response, StatusCode},
        Router,
    };
    use std::sync::{Arc, Mutex};
    type Requests = Arc<Mutex<Vec<(String, String)>>>;
    let calls = Requests::default();
    let manifest = serde_json::to_vec(&json!({"bucket":"example","assemblyId":"run",
        "billingPeriod":{"start":"20261101T000000.000Z","end":"20261201T000000.000Z"},
        "reportKeys":[format!("{DIR}/run/a.csv"),format!("{DIR}/run/b.csv")]}))
    .unwrap();
    let app=Router::new().fallback(move |State(calls):State<Requests>, req:Request<Body>| {
        let manifest=manifest.clone();
        async move{
            let key=req.uri().path().trim_start_matches("/example/");
            let method=req.method().clone();
            calls.lock().unwrap().push((method.to_string(),req.uri().to_string()));
            let mut builder=Response::builder();
            let tag=format!("\"{}-etag\"",key.len());
            let body=if req.uri().query().is_some_and(|q|q.contains("list-type=2")){
                let next=req.uri().query().is_some_and(|q|q.contains("continuation-token=page2"));
                let (s3_key,more)=if next{(format!("{DIR}/report-Manifest.json"),"<IsTruncated>false</IsTruncated>")}else{
                    (format!("{DIR}/old/report-Manifest.json"),"<IsTruncated>true</IsTruncated><NextContinuationToken>page2</NextContinuationToken>")};
                builder=builder.header("Content-Type","application/xml");
                format!(r#"<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>example</Name>{more}<KeyCount>1</KeyCount><Contents><Key>{s3_key}</Key><LastModified>2026-12-01T00:00:00.000Z</LastModified><ETag>&quot;{}-etag&quot;</ETag><Size>100</Size><StorageClass>STANDARD</StorageClass></Contents></ListBucketResult>"#,s3_key.len()).into_bytes()
            }else{
                if req.headers().get("If-Match").is_some_and(|h|h!=tag.as_str()){
                    return Response::builder().status(StatusCode::PRECONDITION_FAILED).body(Body::empty()).unwrap()
                }
                builder=builder.header("ETag",&tag).header("Last-Modified","Tue, 01 Dec 2026 00:00:00 GMT");
                if method==Method::HEAD{vec![]}
                else if key==format!("{DIR}/report-Manifest.json"){manifest}
                else if key.ends_with("run/a.csv")||key.ends_with("run/b.csv"){format!("{HEADER}{USAGE}").into_bytes()}
                else{return Response::builder().status(StatusCode::NOT_FOUND).body(Body::empty()).unwrap()}
            };
            builder.header("Content-Length",body.len()).body(Body::from(body)).unwrap()
        }
    }).with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let cfg = aws_sdk_s3::Config::builder()
        .behavior_version_latest()
        .credentials_provider(aws_sdk_s3::config::Credentials::new(
            "fixture", "fixture", None, None, "test",
        ))
        .region(aws_config::Region::new("us-east-1"))
        .force_path_style(true)
        .endpoint_url(endpoint)
        .build();
    let store = super::manifest::Bucket {
        client: aws_sdk_s3::Client::from_conf(cfg),
        name: "example".into(),
    };
    let reports = download(
        &store,
        "example",
        "test/",
        Some("report"),
        date("2026-11-12"),
        date("2026-11-12"),
        |_, _| true,
    )
    .await
    .unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].shards.len(), 2);
    store.verify(&reports[0].pointer).await.unwrap();
    let log = calls.lock().unwrap();
    assert!(log
        .iter()
        .any(|(_, path)| path.contains("continuation-token=page2")));
    assert!(!log.iter().any(|(_, path)| path.contains("/old/")));
    assert_eq!(log.iter().filter(|(method, _)| method == "HEAD").count(), 1);
    task.abort();
}
