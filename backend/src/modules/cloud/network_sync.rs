//! Provider registration evidence, immutable ACK target identity and CMDB projection.
use super::{
    adapters::DiscoveredResource,
    relation_sync::{ReconciliationRun, RegionCoverage},
};
use crate::{error::AppResult, modules::k8s::pipeline::AckNetworkScope};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool, Row};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use uuid::Uuid;

pub(crate) async fn record_cluster(
    db: &PgPool,
    org: Uuid,
    account: Uuid,
    ack: &AckNetworkScope<'_>,
    rows: &[Value],
    complete: bool,
) -> AppResult<()> {
    if ack.cluster_id.is_empty() || ack.region.is_empty() || ack.vpc.is_empty() {
        return Ok(());
    }
    let mut tx = db.begin().await?;
    if !collector_active(&mut tx, org, account, ack.generation).await? {
        return Ok(());
    }
    lock_region(&mut tx, org, account, ack.region).await?;
    if region_already_processed(&mut tx, org, account, ack.region, ack.generation, None).await? {
        return Ok(());
    }
    let result=sqlx::query("INSERT INTO ci_network_cluster_scans VALUES($1,$2,$3,$4,$5,$6,$7)
        ON CONFLICT(organization_id,account_id,cluster_id) DO UPDATE SET region=excluded.region,vpc_id=excluded.vpc_id,generation=excluded.generation,complete=excluded.complete
        WHERE ci_network_cluster_scans.generation<excluded.generation")
        .bind(org).bind(account).bind(ack.region).bind(ack.vpc).bind(ack.cluster_id).bind(ack.generation).bind(complete).execute(&mut *tx).await?;
    if result.rows_affected() == 0 {
        return Ok(());
    }
    let updated=sqlx::query("INSERT INTO ci_network_k8s_identities(organization_id,account_id,cluster_id,ci_id,uid,kind,ips,instance_id,generation,active)
        SELECT $1,$2,$3,c.id,x.uid,x.kind,ARRAY(SELECT z::inet FROM jsonb_array_elements_text(x.ips) z),x.instance_id,$4,x.active
        FROM jsonb_to_recordset($5) x(native text,kind text,uid text,ips jsonb,instance_id text,active bool)
        JOIN cis c ON c.organization_id=$1 AND c.cloud_account_id=$2 AND c.cloud_resource_id=x.native AND c.deleted_at IS NULL
        JOIN ci_types t ON t.id=c.ci_type_id AND t.organization_id IS NULL AND t.name='k8s_'||x.kind
        ON CONFLICT(organization_id,account_id,cluster_id,ci_id) DO UPDATE SET uid=excluded.uid,ips=excluded.ips,instance_id=excluded.instance_id,
        active=excluded.active,generation=excluded.generation").bind(org).bind(account).bind(ack.cluster_id).bind(ack.generation)
        .bind(json!(rows)).execute(&mut *tx).await?.rows_affected();
    if complete && updated == rows.len() as u64 {
        sqlx::query("UPDATE ci_network_k8s_identities SET active=false WHERE organization_id=$1 AND account_id=$2 AND cluster_id=$3 AND generation<$4 AND active")
            .bind(org).bind(account).bind(ack.cluster_id).bind(ack.generation).execute(&mut *tx).await?;
    } else {
        sqlx::query("UPDATE ci_network_cluster_scans SET complete=false WHERE organization_id=$1 AND account_id=$2 AND cluster_id=$3")
            .bind(org).bind(account).bind(ack.cluster_id).execute(&mut *tx).await?;
    }
    sqlx::query("SELECT ci_expire_replaced_network_targets($1,$2,$3)")
        .bind(org)
        .bind(account)
        .bind(ack.cluster_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
async fn collector_active(
    conn: &mut PgConnection,
    org: Uuid,
    account: Uuid,
    g: i64,
) -> AppResult<bool> {
    let enabled: Option<bool> = sqlx::query_scalar(
        "SELECT coalesce(config->'lb_backend_discovery'='true'::jsonb,false)
        FROM cloud_accounts WHERE id=$2 AND organization_id=$1 AND deleted_at IS NULL AND provider='alibaba' FOR SHARE",
    )
    .bind(org)
    .bind(account)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(enabled==Some(true) && !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM ci_network_withdrawals WHERE account_id=$1 AND generation>=$2)")
        .bind(account).bind(g).fetch_one(&mut *conn).await?)
}
async fn lock_region(
    conn: &mut PgConnection,
    org: Uuid,
    account: Uuid,
    region: &str,
) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("net/{org}/{account}/{region}"))
        .execute(conn)
        .await?;
    Ok(())
}

async fn region_already_processed(
    conn: &mut PgConnection,
    org: Uuid,
    account: Uuid,
    region: &str,
    generation: i64,
    run: Option<Uuid>,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT FROM ci_network_region_runs WHERE organization_id=$1 AND account_id=$2 AND region=$3 AND (generation>=$4 OR run_id=$5))
        OR EXISTS(SELECT FROM ci_network_lb_scans WHERE organization_id=$1 AND account_id=$2 AND region=$3 AND generation>=$4)")
        .bind(org).bind(account).bind(region).bind(generation).bind(run).fetch_one(conn).await?)
}

#[derive(Clone)]
struct Endpoint {
    ci: Uuid,
    model: Uuid,
    vpc: String,
    instance: Option<String>,
    ips: Vec<String>,
}
#[derive(Clone)]
struct KubeEndpoint {
    ci: Uuid,
    model: Uuid,
    uid: String,
    node: bool,
    instance: Option<String>,
}
struct Resolver {
    native: HashMap<(String, String), Endpoint>,
    enis: HashMap<(String, String), Vec<Endpoint>>,
    kube: HashMap<(String, String), Vec<KubeEndpoint>>,
    kube_unconfirmed: HashSet<String>,
    ack_list_complete: bool,
    enis_complete: bool,
    definitions: HashMap<Uuid, Uuid>,
}
fn string(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").trim().to_owned()
}
fn normal_ip(v: &str) -> Option<String> {
    v.trim().parse::<IpAddr>().ok().map(|i| i.to_string())
}
impl Resolver {
    async fn load(
        conn: &mut PgConnection,
        org: Uuid,
        account: Uuid,
        g: i64,
        cov: &RegionCoverage,
        resources: &[DiscoveredResource],
        ack_list_ok: bool,
    ) -> AppResult<Self> {
        let mut s = Self {
            native: HashMap::new(),
            enis: HashMap::new(),
            kube: HashMap::new(),
            kube_unconfirmed: HashSet::new(),
            ack_list_complete: false,
            enis_complete: cov.enis_complete,
            definitions: HashMap::new(),
        };
        let recent: HashMap<_, _> = resources
            .iter()
            .filter(|r| r.region.as_ref() == Some(&cov.region))
            .map(|r| (r.cloud_resource_id.as_str(), r))
            .collect();
        for row in sqlx::query("SELECT c.id,c.ci_type_id,c.cloud_resource_id,t.name,c.meta FROM cis c JOIN ci_types t ON t.id=c.ci_type_id AND t.organization_id IS NULL
            WHERE c.organization_id=$1 AND c.cloud_account_id=$2 AND c.cloud_region=$3 AND c.deleted_at IS NULL AND c.lifecycle_state::text NOT IN ('retired','terminated')
            AND t.name IN ('cloud_eni','cloud_instance','cloud_lb')").bind(org).bind(account).bind(&cov.region).fetch_all(&mut *conn).await? {
            let Some(native)=row.get::<Option<String>,_>("cloud_resource_id") else{continue};let kind:String=row.get("name");let meta:Value=row.get("meta");
            let raw=recent.get(native.as_str()).map(|r|&r.meta);
            if raw.is_none() && ((kind=="cloud_instance" && cov.instances_complete) || (kind=="cloud_eni" && cov.enis_complete)) {continue;}
            let m=raw.unwrap_or(&meta);
            let ep=Endpoint{ci:row.get("id"),model:row.get("ci_type_id"),vpc:string(m,"vpc_id"),instance:m["instance_id"].as_str().map(str::to_owned),
                ips:m["private_ips"].as_array().into_iter().flatten().filter_map(|v|normal_ip(v.as_str()?)).collect()};
            if kind=="cloud_eni" && raw.is_some() {for ip in &ep.ips{s.enis.entry((ep.vpc.clone(),ip.clone())).or_default().push(ep.clone());}}
            s.native.insert((kind,native),ep);
        }
        for row in sqlx::query("SELECT d.dst_ci_type_id,d.id FROM ci_object_associations d JOIN ci_association_kinds k ON k.id=d.association_kind_id
            JOIN ci_types lb ON lb.id=d.src_ci_type_id WHERE d.organization_id IS NULL AND k.organization_id IS NULL AND k.name='registered_backend' AND lb.name='cloud_lb' AND lb.organization_id IS NULL")
            .fetch_all(&mut *conn).await?{s.definitions.insert(row.get(0),row.get(1));}
        let scans:HashSet<String>=sqlx::query_scalar("SELECT cluster_id FROM ci_network_cluster_scans WHERE organization_id=$1 AND account_id=$2 AND region=$3 AND generation=$4 AND complete")
            .bind(org).bind(account).bind(&cov.region).bind(g).fetch_all(&mut *conn).await?.into_iter().collect();
        let mut expected: HashMap<String, Vec<String>> = HashMap::new();
        let mut listed = ack_list_ok;
        for r in resources
            .iter()
            .filter(|r| r.resource_type == "k8s_cluster")
        {
            if r.region.is_none() {
                listed = false;
                continue;
            }
            if r.region.as_ref() != Some(&cov.region) {
                continue;
            }
            let vpc = string(&r.meta, "vpc_id");
            let id = string(&r.meta, "cluster_id");
            if id.is_empty() || vpc.is_empty() {
                listed = false;
            }
            expected.entry(vpc).or_default().push(id);
        }
        s.ack_list_complete = listed;
        for (vpc, ids) in expected {
            if !ids.iter().all(|id| scans.contains(id)) {
                s.kube_unconfirmed.insert(vpc);
            }
        }
        for row in sqlx::query("SELECT s.vpc_id,i.ci_id,i.uid,i.instance_id,i.kind,c.ci_type_id,host(ip) addr
            FROM ci_network_k8s_identities i JOIN ci_network_cluster_scans s USING(organization_id,account_id,cluster_id)
            JOIN cis c ON c.id=i.ci_id AND c.organization_id=i.organization_id AND c.cloud_account_id=i.account_id AND c.deleted_at IS NULL AND c.lifecycle_state::text NOT IN ('retired','terminated') CROSS JOIN unnest(i.ips) ip
            WHERE s.organization_id=$1 AND s.account_id=$2 AND s.region=$3 AND s.generation=$4 AND i.generation=$4 AND i.active AND s.complete
              AND NOT EXISTS(SELECT 1 FROM ci_network_k8s_identities other WHERE other.organization_id=i.organization_id AND other.account_id=i.account_id
                AND other.ci_id=i.ci_id AND other.active AND (other.uid,other.cluster_id)<>(i.uid,i.cluster_id))")
            .bind(org).bind(account).bind(&cov.region).bind(g).fetch_all(conn).await?{
            let vpc:String=row.get("vpc_id");let node:bool=row.get::<String,_>("kind")=="node";let instance:Option<String>=row.get("instance_id");
            if node && !instance.as_ref().is_some_and(|id|recent.get(id.as_str()).is_some_and(|r|r.resource_type=="instance") && s.native.get(&("cloud_instance".into(),id.clone())).is_some_and(|ep|ep.vpc==vpc)){continue}
            s.kube.entry((vpc,row.get("addr"))).or_default().push(KubeEndpoint{ci:row.get("ci_id"),model:row.get("ci_type_id"),uid:row.get("uid"),node,instance});
        }
        Ok(s)
    }
    fn resolve(&self, vpc: &str, m: &Member) -> Result<Matched, &'static str> {
        let id = &m.target_id;
        if m.target_type == "ecs" {
            let ep = self
                .native
                .get(&("cloud_instance".into(), id.clone()))
                .ok_or("target_missing")?;
            if !vpc.is_empty() && ep.vpc != vpc {
                return Err("vpc_mismatch");
            }
            return Ok(Matched::native(ep));
        }
        if !matches!(m.target_type.as_str(), "eni" | "ip") {
            return Err("unsupported_target_type");
        }
        if vpc.is_empty() {
            return Err("vpc_unknown");
        }
        let explicit_eni = if m.target_type == "eni" {
            let eni = self
                .native
                .get(&("cloud_eni".into(), id.clone()))
                .ok_or("target_missing")?;
            if eni.vpc != vpc {
                return Err("vpc_mismatch");
            }
            Some(eni)
        } else {
            None
        };
        let Some(ip) = m.ip.as_ref().cloned().or_else(|| normal_ip(id)) else {
            return explicit_eni.map(Matched::native).ok_or("address_missing");
        };
        let key = (vpc.to_owned(), ip);
        let interfaces = self.enis.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        if interfaces.len() > 1 {
            return Err("ambiguous_address");
        }
        if let Some(eni) = explicit_eni {
            if !self.enis_complete || interfaces.first().is_none_or(|n| n.ci != eni.ci) {
                // The ENI itself has an explicit stable ID; its Pod mapping is unverified.
                return Ok(Matched::native(eni));
            }
        }
        if self.ack_list_complete && !self.kube_unconfirmed.contains(vpc) {
            let candidates = self.kube.get(&key).map(Vec::as_slice).unwrap_or(&[]);
            if candidates.len() > 1 {
                return Err("ambiguous_address");
            }
            if let Some(k) = candidates.first() {
                if k.node
                    && interfaces
                        .first()
                        .is_some_and(|eni| eni.instance.as_ref() != k.instance.as_ref())
                {
                    return Err("identity_conflict");
                }
                return Ok(Matched {
                    ci: k.ci,
                    model: k.model,
                    uid: Some(k.uid.clone()),
                    infra: interfaces.first().map(|e| e.ci),
                });
            }
        }
        if let Some(eni) = explicit_eni {
            return Ok(Matched::native(eni));
        }
        if self.enis_complete {
            if let Some(eni) = interfaces.first() {
                return Ok(Matched::native(eni));
            }
        }
        Err("address_unconfirmed")
    }
}
struct Matched {
    ci: Uuid,
    model: Uuid,
    uid: Option<String>,
    infra: Option<Uuid>,
}
impl Matched {
    fn native(e: &Endpoint) -> Self {
        Self {
            ci: e.ci,
            model: e.model,
            uid: None,
            infra: None,
        }
    }
}

#[derive(serde::Deserialize, Clone)]
struct Member {
    target_type: String,
    target_id: String,
    group_id: String,
    group_kind: String,
    #[serde(rename = "server_ip", default)]
    ip: Option<String>,
    port: Option<i32>,
    weight: Option<i32>,
    role: Option<String>,
    status: Option<String>,
    health: Option<String>,
    #[serde(default)]
    bindings: Vec<Value>,
}
fn permits_status(v: Option<&str>) -> bool {
    v.is_none_or(|s| {
        s.is_empty()
            || matches!(
                s.to_ascii_lowercase().as_str(),
                "active"
                    | "running"
                    | "available"
                    | "normal"
                    | "inuse"
                    | "enabled"
                    | "established"
                    | "associated"
            )
    })
}
fn forwarding(m: &Member) -> bool {
    m.weight.is_none_or(|w| w > 0)
        && permits_status(m.status.as_deref())
        && m.bindings.iter().any(|b| {
            matches!(b["kind"].as_str(), Some("listener" | "rule"))
                && b["weight"].as_i64().is_none_or(|w| w > 0)
                && permits_status(b["status"].as_str())
                && permits_status(b["rule_status"].as_str())
                && (b["listener_id"].as_str().is_some_and(|v| !v.is_empty())
                    || b["listener_port"].as_i64().is_some_and(|p| p > 0))
        })
}

pub(crate) async fn reconcile_network(
    db: &PgPool,
    ReconciliationRun {
        org,
        account,
        run,
        generation: g,
    }: ReconciliationRun,
    cov: &RegionCoverage,
    resources: &[DiscoveredResource],
    writes_ok: bool,
    ack_ok: bool,
) -> AppResult<()> {
    let mut tx = db.begin().await?;
    if !collector_active(&mut tx, org, account, g).await? {
        return Ok(());
    }
    lock_region(&mut tx, org, account, &cov.region).await?;
    // An older in-flight run must not resurrect an LB after a newer successful empty listing.
    if region_already_processed(&mut tx, org, account, &cov.region, g, Some(run)).await? {
        return Ok(());
    }
    let resolver = Resolver::load(&mut tx, org, account, g, cov, resources, ack_ok).await?;
    let mut region_complete =
        writes_ok && cov.clbs_complete && cov.alb_complete && cov.nlb_complete;
    let mut checked_lbs = HashSet::new();
    let mut complete_lbs = HashSet::new();
    let mut seen = HashSet::new();
    let mut listed_lbs = HashSet::new();
    for r in resources
        .iter()
        .filter(|r| r.region.as_ref() == Some(&cov.region) && r.resource_type == "load_balancer")
    {
        checked_lbs.insert(&r.cloud_resource_id);
        let Some(lb) = resolver
            .native
            .get(&("cloud_lb".into(), r.cloud_resource_id.clone()))
        else {
            region_complete = false;
            continue;
        };
        listed_lbs.insert(lb.ci);
        let raw = &r.meta["lb_backend_inventory"];
        let product = string(&r.meta, "lb_type");
        if !matches!(product.as_str(), "clb" | "alb" | "nlb") {
            region_complete = false;
            continue;
        }
        seen.insert(lb.ci);
        let mut complete = writes_ok && raw["complete"] == true;
        let mut members = BTreeMap::new();
        if let Some(records) = raw["members"].as_array() {
            for v in records {
                let Ok(mut m) = serde_json::from_value::<Member>(v.clone()) else {
                    complete = false;
                    continue;
                };
                m.target_type.make_ascii_lowercase();
                m.ip = m.ip.as_deref().and_then(normal_ip).or_else(|| {
                    if m.target_type == "ip" {
                        normal_ip(&m.target_id)
                    } else {
                        None
                    }
                });
                if m.group_id.is_empty() || (m.target_id.is_empty() && m.ip.is_none()) {
                    complete = false;
                    continue;
                }
                let key = json!([
                    m.group_kind,
                    m.group_id,
                    m.target_type,
                    m.target_id,
                    m.ip,
                    m.port,
                    m.role
                ])
                .to_string();
                let entry = members.entry(key).or_insert_with(|| {
                    let mut v = m.clone();
                    v.bindings.clear();
                    v
                });
                for b in m.bindings {
                    // Retain routing hosts and paths; omit header, cookie and authentication values.
                    let mut safe = serde_json::Map::new();
                    for k in [
                        "kind",
                        "listener_id",
                        "protocol",
                        "listener_port",
                        "rule_id",
                        "weight",
                        "status",
                        "backend_port",
                        "rule_status",
                        "condition_types",
                        "hosts",
                        "paths",
                    ] {
                        if let Some(v) = b.get(k) {
                            safe.insert(k.into(), v.clone());
                        }
                    }
                    safe.insert("current".into(), json!(true));
                    let b = Value::Object(safe);
                    if !entry.bindings.contains(&b) {
                        entry.bindings.push(b)
                    }
                }
            }
        } else {
            complete = false
        }
        let mut issues: Vec<_> = raw["issues"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|s| s.chars().take(180).collect::<String>())
            .take(40)
            .collect();
        if raw.is_null() {
            issues.push("Backend registration detail unavailable".into());
        }
        region_complete &= complete;
        if complete {
            complete_lbs.insert(&r.cloud_resource_id);
        }
        apply_lb(
            &mut tx,
            &resolver,
            org,
            account,
            run,
            g,
            lb.ci,
            &cov.region,
            &lb.vpc,
            &product,
            complete,
            &members,
            json!(issues),
        )
        .await?;
    }
    // Regional enumeration gaps make a retained registration stale for forwarding.
    // An LB that is listed without its detail payload also has only partial coverage.
    for row in sqlx::query("SELECT lb_ci_id,product,vpc_id FROM ci_network_lb_scans WHERE organization_id=$1 AND account_id=$2 AND region=$3 AND generation<$4")
        .bind(org).bind(account).bind(&cov.region).bind(g).fetch_all(&mut *tx).await? {
        let lb = row.get("lb_ci_id");
        if seen.contains(&lb) {continue;}
        let product:String=row.get("product");
        let complete = writes_ok && !listed_lbs.contains(&lb) && match product.as_str(){"clb"=>cov.clbs_complete,"alb"=>cov.alb_complete,"nlb"=>cov.nlb_complete,_=>false};
        let issues = if complete {json!([])}else{json!(["Load balancer registration coverage incomplete"])};
        apply_lb(&mut tx,&resolver,org,account,run,g,lb,&cov.region,row.get::<Option<String>,_>("vpc_id").as_deref().unwrap_or(""),&product,complete,&BTreeMap::new(),issues).await?;
    }
    let checked_count = i32::try_from(checked_lbs.len()).map_err(|_| {
        crate::error::AppError::Validation("Regional LB count exceeds supported range".into())
    })?;
    sqlx::query("INSERT INTO ci_network_region_runs(organization_id,account_id,region,run_id,generation,complete,checked_lbs,complete_lbs,checked_at)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,clock_timestamp())")
        .bind(org).bind(account).bind(&cov.region).bind(run).bind(g).bind(region_complete)
        .bind(checked_count).bind(complete_lbs.len() as i32).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn apply_lb(
    conn: &mut PgConnection,
    resolver: &Resolver,
    org: Uuid,
    account: Uuid,
    run: Uuid,
    g: i64,
    lb: Uuid,
    region: &str,
    vpc: &str,
    product: &str,
    complete: bool,
    members: &BTreeMap<String, Member>,
    issues: Value,
) -> AppResult<()> {
    let scan=sqlx::query("INSERT INTO ci_network_lb_scans(organization_id,account_id,lb_ci_id,region,vpc_id,product,generation,run_id,complete,issues)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT(lb_ci_id) DO UPDATE SET vpc_id=excluded.vpc_id,product=excluded.product,
        generation=excluded.generation,run_id=excluded.run_id,complete=excluded.complete,issues=excluded.issues,observed_at=now()
        WHERE ci_network_lb_scans.generation<excluded.generation AND ci_network_lb_scans.organization_id=excluded.organization_id
        AND ci_network_lb_scans.account_id=excluded.account_id")
        .bind(org).bind(account).bind(lb).bind(region).bind(vpc).bind(product).bind(g).bind(run).bind(complete).bind(issues).execute(&mut *conn).await?;
    if scan.rows_affected() == 0 {
        return Ok(());
    }
    let mut rows = Vec::new();
    let mut observations = BTreeMap::new();
    let mut pending = Vec::new();
    let incomplete_identities = !resolver.ack_list_complete
        || resolver.kube_unconfirmed.contains(vpc)
        || !resolver.enis_complete;
    let previous_kube: HashSet<String> = if incomplete_identities {
        sqlx::query_scalar("SELECT member_key FROM ci_network_members WHERE lb_ci_id=$1 AND target_uid IS NOT NULL AND status<>'withdrawn'")
            .bind(lb).fetch_all(&mut *conn).await?.into_iter().collect()
    } else {
        HashSet::new()
    };
    for (key, m) in members {
        let mut resolved = resolver.resolve(vpc, m);
        if previous_kube.contains(key)
            && !matches!(&resolved,Ok(target) if target.uid.is_some())
            && !matches!(
                &resolved,
                Err("vpc_mismatch" | "ambiguous_address" | "identity_conflict")
            )
        {
            // A partial ACK/ENI listing cannot prove that a known Pod became an infrastructure target.
            resolved = Err("identity_partial");
        }
        let (target, infra, uid, reason) = match &resolved {
            Ok(e) if resolver.definitions.contains_key(&e.model) => {
                observations.insert(e.ci,json!({"definition_id":resolver.definitions[&e.model],"src_ci_id":lb,"dst_ci_id":e.ci,"source_resource_id":lb.to_string(),"target_resource_id":e.ci.to_string()}));
                (Some(e.ci), e.infra, e.uid.as_deref(), "resolved")
            }
            Ok(_) => (None, None, None, "model_missing"),
            Err(problem) => (None, None, None, *problem),
        };
        if target.is_none() {
            pending.push(json!({"src_ci_id":lb,"source_resource_id":lb.to_string(),"target_resource_id":key,"reason":reason}));
        }
        rows.push(json!({"member_key":key,"group_id":m.group_id,"group_kind":m.group_kind,"target_type":m.target_type,
            "target_id":m.target_id,"server_ip":m.ip,"port":m.port,"weight":m.weight,"role":m.role,"registration_status":m.status,
            "health":m.health,"bindings":m.bindings,"target_ci_id":target,"infra_ci_id":infra,"target_uid":uid,
            "resolution":reason,"forwarding":target.is_some()&&forwarding(m)}));
    }
    let source = format!("aliyun/{account}/{region}/registrations/{lb}");
    // Omitted members survive a partial scan. Keep old routing observations available
    // for inspection while explicitly removing their eligibility for forwarding traversal.
    sqlx::query(include_str!("network_members_upsert.sql"))
        .bind(lb)
        .bind(g)
        .bind(run)
        .bind(json!(rows))
        .bind(complete)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE ci_network_members SET status=CASE WHEN $3 THEN 'withdrawn' ELSE 'review' END,forwarding=false
        WHERE lb_ci_id=$1 AND generation<$2 AND status<>'withdrawn'").bind(lb).bind(g).bind(complete).execute(&mut *conn).await?;
    // Unresolved current members with earlier evidence retain only an unverified
    // witness on a partial scan; they never contribute to configured-forwarding totals.
    let mut wanted: Vec<Value> = observations.into_values().collect();
    wanted.extend(pending);
    sqlx::query("SELECT ci_reconcile_relations($1,$2,$3,'lb_backend_inventory',$4,$5,$6,$7,$8)")
        .bind(org)
        .bind(account)
        .bind(&source)
        .bind(region)
        .bind(run)
        .bind(g)
        .bind(complete)
        .bind(json!(wanted))
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE ci_network_members m SET edge_id=e.id FROM ci_instance_associations e JOIN ci_object_associations d ON d.id=e.object_association_id
        JOIN ci_association_kinds k ON k.id=d.association_kind_id AND k.name='registered_backend' AND k.organization_id IS NULL
        WHERE e.organization_id=$1 AND e.src_ci_id=$2 AND e.dst_ci_id=m.target_ci_id AND m.lb_ci_id=$2 AND m.generation=$3 AND m.resolution='resolved'")
        .bind(org).bind(lb).bind(g).execute(&mut *conn).await?;
    if complete {
        let retired:Vec<Uuid>=sqlx::query_scalar("SELECT w.edge_id FROM ci_relation_evidence w JOIN ci_instance_associations e ON e.id=w.edge_id
            WHERE w.source_key=$3 AND e.organization_id=$1 AND e.src_ci_id=$2 AND NOT EXISTS(
              SELECT 1 FROM ci_network_members m WHERE m.lb_ci_id=$2 AND m.edge_id=e.id AND m.status<>'withdrawn')")
            .bind(org).bind(lb).bind(&source).fetch_all(&mut *conn).await?;
        for edge in retired {
            sqlx::query("SELECT ci_withdraw_relation($1,$2,$3,NULL)")
                .bind(org)
                .bind(edge)
                .bind(&source)
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(kind: &str, id: &str, meta: Value) -> DiscoveredResource {
        DiscoveredResource {
            cloud_resource_id: id.into(),
            resource_name: id.into(),
            resource_type: kind.into(),
            region: Some("east".into()),
            tags: json!({}),
            meta,
        }
    }
    fn member(group: &str, kind: &str, id: &str, ip: Option<&str>, route: &str) -> Value {
        json!({"target_type":kind,"target_id":id,"server_ip":ip,"group_id":group,"group_kind":"server_group",
            "port":80,"weight":100,"bindings":[{"kind":route,"listener_id":"listener-a","secret_condition":"private"}]})
    }
    async fn ci(db: &PgPool, org: Uuid, acct: Uuid, model: &str, key: &str, vpc: &str) -> Uuid {
        sqlx::query_scalar("INSERT INTO cis(organization_id,cloud_account_id,ci_type_id,name,cloud_resource_id,cloud_region,meta)
            SELECT $1,$2,id,$4,$4,'east',jsonb_build_object('vpc_id',$5::text) FROM ci_types WHERE organization_id IS NULL AND name=$3 RETURNING id")
            .bind(org).bind(acct).bind(model).bind(key).bind(vpc).fetch_one(db).await.unwrap()
    }
    #[test]
    fn only_current_positive_listener_or_rule_configuration_forwards() {
        let mut m: Member =
            serde_json::from_value(member("test", "ecs", "i-1", None, "rule")).unwrap();
        assert!(forwarding(&m));
        m.bindings[0]["rule_status"] = json!("Deleting");
        assert!(!forwarding(&m));
        m.bindings[0]["rule_status"] = json!("Available");
        m.bindings[0]["weight"] = json!(0);
        assert!(!forwarding(&m));
        m.bindings[0]["weight"] = json!(1);
        m.status = Some("Draining".into());
        assert!(!forwarding(&m));
        m.status = None;
        m.weight = Some(0);
        assert!(!forwarding(&m));
        m.weight = Some(100);
        m.bindings[0]["kind"] = json!("mirror");
        assert!(!forwarding(&m));
    }
    #[tokio::test]
    async fn postgres_network_registration_scope_and_uid() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            return;
        };
        let db = PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let org = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations(id,name,slug) VALUES($1,'Network QA',$2)")
            .bind(org)
            .bind(org.to_string())
            .execute(&db)
            .await
            .unwrap();
        let acct:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc,config) VALUES($1,'qa','alibaba','fixture','{\"lb_backend_discovery\":true}') RETURNING id")
            .bind(org).fetch_one(&db).await.unwrap();
        let other:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'other','alibaba','fixture') RETURNING id")
            .bind(org).fetch_one(&db).await.unwrap();
        let lb = ci(&db, org, acct, "cloud_lb", "lb", "vpc").await;
        let ecs = ci(&db, org, acct, "cloud_instance", "i-1", "vpc").await;
        ci(&db, org, acct, "cloud_instance", "i-mirror", "vpc").await;
        ci(&db, org, other, "cloud_instance", "i-other", "vpc").await;
        ci(&db, org, acct, "cloud_instance", "i-elsewhere", "vpc-2").await;
        let eni = ci(&db, org, acct, "cloud_eni", "eni-1", "vpc").await;
        let pod = ci(&db, org, acct, "k8s_pod", "pod", "vpc").await;
        let node = ci(&db, org, acct, "k8s_node", "node", "vpc").await;
        ci(&db, org, acct, "k8s_pod", "hostnetwork", "vpc").await;
        let network = RegionCoverage {
            region: "east".into(),
            enis_complete: true,
            instances_complete: true,
            alb_complete: true,
            clbs_complete: true,
            nlb_complete: true,
            ..RegionCoverage::default()
        };
        let rows = |uid: &str| {
            vec![
                json!({"native":"pod","kind":"pod","uid":uid,"ips":["10.2.1.2"],"active":true}),
                json!({"native":"hostnetwork","kind":"pod","uid":"host","ips":["10.2.1.3"],"active":false}),
                json!({"native":"node","kind":"node","uid":"nodeuid","ips":["10.2.1.3"],"instance_id":"i-1","active":true}),
            ]
        };
        let ack = |g| AckNetworkScope {
            cluster_id: "ack",
            vpc: "vpc",
            region: "east",
            generation: g,
        };
        let m = vec![
            member("ecs", "ecs", "i-1", Some("10.2.1.2"), "listener"),
            member("same-ecs", "ecs", "i-1", None, "mirror"),
            member("only-mirror", "ecs", "i-mirror", None, "mirror"),
            member("foreign", "ecs", "i-other", None, "listener"),
            member("vpc-mismatch", "ecs", "i-elsewhere", None, "listener"),
            member("pod", "eni", "eni-1", Some("10.2.1.2"), "rule"),
            member("node", "ip", "10.2.1.3", None, "listener"),
            member("unsupported", "eci", "eci-1", None, "listener"),
            member("disabled", "ecs", "i-1", None, "associated"),
        ];
        let inventory = |members: Vec<Value>, complete| {
            vec![
                resource(
                    "load_balancer",
                    "lb",
                    json!({"vpc_id":"vpc","lb_type":"alb","lb_backend_inventory":{"product":"alb","complete":complete,"members":members,"issues":[]}}),
                ),
                resource(
                    "eni",
                    "eni-1",
                    json!({"vpc_id":"vpc","private_ips":["10.2.1.2"],"instance_id":"i-1"}),
                ),
                resource("instance", "i-1", json!({"vpc_id":"vpc"})),
                resource("instance", "i-mirror", json!({"vpc_id":"vpc"})),
                resource("instance", "i-elsewhere", json!({"vpc_id":"vpc-2"})),
                resource(
                    "k8s_cluster",
                    "ack",
                    json!({"vpc_id":"vpc","cluster_id":"ack"}),
                ),
            ]
        };
        let run = |generation, items: Vec<DiscoveredResource>| {
            let db = &db;
            let network = &network;
            async move {
                reconcile_network(
                    db,
                    ReconciliationRun {
                        org,
                        account: acct,
                        run: Uuid::new_v4(),
                        generation: generation,
                    },
                    network,
                    &items,
                    true,
                    true,
                )
                .await
                .unwrap();
            }
        };
        let result = |group: &'static str| {
            let db = &db;
            async move {
                sqlx::query_scalar::<_,Value>("SELECT to_jsonb(m) FROM ci_network_members m WHERE m.lb_ci_id=$1 AND m.group_id=$2")
                .bind(lb).bind(group).fetch_one(db).await.unwrap()
            }
        };
        record_cluster(&db, org, acct, &ack(10), &rows("uid1"), true)
            .await
            .unwrap();
        run(10, inventory(m.clone(), true)).await;
        let p = result("pod").await;
        assert_eq!(
            (
                p["target_ci_id"].clone(),
                p["infra_ci_id"].clone(),
                p["target_uid"].clone()
            ),
            (json!(pod), json!(eni), json!("uid1"))
        );
        assert_eq!(result("ecs").await["target_ci_id"], json!(ecs));
        assert_eq!(
            result("ecs").await["edge_id"],
            result("same-ecs").await["edge_id"]
        );
        assert_eq!(result("node").await["target_ci_id"], json!(node));
        for group in [
            "only-mirror",
            "disabled",
            "unsupported",
            "foreign",
            "vpc-mismatch",
        ] {
            assert_eq!(result(group).await["forwarding"], false, "{group}");
        }
        assert_eq!(result("node").await["forwarding"], true);
        assert!(!p["bindings"].to_string().contains("private"));
        let ecs_edge: Uuid =
            serde_json::from_value(result("ecs").await["edge_id"].clone()).unwrap();
        sqlx::query("SELECT ci_observe_relation(organization_id,object_association_id,src_ci_id,dst_ci_id,'manual','manual',NULL,NULL,NULL,'{}') FROM ci_instance_associations WHERE id=$1")
            .bind(ecs_edge).execute(&db).await.unwrap();
        record_cluster(&db, org, acct, &ack(11), &rows("uid2"), false)
            .await
            .unwrap();
        assert_eq!(result("pod").await["resolution"], "identity_replaced");
        assert_eq!(result("pod").await["forwarding"], false);
        run(11, inventory(vec![m[0].clone()], false)).await;
        assert_eq!(result("ecs").await["forwarding"], true);
        assert_eq!(result("node").await["status"], "review");
        run(9, inventory(vec![], true)).await;
        assert_eq!(result("ecs").await["status"], "confirmed");
        let mut duplicate = rows("uid2");
        ci(&db, org, acct, "k8s_pod", "duplicate", "vpc").await;
        duplicate.push(
            json!({"native":"duplicate","kind":"pod","uid":"dup","ips":["10.2.1.2"],"active":true}),
        );
        record_cluster(&db, org, acct, &ack(12), &duplicate, true)
            .await
            .unwrap();
        run(12, inventory(m.clone(), true)).await;
        assert_eq!(result("pod").await["resolution"], "ambiguous_address");
        record_cluster(&db, org, acct, &ack(13), &rows("uid2"), true)
            .await
            .unwrap();
        run(13, inventory(m.clone(), true)).await;
        assert_eq!(result("pod").await["target_uid"], "uid2");
        let old_edge = result("pod").await["edge_id"].clone();
        // A successful LB listing plus a failed ACK listing cannot reassign the Pod to its ENI.
        run(14, inventory(m.clone(), true)).await;
        let uncertain = result("pod").await;
        assert_eq!(uncertain["resolution"], "identity_partial");
        assert_eq!(uncertain["forwarding"], false);
        assert_eq!(uncertain["edge_id"], old_edge);
        let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM ci_relation_pending WHERE organization_id=$1 AND reason='identity_partial')")
            .bind(org).fetch_one(&db).await.unwrap();
        assert!(pending);
        let mut moved = rows("uid2");
        moved[0]["ips"] = json!(["10.2.1.4"]);
        record_cluster(&db, org, acct, &ack(15), &moved, true)
            .await
            .unwrap();
        assert_eq!(result("pod").await["resolution"], "identity_replaced");
        run(15, inventory(vec![], true)).await;
        assert_eq!(result("ecs").await["status"], "withdrawn");
        let sources: Vec<String> =
            sqlx::query_scalar("SELECT source_key FROM ci_relation_evidence WHERE edge_id=$1")
                .bind(ecs_edge)
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(sources, ["manual"]);
        run(16, vec![]).await;
        let partial = RegionCoverage {
            region: "east".into(),
            clbs_complete: true,
            nlb_complete: true,
            ..RegionCoverage::default()
        };
        reconcile_network(
            &db,
            ReconciliationRun {
                org,
                account: acct,
                run: Uuid::new_v4(),
                generation: 17,
            },
            &partial,
            &[],
            true,
            true,
        )
        .await
        .unwrap();
        run(15, inventory(m, true)).await;
        let history:Vec<(i64,bool,i32,i32)>=sqlx::query_as("SELECT generation,complete,checked_lbs,complete_lbs FROM ci_network_region_runs WHERE organization_id=$1 AND account_id=$2 AND region='east' ORDER BY generation")
            .bind(org).bind(acct).fetch_all(&db).await.unwrap();
        assert_eq!(
            history,
            [
                (10, true, 1, 1),
                (11, false, 1, 0),
                (12, true, 1, 1),
                (13, true, 1, 1),
                (14, true, 1, 1),
                (15, true, 1, 1),
                (16, true, 0, 0),
                (17, false, 0, 0)
            ]
        );
        let without_detail = resource(
            "load_balancer",
            "lb",
            json!({"vpc_id":"vpc","lb_type":"alb"}),
        );
        run(18, vec![without_detail]).await;
        let coverage: (bool, Value) =
            sqlx::query_as("SELECT complete,issues FROM ci_network_lb_scans WHERE lb_ci_id=$1")
                .bind(lb)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            coverage,
            (false, json!(["Backend registration detail unavailable"]))
        );
        sqlx::query("UPDATE cloud_accounts SET config='{}' WHERE id=$1")
            .bind(acct)
            .execute(&db)
            .await
            .unwrap();
        run(19, vec![]).await;
        let latest: i64 = sqlx::query_scalar(
            "SELECT max(generation) FROM ci_network_region_runs WHERE account_id=$1",
        )
        .bind(acct)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(latest, 18);
    }
}
