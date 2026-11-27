//! Published process definitions are compared with signed observations from an enrolled host.
use super::{scoped_read, template_revisions::writer};
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::{
    extract::{Extension, Path, Query, State},
    routing::get,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::{collections::HashSet, net::IpAddr};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/orgs/{org_id}/service-templates/{id}/processes",
            get(draft).put(save_draft),
        )
        .route(
            "/api/v1/orgs/{org_id}/cis/{ci_id}/process-observer",
            get(observer).put(enroll),
        )
        .route(
            "/api/v1/orgs/{org_id}/cis/{ci_id}/process-observations",
            get(observations).post(ingest),
        )
        .route(
            "/api/v1/orgs/{org_id}/services/{id}/process-instances",
            get(instances),
        )
}
fn invalid(msg: &str) -> AppError {
    AppError::Validation(msg.into())
}
fn missing() -> AppError {
    AppError::NotFound("Host, template or deployment not found in this environment".into())
}
#[derive(Serialize, Deserialize, utoipa::ToSchema)]
pub struct Definition {
    pub key: String,
    pub binary: String,
    pub protocol: String,
    pub address: String,
    pub port: u16,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ProcessDraft {
    pub version: i64,
    pub processes: Vec<Definition>,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct Observer {
    pub version: i64,
    pub public_key: String,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct SignedReport {
    pub payload_b64: String,
    pub signature_b64: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Listener {
    binary: String,
    protocol: String,
    address: String,
    port: u16,
    pid: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostReport {
    schema: u8,
    org_id: Uuid,
    ci_id: Uuid,
    report_id: Uuid,
    observed_at: DateTime<Utc>,
    complete: bool,
    listeners: Vec<Listener>,
}
fn valid_binary(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && !s.contains('/')
        && !matches!(s, "." | "..")
        && s.len() <= 255
        && !s.chars().any(char::is_control)
}
fn valid_protocol(s: &str) -> bool {
    matches!(s, "tcp" | "udp")
}
async fn check_host(db: &mut PgConnection, org: Uuid, ci: Uuid) -> AppResult<()> {
    let exists=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM cis c JOIN ci_types t ON t.id=c.ci_type_id WHERE c.organization_id=$1 AND c.id=$2 AND c.deleted_at IS NULL AND t.name IN('cloud_instance','on_prem_server','k8s_node') AND (t.organization_id=$1 OR t.organization_id IS NULL) AND t.deleted_at IS NULL)").bind(org).bind(ci).fetch_one(db).await?;
    if !exists {
        return Err(missing());
    }
    Ok(())
}
async fn audit(
    db: &mut PgConnection,
    org: Uuid,
    u: Uuid,
    kind: &str,
    id: Uuid,
    action: &str,
    data: Value,
) -> AppResult<()> {
    sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes) VALUES($1,$2,$3,'user',$4,$5,$4,$6)")
 .bind(org).bind(u).bind(action).bind(kind).bind(id.to_string()).bind(data).execute(db).await?;
    Ok(())
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/service-templates/{id}/processes",params(("org_id"=Uuid,Path,description="Environment organization"),("id"=Uuid,Path,description="Template or deployment")),responses((status=200,description="Draft host process requirements")),tag="cmdb",security(("bearer_auth"=[])))]
pub async fn draft(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let r:Value=sqlx::query_scalar("SELECT jsonb_build_object('version',process_draft_version,'processes',process_definitions) FROM service_templates WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL").bind(org).bind(id).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    Ok(Json(json!({"data":r})))
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/service-templates/{id}/processes",params(("org_id"=Uuid,Path,description="Environment organization"),("id"=Uuid,Path,description="Template or deployment")),request_body=ProcessDraft,responses((status=200,description="Updated draft; publish to freeze requirements")),tag="cmdb",security(("bearer_auth"=[])))]
pub async fn save_draft(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(mut b): Json<ProcessDraft>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    writer(&s.db, org, u).await?;
    let mut keys = HashSet::new();
    let mut sockets = HashSet::new();
    if b.processes.len() > 100 {
        return Err(invalid("At most 100 process definitions"));
    }
    for p in &mut b.processes {
        if p.key.is_empty()
            || p.key.len() > 80
            || !p
                .key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || !keys.insert(p.key.clone())
            || !valid_binary(&p.binary)
            || !valid_protocol(&p.protocol)
            || p.port == 0
        {
            return Err(invalid(
                "Invalid or duplicate process key, binary, protocol or port",
            ));
        }
        if p.address != "*" {
            p.address = p
                .address
                .parse::<IpAddr>()
                .map_err(|_| invalid("Use * or an IP address"))?
                .to_string()
        }
        if !sockets.insert((
            p.binary.clone(),
            p.protocol.clone(),
            p.address.clone(),
            p.port,
        )) {
            return Err(invalid("Duplicate expected listener"));
        }
    }
    let mut tx = s.db.begin().await?;
    let current:(Value,i64)=sqlx::query_as("SELECT process_definitions,process_draft_version FROM service_templates WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL FOR UPDATE").bind(org).bind(id).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    if current.1 != b.version {
        return Err(AppError::Conflict("Process draft changed".into()));
    }
    let defs = json!(b.processes);
    let v:i64=sqlx::query_scalar("UPDATE service_templates SET process_draft_version=process_draft_version+1, process_definitions=$3 WHERE organization_id=$1 AND id=$2 RETURNING process_draft_version").bind(org).bind(id).bind(&defs).fetch_one(&mut *tx).await?;
    audit(
        &mut tx,
        org,
        u,
        "service_template",
        id,
        "update",
        json!({"update_fields":["processes"],"pre_data":current.0,"cur_data":defs}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"version":v,"processes":defs}})))
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cis/{ci_id}/process-observer",params(("org_id"=Uuid,Path,description="Environment organization"),("ci_id"=Uuid,Path,description="Host CI")),responses((status=200,description="Enrolled host observer key")),tag="cmdb",security(("bearer_auth"=[])))]
pub async fn observer(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    if sqlx::query_scalar::<_, bool>("SELECT current_schema()='cmdb_scoped'")
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(AppError::Forbidden(
            "Host-wide observations require whole-environment access".into(),
        ));
    }
    check_host(&mut tx, org, id).await?;
    let r:Option<(Vec<u8>,i64)>=sqlx::query_as("SELECT public_key,revision FROM cmdb_process_observers WHERE organization_id=$1 AND ci_id=$2").bind(org).bind(id).fetch_optional(&mut *tx).await?;
    Ok(Json(
        json!({"data":r.map(|(k,v)|json!({"public_key":STANDARD.encode(k),"version":v})).unwrap_or(json!({"public_key":null,"version":0}))}),
    ))
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/cis/{ci_id}/process-observer",params(("org_id"=Uuid,Path,description="Environment organization"),("ci_id"=Uuid,Path,description="Host CI")),request_body=Observer,responses((status=200,description="Enrolled or rotated a host Ed25519 public key")),tag="cmdb",security(("bearer_auth"=[])))]
pub async fn enroll(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<Observer>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    writer(&s.db, org, u).await?;
    let key: [u8; 32] = STANDARD
        .decode(&b.public_key)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| invalid("Expected base64 raw Ed25519 public key"))?;
    let vk = VerifyingKey::from_bytes(&key).map_err(|_| invalid("Invalid Ed25519 key"))?;
    if vk.is_weak() {
        return Err(invalid("Weak Ed25519 key"));
    }
    let mut tx = s.db.begin().await?;
    check_host(&mut tx, org, id).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("process-key/{org}/{id}"))
        .execute(&mut *tx)
        .await?;
    let old: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM cmdb_process_observers WHERE organization_id=$1 AND ci_id=$2",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if old.unwrap_or(0) != b.version {
        return Err(AppError::Conflict("Observer key changed".into()));
    }
    let rev:i64=sqlx::query_scalar("INSERT INTO cmdb_process_observers(organization_id,ci_id,public_key,enrolled_by) VALUES($1,$2,$3,$4) ON CONFLICT(organization_id,ci_id) DO UPDATE SET public_key=excluded.public_key,enrolled_by=excluded.enrolled_by,enrolled_at=now(),revision=cmdb_process_observers.revision+1 RETURNING revision")
 .bind(org).bind(id).bind(key.as_slice()).bind(u).fetch_one(&mut *tx).await?;
    audit(
        &mut tx,
        org,
        u,
        "process_observer",
        id,
        "update",
        json!({"version":rev,"fingerprint":hex::encode(Sha256::digest(key))}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"data":{"version":rev,"public_key":b.public_key}}),
    ))
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cis/{ci_id}/process-observations",params(("org_id"=Uuid,Path,description="Environment organization"),("ci_id"=Uuid,Path,description="Host CI")),request_body=SignedReport,responses((status=200,description="Authenticated, verified and recorded a host listener snapshot")),tag="cmdb",security(("bearer_auth"=[])))]
pub async fn ingest(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<SignedReport>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    writer(&s.db, org, u).await?;
    if b.payload_b64.len() > 1_000_000 {
        return Err(invalid("Report too large"));
    }
    let bytes = STANDARD
        .decode(b.payload_b64)
        .map_err(|_| invalid("Invalid payload encoding"))?;
    let sig = STANDARD
        .decode(b.signature_b64)
        .ok()
        .and_then(|v| Signature::from_slice(&v).ok())
        .ok_or_else(|| invalid("Invalid report signature"))?;
    let mut tx = s.db.begin().await?;
    check_host(&mut tx, org, id).await?;
    let key:Vec<u8>=sqlx::query_scalar("SELECT public_key FROM cmdb_process_observers WHERE organization_id=$1 AND ci_id=$2 FOR SHARE").bind(org).bind(id).fetch_optional(&mut *tx).await?.ok_or_else(||invalid("Enroll the host observer first"))?;
    let material: [u8; 32] = key
        .as_slice()
        .try_into()
        .map_err(|_| invalid("Invalid stored key"))?;
    VerifyingKey::from_bytes(&material)
        .and_then(|vk| vk.verify_strict(&bytes, &sig))
        .map_err(|_| AppError::Forbidden("Signature does not match the enrolled host".into()))?;
    let mut report: HostReport =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid host report schema"))?;
    if report.schema != 1
        || report.org_id != org
        || report.ci_id != id
        || report.listeners.len() > 4096
        || report.observed_at > Utc::now() + chrono::Duration::minutes(5)
    {
        return Err(invalid("Report scope, timestamp or listener count invalid"));
    }
    for l in &mut report.listeners {
        if !valid_binary(&l.binary) || !valid_protocol(&l.protocol) || l.port == 0 || l.pid == 0 {
            return Err(invalid("Invalid observed listener"));
        }
        l.address = l
            .address
            .parse::<IpAddr>()
            .map_err(|_| invalid("Invalid listener IP"))?
            .to_string()
    }
    let digest = hex::encode(Sha256::digest(&bytes));
    let stored:String=sqlx::query_scalar("INSERT INTO cmdb_process_observations(organization_id,ci_id,report_id,observed_at,key_fingerprint,digest,recorded_by,complete,listeners)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(organization_id,ci_id,report_id) DO UPDATE SET digest=cmdb_process_observations.digest RETURNING digest").bind(org).bind(id).bind(report.report_id).bind(report.observed_at).bind(hex::encode(Sha256::digest(key))).bind(&digest).bind(u).bind(report.complete).bind(json!(report.listeners)).fetch_one(&mut *tx).await?;
    if stored != digest {
        return Err(AppError::Conflict(
            "Report ID already contains different observations".into(),
        ));
    }
    tx.commit().await?;
    Ok(Json(
        json!({"data":{"report_id":report.report_id,"verified":true}}),
    ))
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cis/{ci_id}/process-observations",params(("org_id"=Uuid,Path,description="Environment organization"),("ci_id"=Uuid,Path,description="Host CI")),responses((status=200,description="Latest authenticated observation for an accessible host, or null")),tag="cmdb",security(("bearer_auth"=[])))]
pub async fn observations(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    if sqlx::query_scalar::<_, bool>("SELECT current_schema()='cmdb_scoped'")
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(AppError::Forbidden(
            "Host-wide observations require whole-environment access".into(),
        ));
    }
    check_host(&mut tx, org, id).await?;
    let r:Option<Value>=sqlx::query_scalar("SELECT to_jsonb(o)-'digest' FROM cmdb_process_observations o WHERE organization_id=$1 AND ci_id=$2 ORDER BY observed_at DESC,received_at DESC,report_id LIMIT 1").bind(org).bind(id).fetch_optional(&mut *tx).await?;
    Ok(Json(json!({"data":r})))
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/services/{id}/process-instances",params(("org_id"=Uuid,Path,description="Environment organization"),("id"=Uuid,Path,description="Template or deployment")),responses((status=200,description="Expected and observed host service instances for the pinned deployment revision")),tag="cmdb",security(("bearer_auth"=[])))]
pub async fn instances(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Query(page): Query<crate::utils::pagination::PageQuery>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let bounds = page.resolve(30, 100);
    let result: Option<(i64, Value)> = sqlx::query_as(include_str!("process_instances.sql"))
        .bind(org)
        .bind(id)
        .bind(bounds.limit)
        .bind(bounds.offset)
        .fetch_optional(&mut *tx)
        .await?;
    let (n, data) = result.ok_or_else(missing)?;
    Ok(Json(
        json!({"data":data,"meta":crate::utils::pagination::page_meta_json(n,&bounds)}),
    ))
}
