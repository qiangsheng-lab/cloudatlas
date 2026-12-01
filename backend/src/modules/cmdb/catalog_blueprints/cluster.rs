use super::*;
use crate::modules::cmdb::template_revisions;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize, utoipa::ToSchema)]
pub struct ClusterName {
    name: String,
}
#[derive(Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub struct Module {
    key: String,
    name: String,
    service_revision_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    catalog_node_id: Option<Uuid>,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ClusterRevision {
    modules: Vec<Module>,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct NewDeployment {
    name: String,
    catalog_service_id: Uuid,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Target {
    id: Uuid,
    name: String,
    deployments: BTreeMap<String, Uuid>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    create_deployments: BTreeMap<String, NewDeployment>,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Batch {
    targets: Vec<Target>,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct Confirm {
    targets: Vec<Target>,
    operation_id: Uuid,
    fingerprint: String,
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/cluster-templates",params(("org_id"=Uuid,Path,description="Environment organization")),tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Cluster templates and eligible published service revisions")))]
pub async fn templates(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    // Blueprint metadata may identify deployments beyond a business reader's projection.
    let u = c.user_id()?;
    scoped_read::ensure_whole_environment(&s.db, u, org).await?;
    let data:Value=sqlx::query_scalar("SELECT jsonb_build_object('templates',coalesce((SELECT jsonb_agg(to_jsonb(t) ORDER BY name,id) FROM cmdb_cluster_templates t WHERE organization_id=$1),'[]'),
 'catalog_nodes',coalesce((SELECT jsonb_agg(jsonb_build_object('id',n.id,'name',n.name) ORDER BY n.name,n.id) FROM workspace_environments e JOIN cmdb_catalog_nodes n USING(workspace_id) WHERE e.organization_id=$1),'[]'),
 'logical_services',coalesce((SELECT jsonb_agg(jsonb_build_object('id',s.id,'name',s.name) ORDER BY s.name,s.id) FROM workspace_environments e JOIN workspace_services s USING(workspace_id) WHERE e.organization_id=$1),'[]'),
 'service_revisions',coalesce((SELECT jsonb_agg(jsonb_build_object('id',r.id,'name',coalesce(nullif(t.display_name,''),t.name),'revision',r.revision) ORDER BY t.name,r.revision DESC) FROM service_template_revisions r JOIN service_templates t ON (t.organization_id,t.id)=(r.organization_id,r.template_id) WHERE r.organization_id=$1 AND t.deleted_at IS NULL AND t.is_active),'[]'),
 'deployments',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'name',coalesce(nullif(display_name,''),name)) ORDER BY name,id) FROM services WHERE organization_id=$1 AND deleted_at IS NULL),'[]'))").bind(org).fetch_one(&s.db).await?;
    Ok(Json(json!({"data":data})))
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/cluster-templates",params(("org_id"=Uuid,Path,description="Environment organization")),tag="cmdb",security(("bearer_auth"=[])),request_body=ClusterName,responses((status=200,description="Created cluster template")))]
pub async fn create_template(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<ClusterName>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    writer(&s.db, org, u).await?;
    if !valid_name(&b.name) {
        return Err(invalid("Invalid cluster template name"));
    }
    let mut tx = s.db.begin().await?;
    let id:Uuid=sqlx::query_scalar("INSERT INTO cmdb_cluster_templates(organization_id,name) VALUES($1,$2) ON CONFLICT(organization_id,name) DO NOTHING RETURNING id").bind(org).bind(&b.name).fetch_optional(&mut *tx).await?.ok_or_else(||conflict("Cluster template name already exists"))?;
    audit(
        &mut tx,
        org,
        u,
        AuditTarget {
            kind: "cluster_template",
            id,
            name: &b.name,
        },
        "create",
        json!({"name":b.name}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id,"name":b.name}})))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/cluster-templates/{id}/revisions",params(("org_id"=Uuid,Path,description="Environment organization"),("id"=Uuid,Path,description="Template or deployment")),tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Immutable revisions and their current target clusters")))]
pub async fn revisions(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    scoped_read::ensure_whole_environment(&s.db, c.user_id()?, org).await?;
    let data:Value=sqlx::query_scalar("SELECT jsonb_build_object('revisions',coalesce((SELECT jsonb_agg(to_jsonb(r) ORDER BY revision DESC) FROM cmdb_cluster_template_revisions r WHERE r.template_id=t.id),'[]'),
 'instances',coalesce((SELECT jsonb_agg(jsonb_build_object('id',i.id,'name',i.name,'revision',r.revision,'deployments',coalesce((SELECT jsonb_object_agg(module_key,deployment_id) FROM cmdb_cluster_slots WHERE instance_id=i.id),'{}')) ORDER BY i.name,i.id)
 FROM cmdb_cluster_instances i JOIN cmdb_cluster_template_revisions r ON r.id=i.revision_id WHERE r.template_id=t.id),'[]'))
 FROM cmdb_cluster_templates t WHERE t.organization_id=$1 AND t.id=$2").bind(org).bind(id).fetch_optional(&s.db).await?.ok_or_else(absent)?;
    Ok(Json(json!({"data":data})))
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/cluster-templates/{id}/revisions",params(("org_id"=Uuid,Path,description="Environment organization"),("id"=Uuid,Path,description="Template or deployment")),tag="cmdb",security(("bearer_auth"=[])),request_body=ClusterRevision,responses((status=200,description="Published immutable module-to-service-revision composition")))]
pub async fn publish(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<ClusterRevision>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    writer(&s.db, org, u).await?;
    let mut seen = HashSet::new();
    if b.modules.is_empty()
        || b.modules.len() > 32
        || b.modules.iter().any(|m| {
            !valid_name(&m.name)
                || m.key.is_empty()
                || m.key.len() > 80
                || !m
                    .key
                    .bytes()
                    .all(|v| v.is_ascii_alphanumeric() || b"._-".contains(&v))
                || !seen.insert(&m.key)
        })
    {
        return Err(invalid(
            "Provide 1–32 named modules with distinct stable keys",
        ));
    }
    let mut tx = s.db.begin().await?;
    let name: String = sqlx::query_scalar(
        "SELECT name FROM cmdb_cluster_templates WHERE organization_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(absent)?;
    let required: BTreeSet<_> = b.modules.iter().map(|m| m.service_revision_id).collect();
    service_templates(&mut tx, org, &required).await?;
    let node_ids: BTreeSet<_> = b.modules.iter().filter_map(|m| m.catalog_node_id).collect();
    if !node_ids.is_empty() {
        let n:i64=sqlx::query_scalar("SELECT count(*) FROM workspace_environments e JOIN cmdb_catalog_nodes n USING(workspace_id) WHERE e.organization_id=$1 AND n.id=ANY($2)")
       .bind(org).bind(node_ids.iter().copied().collect::<Vec<_>>()).fetch_one(&mut *tx).await?;
        if n as usize != node_ids.len() {
            return Err(invalid("Catalog node unavailable in this workspace"));
        }
    }
    let modules = json!(b.modules);
    if let Some((rid,n,previous))=sqlx::query_as::<_,(Uuid,i32,Value)>("SELECT id,revision,modules FROM cmdb_cluster_template_revisions WHERE template_id=$1 ORDER BY revision DESC LIMIT 1").bind(id).fetch_optional(&mut *tx).await?{
 if previous==modules{return Ok(Json(json!({"data":{"id":rid,"revision":n,"created":false}})))}
 }
    let(rid,n):(Uuid,i32)=sqlx::query_as("INSERT INTO cmdb_cluster_template_revisions(organization_id,template_id,revision,modules,published_by) SELECT $1,$2,coalesce(max(revision),0)+1,$3,$4 FROM cmdb_cluster_template_revisions WHERE template_id=$2 RETURNING id,revision").bind(org).bind(id).bind(&modules).bind(u).fetch_one(&mut *tx).await?;
    audit(
        &mut tx,
        org,
        u,
        AuditTarget {
            kind: "cluster_template",
            id,
            name: &name,
        },
        "publish",
        json!({"revision":n,"modules":modules}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":rid,"revision":n,"created":true}})))
}
async fn service_templates(
    conn: &mut PgConnection,
    org: Uuid,
    required: &BTreeSet<Uuid>,
) -> AppResult<HashMap<Uuid, Uuid>> {
    let rows:Vec<(Uuid,Uuid)>=sqlx::query_as("SELECT r.id,t.id FROM service_template_revisions r JOIN service_templates t ON t.id=r.template_id AND t.organization_id=r.organization_id WHERE r.organization_id=$1 AND r.id=ANY($2) AND t.deleted_at IS NULL AND t.is_active ORDER BY t.id FOR SHARE OF t")
 .bind(org).bind(required.iter().copied().collect::<Vec<_>>()).fetch_all(conn).await?;
    if rows.len() != required.len() {
        return Err(invalid(
            "Service revision is unavailable or inactive in this environment",
        ));
    }
    Ok(rows.into_iter().collect())
}

struct Plan {
    report: Value,
    updates: Vec<(Uuid, Uuid, Option<Uuid>)>,
}
#[derive(sqlx::FromRow)]
struct PriorCluster {
    organization_id: Uuid,
    revision_id: Uuid,
    name: String,
    template_id: Uuid,
    modules: sqlx::types::Json<Vec<Module>>,
}
async fn plan(
    db: &mut PgConnection,
    org: Uuid,
    template: Uuid,
    revision: Uuid,
    targets: &[Target],
) -> AppResult<Plan> {
    if targets.is_empty() || targets.len() > 20 {
        return Err(invalid("Select 1–20 target clusters"));
    }
    let sqlx::types::Json(modules):sqlx::types::Json<Vec<Module>>=sqlx::query_scalar("SELECT modules FROM cmdb_cluster_template_revisions WHERE organization_id=$1 AND template_id=$2 AND id=$3").bind(org).bind(template).bind(revision).fetch_optional(&mut *db).await?.ok_or_else(absent)?;
    let required = modules.iter().map(|m| m.service_revision_id).collect();
    let services = service_templates(db, org, &required).await?;
    let mut cluster_ids = BTreeSet::new();
    let mut dep_ids = BTreeSet::new();
    let mut new_ids = BTreeSet::new();
    let mut new_names = HashSet::new();
    for t in targets {
        if !valid_name(&t.name)
            || !cluster_ids.insert(t.id)
            || t.deployments.len() != modules.len()
            || modules.iter().any(|m| !t.deployments.contains_key(&m.key))
            || t.deployments.values().any(|d| !dep_ids.insert(*d))
            || t.create_deployments.iter().any(|(k, d)| {
                !valid_name(&d.name)
                    || !new_names.insert(&d.name)
                    || !t.deployments.get(k).is_some_and(|id| new_ids.insert(*id))
            })
        {
            return Err(invalid(
                "Choose a distinct deployment for every module and a unique target cluster",
            ));
        }
    }
    let desired_ids: BTreeSet<_> = dep_ids.difference(&new_ids).copied().collect();
    if !new_ids.is_empty() {
        let occupied:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM services WHERE id=ANY($1) OR (organization_id=$2 AND name=ANY($3)))")
        .bind(new_ids.iter().copied().collect::<Vec<_>>()).bind(org).bind(new_names.iter().map(|n|n.as_str()).collect::<Vec<_>>()).fetch_one(&mut *db).await?;
        if occupied {
            return Err(conflict(
                "Proposed deployment name or identity is already in use",
            ));
        }
    }
    // Guard the shared hierarchy revision as well as the catalog path used to authorize each slot.
    if modules.iter().any(|m| m.catalog_node_id.is_some()) {
        sqlx::query("SELECT w.id FROM workspace_environments e JOIN business_workspaces w ON w.id=e.workspace_id WHERE e.organization_id=$1 FOR SHARE OF e,w")
        .bind(org).execute(&mut *db).await?;
    }
    // Removed and replaced module deployments also contribute to the preview and must stay stable until commit.
    let previous: Vec<Uuid> = sqlx::query_scalar("SELECT deployment_id FROM cmdb_cluster_slots WHERE organization_id=$1 AND instance_id=ANY($2)")
        .bind(org).bind(cluster_ids.into_iter().collect::<Vec<_>>()).fetch_all(&mut *db).await?;
    dep_ids.extend(previous);
    let dep_ids: Vec<_> = dep_ids.into_iter().collect();
    let active:Vec<(Uuid,bool)>=sqlx::query_as("SELECT id, deleted_at IS NULL FROM services WHERE organization_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE")
        .bind(org).bind(&dep_ids).fetch_all(&mut *db).await?;
    let active_ids: BTreeSet<_> = active
        .into_iter()
        .filter_map(|(id, active)| active.then_some(id))
        .collect();
    if !desired_ids.is_subset(&active_ids) {
        return Err(absent());
    }
    sqlx::query("SELECT sc.id FROM service_cis sc JOIN cis c ON c.id=sc.ci_id WHERE sc.service_id=ANY($1) AND c.organization_id=$2 ORDER BY c.id,sc.id FOR UPDATE OF sc FOR SHARE OF c").bind(&dep_ids).bind(org).fetch_all(&mut *db).await?;
    let mut reports = Vec::new();
    let mut updates = Vec::new();
    let mut blocked = false;
    for t in targets {
        let prior = sqlx::query_as::<_, PriorCluster>(
            "SELECT i.organization_id,i.revision_id,i.name,r.template_id,r.modules
             FROM cmdb_cluster_instances i
             JOIN cmdb_cluster_template_revisions r ON r.id=i.revision_id
             WHERE i.id=$1",
        )
        .bind(t.id)
        .fetch_optional(&mut *db)
        .await?;
        if prior
            .as_ref()
            .is_some_and(|p| p.organization_id != org || p.template_id != template)
        {
            return Err(absent());
        }
        let old:BTreeMap<String,Uuid>=sqlx::query_as::<_,(String,Uuid)>("SELECT module_key,deployment_id FROM cmdb_cluster_slots WHERE organization_id=$1 AND instance_id=$2").bind(org).bind(t.id).fetch_all(&mut *db).await?.into_iter().collect();
        let mut slots = Vec::new();
        for m in &modules {
            let dep = t.deployments[&m.key];
            let rev = m.service_revision_id;
            let template = services[&rev];
            let creation = t.create_deployments.get(&m.key);
            let comparison = match creation {
                Some(spec) => template_revisions::proposed(db, org, rev, dep, &spec.name).await?,
                None => template_revisions::compare(db, org, template, rev, dep)
                    .await?
                    .report(),
            };
            let outside_node = if creation.is_some() || m.catalog_node_id.is_some() {
                let service=match creation{
                    Some(spec)=>Some(spec.catalog_service_id),
                    None=>sqlx::query_scalar("SELECT catalog_service_id FROM workspace_service_deployments WHERE organization_id=$1 AND deployment_id=$2 FOR SHARE").bind(org).bind(dep).fetch_optional(&mut *db).await?
                };
                verify_service_scope(db, org, service, m.catalog_node_id).await?
            } else {
                false
            };
            let counts_ok = comparison["items"]
                .as_array()
                .is_some_and(|items| items.iter().all(|v| v["missing"] == 0 && v["excess"] == 0));
            let owner:Option<Uuid>=sqlx::query_scalar("SELECT instance_id FROM cmdb_cluster_slots WHERE organization_id=$1 AND deployment_id=$2").bind(org).bind(dep).fetch_optional(&mut *db).await?;
            let occupied = owner.is_some_and(|id| id != t.id);
            blocked |= occupied || !counts_ok || outside_node;
            let pinned: Option<Uuid> =
                serde_json::from_value(comparison["current_revision"].clone())
                    .map_err(|_| invalid("Invalid current revision"))?;
            let old_module = prior
                .as_ref()
                .and_then(|p| p.modules.0.iter().find(|row| row.key == m.key));
            let metadata_changed = old_module.is_some_and(|row| {
                row.name != m.name
                    || row.service_revision_id != rev
                    || row.catalog_node_id != m.catalog_node_id
            });
            let action = match old.get(&m.key) {
                None => "add",
                Some(prior) if *prior != dep || pinned != Some(rev) || metadata_changed => "update",
                _ => "keep",
            };
            let affected =
                affected_instances(db, org, old.get(&m.key).copied(), Some(dep), Some(rev)).await?;
            slots.push(json!({"key":m.key,"name":m.name,"action":action,"deployment_id":dep,"previous_deployment_id":old.get(&m.key),"revision_id":rev,"comparison":comparison,"occupied":occupied,"outside_node":outside_node,"create_deployment":creation,"instances":affected}));
            if pinned != Some(rev) {
                updates.push((dep, rev, pinned))
            }
        }
        for (key, dep) in &old {
            if !t.deployments.contains_key(key) {
                let affected = affected_instances(db, org, Some(*dep), None, None).await?;
                let label = prior
                    .as_ref()
                    .and_then(|p| p.modules.0.iter().find(|m| m.key == *key))
                    .map(|m| &m.name);
                slots.push(
                    json!({"key":key,"name":label,"deployment_id":dep,"action":"remove","instances":affected}),
                )
            }
        }
        reports.push(json!({
            "id": t.id,
            "name": t.name,
            "previous_name": prior.as_ref().map(|p| &p.name),
            "previous_revision": prior.as_ref().map(|p| p.revision_id),
            "modules": slots,
        }));
    }
    let fingerprint = hex::encode(Sha256::digest(
        json!([org, revision, &reports]).to_string().as_bytes(),
    ));
    Ok(Plan {
        report: json!({"targets":reports,"blocked":blocked,"fingerprint":fingerprint,"revision_id":revision}),
        updates,
    })
}
/// Lock the logical service and its canonical ancestors before checking its optional group.
async fn verify_service_scope(
    db: &mut PgConnection,
    org: Uuid,
    service: Option<Uuid>,
    node: Option<Uuid>,
) -> AppResult<bool> {
    let Some(service) = service else {
        return Ok(node.is_some());
    };
    let (workspace,app):(Uuid,Option<Uuid>)=sqlx::query_as("SELECT s.workspace_id,s.application_id FROM workspace_environments e JOIN workspace_services s USING(workspace_id) WHERE e.organization_id=$1 AND s.id=$2 FOR SHARE OF e,s")
 .bind(org).bind(service).fetch_optional(&mut *db).await?.ok_or_else(absent)?;
    let Some(node) = node else { return Ok(false) };
    if let Some(app) = app {
        sqlx::query("SELECT a.id FROM workspace_applications a JOIN workspace_products p ON (p.workspace_id,p.id)=(a.workspace_id,a.product_id) WHERE a.workspace_id=$1 AND a.id=$2 FOR SHARE OF a,p")
   .bind(workspace).bind(app).execute(&mut *db).await?;
    }
    let inside:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM cmdb_catalog_node_services WHERE workspace_id=$1 AND service_id=$2 AND node_id=$3)").bind(workspace).bind(service).bind(node).fetch_one(db).await?;
    Ok(!inside)
}
async fn affected_instances(
    db: &mut PgConnection,
    org: Uuid,
    previous: Option<Uuid>,
    next: Option<Uuid>,
    rev: Option<Uuid>,
) -> AppResult<i64> {
    Ok(sqlx::query_scalar(include_str!("affected_instances.sql"))
        .bind(org)
        .bind(previous)
        .bind(next)
        .bind(rev)
        .fetch_one(db)
        .await?)
}
async fn serialize_batch(conn: &mut PgConnection, org: Uuid) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("cluster-sync/{org}"))
        .execute(conn)
        .await?;
    Ok(())
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/cluster-templates/{id}/revisions/{revision}/preview",params(("org_id"=Uuid,Path,description="Environment organization"),("id"=Uuid,Path,description="Template or deployment"),("revision"=Uuid,Path,description="Immutable cluster template revision")),tag="cmdb",security(("bearer_auth"=[])),request_body=Batch,responses((status=200,description="Read-only preview of module changes and impacted expected process instances")))]
pub async fn preview(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id, rev)): Path<(Uuid, Uuid, Uuid)>,
    Json(b): Json<Batch>,
) -> AppResult<Json<Value>> {
    writer(&s.db, org, c.user_id()?).await?;
    let mut tx = s.db.begin().await?;
    serialize_batch(&mut tx, org).await?;
    let mut data = plan(&mut tx, org, id, rev, &b.targets).await?.report;
    data["operation_id"] = json!(Uuid::new_v4());
    Ok(Json(json!({"data":data})))
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/cluster-templates/{id}/revisions/{revision}/apply",params(("org_id"=Uuid,Path,description="Environment organization"),("id"=Uuid,Path,description="Template or deployment"),("revision"=Uuid,Path,description="Immutable cluster template revision")),tag="cmdb",security(("bearer_auth"=[])),request_body=Confirm,responses((status=200,description="Atomic, idempotent batch sync"),(status=409,description="Stale or blocked preview")))]
pub async fn apply(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id, rev)): Path<(Uuid, Uuid, Uuid)>,
    Json(b): Json<Confirm>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    writer(&s.db, org, u).await?;
    let mut tx = s.db.begin().await?;
    serialize_batch(&mut tx, org).await?;
    let request = json!([id, rev, &b]);
    if let Some((actor,old,response))=sqlx::query_as::<_,(Uuid,Value,Value)>("SELECT actor,request,response FROM cmdb_cluster_operations WHERE organization_id=$1 AND operation_id=$2").bind(org).bind(b.operation_id).fetch_optional(&mut *tx).await?{
 if actor!=u||request!=old{return Err(conflict("Operation ID already used"))}return Ok(Json(json!({"data":response})))}
    let p = plan(&mut tx, org, id, rev, &b.targets).await?;
    if p.report["blocked"] == true || p.report["fingerprint"] != b.fingerprint {
        return Err(AppError::ConflictWithDetails(
            "Target configuration changed or requirements are unmet; preview again".into(),
            p.report,
        ));
    }
    for t in &b.targets {
        for (key, spec) in &t.create_deployments {
            let deployment = t.deployments[key];
            let inserted=sqlx::query("INSERT INTO services(id,organization_id,name,created_by) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
                .bind(deployment).bind(org).bind(&spec.name).bind(u).execute(&mut *tx).await?;
            if inserted.rows_affected() != 1 {
                return Err(conflict("Proposed deployment changed before creation"));
            }
            sqlx::query("INSERT INTO workspace_service_deployments(organization_id,workspace_id,catalog_service_id,deployment_id) SELECT e.organization_id,e.workspace_id,s.id,$3 FROM workspace_environments e JOIN workspace_services s USING(workspace_id) WHERE e.organization_id=$1 AND s.id=$2")
                .bind(org).bind(spec.catalog_service_id).bind(deployment).execute(&mut *tx).await?;
            audit(
                &mut tx,
                org,
                u,
                AuditTarget {
                    kind: "service",
                    id: deployment,
                    name: &spec.name,
                },
                "create",
                json!({"catalog_service_id":spec.catalog_service_id,"cluster_revision":rev,"operation_id":b.operation_id}),
            )
            .await?;
        }
        let assigned=sqlx::query("INSERT INTO cmdb_cluster_instances(organization_id,id,revision_id,name) VALUES($1,$2,$3,$4) ON CONFLICT(id) DO UPDATE SET revision_id=excluded.revision_id,name=excluded.name WHERE cmdb_cluster_instances.organization_id=excluded.organization_id").bind(org).bind(t.id).bind(rev).bind(&t.name).execute(&mut *tx).await?;
        if assigned.rows_affected() != 1 {
            return Err(absent());
        }
        sqlx::query("DELETE FROM cmdb_cluster_slots WHERE organization_id=$1 AND instance_id=$2")
            .bind(org)
            .bind(t.id)
            .execute(&mut *tx)
            .await?;
        for (k, d) in &t.deployments {
            sqlx::query("INSERT INTO cmdb_cluster_slots(organization_id,instance_id,module_key,deployment_id) VALUES($1,$2,$3,$4)").bind(org).bind(t.id).bind(k).bind(d).execute(&mut *tx).await?;
        }
    }
    for (dep, revision, old) in p.updates {
        sqlx::query("INSERT INTO service_deployment_revisions(organization_id,deployment_id,revision_id,applied_by) VALUES($1,$2,$3,$4) ON CONFLICT(deployment_id) DO UPDATE SET revision_id=excluded.revision_id,applied_by=excluded.applied_by,applied_at=now()").bind(org).bind(dep).bind(revision).bind(u).execute(&mut *tx).await?;
        audit(
            &mut tx,
            org,
            u,
            AuditTarget {
                kind: "service",
                id: dep,
                name: "Cluster deployment",
            },
            "apply",
            json!({"cluster_revision":rev,"previous_revision":old,"revision_id":revision,"operation_id":b.operation_id}),
        )
        .await?;
    }
    let response = json!({"applied":b.targets.len(),"operation_id":b.operation_id,"revision_id":rev,"targets":p.report["targets"]});
    audit(
        &mut tx,
        org,
        u,
        AuditTarget {
            kind: "cluster_template",
            id,
            name: "Cluster sync",
        },
        "apply",
        response.clone(),
    )
    .await?;
    sqlx::query("INSERT INTO cmdb_cluster_operations(organization_id,operation_id,actor,request,response) VALUES($1,$2,$3,$4,$5)").bind(org).bind(b.operation_id).bind(u).bind(request).bind(&response).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":response})))
}
