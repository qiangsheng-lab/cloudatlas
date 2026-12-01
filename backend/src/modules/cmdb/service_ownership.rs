use super::scoped_read;
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::{
    extract::{Extension, Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use uuid::Uuid;

#[derive(FromRow, Serialize)]
struct Access {
    service_id: Option<Uuid>,
    workspace_id: Option<Uuid>,
    can_ingress: bool,
    can_owner: bool,
    can_revoke: bool,
}
async fn access(db: &mut PgConnection, org: Uuid, id: Uuid, actor: Uuid) -> AppResult<Access> {
    sqlx::query_as("SELECT * FROM public.cmdb_ownership_access($1,$2,$3)")
        .bind(org)
        .bind(id)
        .bind(actor)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::NotFound("Deployment".into()))
}
async fn serial(db: &sqlx::PgPool) -> AppResult<Transaction<'static, Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}
fn retryable_transaction(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .is_some_and(|e| matches!(e.code().as_deref(), Some("40001" | "40P01")))
}
fn concurrent(error: sqlx::Error) -> AppError {
    if retryable_transaction(&error) {
        AppError::Conflict("The record changed. Refresh and retry.".into())
    } else {
        error.into()
    }
}
#[derive(Deserialize)]
pub struct Filter {
    pub q: Option<String>,
    pub kind: Option<String>,
    pub page: Option<i64>,
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/services/{id}/ownership",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Ingress and owner decisions and permitted actions")))]
pub async fn get(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    let mut tx = scoped_read::begin(&s.db, org, actor).await?;
    let a = access(&mut tx, org, id, actor).await?;
    let items:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('item',i.item,'kind',i.kind,'value_id',i.candidate,'name',i.label,'state',i.state,
       'version',i.version,'basis',i.basis,'reason',i.reason,'decided_by',u.display_name,'decided_at',i.decided_at,'registered',i.registered,
       'coverage',CASE WHEN i.kind='owner' THEN NULL WHEN i.evidence->>'complete'='true' THEN 'complete' ELSE 'partial' END,
       'routes',(SELECT coalesce(jsonb_agg(DISTINCT jsonb_build_object('ingress',r->>'ingress','host',r->>'host','path',r->>'path','backend',r->>'backend')),'[]')
          FROM jsonb_array_elements(i.evidence->'routes') r)) FROM public.cmdb_ownership_snapshot($1) i LEFT JOIN users u ON u.id=i.actor
       ORDER BY CASE i.kind WHEN 'internal' THEN 1 WHEN 'external' THEN 2 ELSE 3 END,i.label,i.item")
       .bind(id).fetch_all(&mut *tx).await?;
    let default_contact:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',u.id,'name',u.display_name) FROM public.workspace_services s
       JOIN organization_members m ON m.organization_id=$1 AND m.user_id=s.default_contact_id JOIN users u ON u.id=m.user_id AND u.is_active AND u.deleted_at IS NULL
       WHERE s.workspace_id=$2 AND s.id=$3").bind(org).bind(a.workspace_id).bind(a.service_id).fetch_optional(&mut *tx).await?;
    let grant_admin: bool = sqlx::query_scalar("SELECT cmdb_maintenance_admin($1,$2)")
        .bind(a.workspace_id)
        .bind(actor)
        .fetch_one(&mut *tx)
        .await?;
    Ok(Json(
        json!({"data":{"access":a,"items":items,"default_contact":default_contact,"can_manage_grants":grant_admin}}),
    ))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/services/{id}/ownership/members",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Active owner candidates for this deployment")))]
pub async fn members(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<Filter>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    if !access(&mut tx, org, id, c.user_id()?).await?.can_owner {
        return Err(AppError::Forbidden(
            "Owner maintenance permission required".into(),
        ));
    }
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',u.id,'name',u.display_name,'email',u.email) FROM organization_members m
        JOIN users u ON u.id=m.user_id AND u.is_active AND u.deleted_at IS NULL WHERE m.organization_id=$1 AND strpos(lower(concat_ws(' ',u.display_name,u.email)),lower($2))>0
        ORDER BY u.display_name,u.id LIMIT 40").bind(org).bind(q.q.unwrap_or_default()).fetch_all(&mut *tx).await?;
    Ok(Json(json!({"data":rows})))
}

#[derive(Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    operation_id: Uuid,
    item: String,
    expected_version: String,
    decision: String,
    reason: String,
    value_id: Option<Uuid>,
    publication_reference: Option<String>,
}
fn invalid(msg: &str) -> AppError {
    AppError::Validation(msg.to_owned())
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/services/{id}/ownership/decisions",request_body=Decision,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Decision immediately effective"),(status=403,description="Missing business action"),(status=409,description="Changed item or operation")))]
pub async fn decide(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, dep)): Path<(Uuid, Uuid)>,
    Json(b): Json<Decision>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    let mut retries = 0;
    loop {
        match decide_once(&s.db, org, dep, actor, &b).await {
            Err(AppError::Database(error)) if retryable_transaction(&error) => {
                if retries == 3 {
                    return Err(concurrent(error));
                }
                retries += 1;
            }
            result => return result,
        }
    }
}

async fn decide_once(
    db: &sqlx::PgPool,
    org: Uuid,
    dep: Uuid,
    actor: Uuid,
    b: &Decision,
) -> AppResult<Json<Value>> {
    let reason = b.reason.trim();
    if reason.is_empty()
        || reason.chars().count() > 1200
        || b.publication_reference
            .as_ref()
            .is_some_and(|s| s.chars().count() > 1200)
    {
        return Err(invalid("Provide a reason of 1–1200 characters"));
    }
    if !matches!(
        b.decision.as_str(),
        "confirm" | "reject" | "not_applicable" | "revoke"
    ) {
        return Err(invalid("Unknown decision"));
    }
    let owner = b.item == "owner";
    let kind = b.item.split(':').next().unwrap_or("");
    if !matches!(kind, "internal" | "external" | "owner") || kind == "owner" && !owner {
        return Err(invalid("Unknown ownership item"));
    }
    let mut tx = serial(db).await?;
    // Lock before reading the operation or the current value. Decisions on independent items preserve one another.
    sqlx::query("SELECT id FROM public.services WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL FOR UPDATE").bind(org).bind(dep).fetch_optional(&mut *tx).await?
        .ok_or_else(||AppError::NotFound("Deployment".into()))?;
    let a = access(&mut tx, org, dep, actor).await?;
    let allowed = if b.decision == "revoke" {
        a.can_revoke
    } else if owner {
        a.can_owner
    } else {
        a.can_ingress
    };
    if !allowed {
        return Err(AppError::Forbidden(
            "This business action is not granted".into(),
        ));
    }
    let request = json!(b);
    let cached:Option<(Uuid,Value,Value)>=sqlx::query_as("SELECT actor,request,result FROM cmdb_service_decision_operations WHERE deployment_id=$1 AND operation_id=$2")
        .bind(dep).bind(b.operation_id).fetch_optional(&mut *tx).await?;
    if let Some((prior_actor, prior, res)) = cached {
        if actor == prior_actor && prior == request {
            return Ok(Json(res));
        }
        return Err(AppError::Conflict("Operation ID already used".into()));
    }
    let row: Value =
        sqlx::query_scalar("SELECT to_jsonb(i) FROM cmdb_ownership_snapshot($1) i WHERE item=$2")
            .bind(dep)
            .bind(&b.item)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::Conflict("Refresh the candidate list".into()))?;
    if row["version"] != b.expected_version {
        return Err(AppError::Conflict(
            "The ownership item changed. Refresh before confirming.".into(),
        ));
    }
    let value = |field: &str| row[field].as_str().and_then(|v| Uuid::parse_str(v).ok());
    let mut candidate = value("candidate");
    let registered = row["registered"] == true;
    let previous:Option<(Option<Uuid>,Value,String)>=sqlx::query_as("SELECT prior_value,evidence,state FROM cmdb_ownership_items WHERE deployment_id=$1 AND item=$2")
        .bind(dep).bind(&b.item).fetch_optional(&mut *tx).await?;
    let mut evidence = row["evidence"].clone();
    let prior = if row["state"] == "confirmed" && (!owner || candidate == b.value_id) {
        previous.as_ref().and_then(|(v, _, _)| *v)
    } else if registered {
        candidate
    } else {
        None
    };
    sqlx::query("SELECT set_config('cloudatlas.ownership_write','on',true)")
        .execute(&mut *tx)
        .await?;
    let state = match b.decision.as_str() {
        "confirm" if owner => {
            let user = b
                .value_id
                .ok_or_else(|| invalid("Choose an active environment member"))?;
            sqlx::query("SELECT u.id FROM users u JOIN organization_members m ON m.user_id=u.id WHERE m.organization_id=$1 AND u.id=$2 AND u.is_active AND u.deleted_at IS NULL FOR SHARE OF u,m")
                .bind(org).bind(user).fetch_optional(&mut *tx).await?.ok_or_else(||invalid("Choose an active environment member"))?;
            sqlx::query("UPDATE services SET owner_id=$2,updated_at=now() WHERE id=$1")
                .bind(dep)
                .bind(user)
                .execute(&mut *tx)
                .await?;
            candidate = Some(user);
            evidence = json!({"member_id":user,"active":true});
            "confirmed"
        }
        "confirm" => {
            let lb = candidate
                .ok_or_else(|| invalid("Choose a discovered or registered entry point"))?;
            if b.value_id.is_some_and(|v| v != lb) || evidence["available"] != true {
                return Err(invalid("Entry point unavailable"));
            }
            let reference = b.publication_reference.as_deref().unwrap_or("").trim();
            if (row["basis"] != "route" || evidence["complete"] != true) && reference.is_empty() {
                return Err(invalid(
                    "Supply an authoritative publication reference for this entry point",
                ));
            }
            evidence["publication_reference"] = json!(reference);
            if sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'ingress') ON CONFLICT(service_id,ci_id) DO UPDATE SET role='ingress' WHERE service_cis.role='ingress'")
                .bind(dep).bind(lb).execute(&mut *tx).await?.rows_affected()!=1{return Err(AppError::Conflict("CI already has another deployment role".into()))}
            "confirmed"
        }
        "revoke" => {
            let Some((prior, old, state)) = &previous else {
                return Err(invalid("No decision to revoke"));
            };
            if state == "revoked" {
                return Err(invalid("Already revoked"));
            }
            // A later external edit takes precedence. Restore only this decision's own effective write.
            let effective = old["effective_write"] == true
                || old["member_id"].is_string()
                || old["publication_reference"].is_string();
            if state == "confirmed"
                || (state == "needs_review" && effective && old["canonical_changed"] != true)
            {
                if owner {
                    sqlx::query("UPDATE services SET owner_id=(SELECT u.id FROM users u JOIN organization_members m ON m.user_id=u.id WHERE m.organization_id=$1 AND u.id=$2 AND u.is_active AND u.deleted_at IS NULL),updated_at=now()
                        WHERE id=$3 AND owner_id=($4->>'member_id')::uuid").bind(org).bind(prior).bind(dep).bind(old).execute(&mut *tx).await?;
                } else if prior.is_none() {
                    sqlx::query("DELETE FROM service_cis WHERE service_id=$1 AND ci_id=$2 AND role='ingress'").bind(dep).bind(candidate).execute(&mut *tx).await?;
                }
            }
            evidence = old.clone();
            "revoked"
        }
        "reject" if !owner && candidate.is_some() && !registered => "rejected",
        "not_applicable" if !owner && candidate.is_none() && !registered => {
            if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM cmdb_ownership_snapshot($1) WHERE kind=$2 AND candidate IS NOT NULL AND state NOT IN ('rejected','revoked'))")
                .bind(dep).bind(kind).fetch_one(&mut *tx).await?{return Err(invalid("Review the existing candidates first"))}
            "not_applicable"
        }
        _ => {
            return Err(invalid(
                "This decision is unavailable for the selected item",
            ))
        }
    };
    if state == "confirmed" {
        evidence["effective_write"] = json!(true);
    }
    let snapshot:Value=sqlx::query_scalar("INSERT INTO cmdb_ownership_items AS i(deployment_id,item,state,actor,reason,value_id,evidence,prior_value) VALUES($1,$2,$3,$4,$5,$6,$7,$8)
        ON CONFLICT(deployment_id,item) DO UPDATE SET state=excluded.state,actor=excluded.actor,decided_at=now(),reason=excluded.reason,value_id=excluded.value_id,
        evidence=excluded.evidence,prior_value=excluded.prior_value,version=i.version+1 RETURNING to_jsonb(i)")
        .bind(dep).bind(&b.item).bind(state).bind(actor).bind(reason).bind(candidate).bind(&evidence).bind(prior).fetch_one(&mut *tx).await?;
    audit(
        &mut tx,
        org,
        actor,
        dep,
        "service_ownership",
        json!({"operation_id":b.operation_id,"item":b.item,"before":row,"after":snapshot}),
    )
    .await?;
    let result = json!({"data":{"item":b.item,"state":state,"operation_id":b.operation_id}});
    sqlx::query("INSERT INTO cmdb_service_decision_operations VALUES($1,$2,$3,$4,$5)")
        .bind(dep)
        .bind(b.operation_id)
        .bind(actor)
        .bind(request)
        .bind(&result)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(result))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/services/{id}/ownership/history",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Item-level ownership audit history")))]
pub async fn history(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<Filter>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    access(&mut tx, org, id, c.user_id()?).await?;
    let page = q.page.unwrap_or(1).clamp(1, 100000);
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',l.id,'item',l.field_changes->>'item','state',l.field_changes#>>'{after,state}',
        'reason',l.field_changes#>>'{after,reason}','publication_reference',l.field_changes#>>'{after,evidence,publication_reference}',
        'actor',u.display_name,'source',l.source,'time',l.created_at) FROM ci_audit_logs l LEFT JOIN users u ON u.id=l.user_id WHERE l.organization_id=$1 AND l.resource_type='service_ownership' AND l.resource_id=$2
        ORDER BY l.created_at DESC,l.id DESC LIMIT 26 OFFSET $3").bind(org).bind(id.to_string()).bind((page-1)*25).fetch_all(&mut *tx).await?;
    Ok(Json(
        json!({"data":rows.iter().take(25).collect::<Vec<_>>(),"more":rows.len()>25}),
    ))
}
async fn audit(
    db: &mut PgConnection,
    org: Uuid,
    actor: Uuid,
    id: Uuid,
    kind: &str,
    changes: Value,
) -> AppResult<()> {
    sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,field_changes) VALUES($1,$2,'update','user',$3,$4,$5)")
        .bind(org).bind(actor).bind(kind).bind(id.to_string()).bind(changes).execute(db).await?;
    Ok(())
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/ownership/reviews",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Visible ownership items requiring action")))]
pub async fn reviews(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<Filter>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let kind = q.kind.as_deref().unwrap_or("");
    if !matches!(kind, "" | "internal" | "external" | "owner") {
        return Err(invalid("Unknown ownership item"));
    }
    let result:Value=sqlx::query_scalar("WITH pending AS MATERIALIZED (
        SELECT d.id,coalesce(nullif(d.display_name,''),d.name) name,i.kind,i.item,i.state,i.label FROM services d
        CROSS JOIN LATERAL public.cmdb_ownership_snapshot(d.id) i WHERE d.organization_id=$1 AND d.deleted_at IS NULL
        AND i.state IN ('registered','needs_review','missing','candidate','revoked') AND strpos(lower(concat_ws(' ',d.name,d.display_name)),lower($2))>0
        ), filtered AS (SELECT * FROM pending WHERE $3='' OR kind=$3)
        SELECT jsonb_build_object('counts',(SELECT jsonb_build_object('internal',count(*) FILTER(WHERE kind='internal'),'external',count(*) FILTER(WHERE kind='external'),
        'owner',count(*) FILTER(WHERE kind='owner')) FROM pending),'total',(SELECT count(*) FROM filtered),'items',
        (SELECT coalesce(jsonb_agg(to_jsonb(p)),'[]') FROM (SELECT * FROM filtered ORDER BY lower(name),id,item LIMIT 25 OFFSET $4) p))")
        .bind(org).bind(q.q.unwrap_or_default()).bind(kind).bind((q.page.unwrap_or(1).clamp(1,100000)-1)*25).fetch_one(&mut *tx).await?;
    Ok(Json(json!({"data":result})))
}

#[derive(Deserialize, Serialize, Clone, Ord, PartialOrd, Eq, PartialEq, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    user_id: Uuid,
    action: String,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ExtraService {
    service_id: Uuid,
    expected_version: String,
}
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GrantChange {
    expected_version: String,
    #[serde(default)]
    add: Vec<Grant>,
    #[serde(default)]
    remove: Vec<Grant>,
    #[serde(default)]
    also: Vec<ExtraService>,
}
async fn catalog_scope(
    db: &mut PgConnection,
    org: Uuid,
    service: Uuid,
    actor: Uuid,
) -> AppResult<(Uuid, bool, bool)> {
    sqlx::query_as("SELECT e.workspace_id,cmdb_maintenance_admin(e.workspace_id,$3),EXISTS(SELECT FROM workspace_catalog_editors ce WHERE ce.workspace_id=e.workspace_id AND ce.user_id=$3)
     FROM workspace_environments e JOIN workspace_services s ON s.workspace_id=e.workspace_id AND s.id=$2
     JOIN organization_members m ON m.organization_id=e.organization_id AND m.user_id=$3 WHERE e.organization_id=$1")
     .bind(org).bind(service).bind(actor).fetch_optional(db).await?.ok_or_else(||AppError::NotFound("Business service".into()))
}
async fn grants_state(db: &mut PgConnection, ws: Uuid, id: Uuid) -> AppResult<Value> {
    Ok(sqlx::query_scalar("WITH g AS(SELECT g.user_id,g.action,u.display_name AS name FROM cmdb_maintenance_grants g JOIN users u ON u.id=g.user_id
      WHERE workspace_id=$1 AND service_id=$2) SELECT jsonb_build_object('version',md5(coalesce((SELECT jsonb_agg(jsonb_build_array(user_id,action) ORDER BY user_id,action) FROM g),'[]')::text),
      'grants',coalesce((SELECT jsonb_agg(to_jsonb(g) ORDER BY name,user_id,action) FROM g),'[]'))").bind(ws).bind(id).fetch_one(db).await?)
}
fn grant_denied() -> AppError {
    AppError::Forbidden(
        "Grant administration requires organization administration in every workspace environment"
            .into(),
    )
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/catalog/services/{id}/maintenance-grants",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Business maintenance grants")))]
pub async fn grants(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let (ws, admin, _) = catalog_scope(&mut tx, org, id, c.user_id()?).await?;
    if !admin {
        return Err(grant_denied());
    }
    Ok(Json(json!({"data":grants_state(&mut tx,ws,id).await?})))
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/catalog/services/{id}/maintenance-members",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Active members for maintenance grants or default contact")))]
pub async fn catalog_members(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<Filter>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let (ws, admin, editor) = catalog_scope(&mut tx, org, id, c.user_id()?).await?;
    if !admin && !editor {
        return Err(grant_denied());
    }
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',u.id,'name',u.display_name,'email',u.email) FROM users u WHERE u.is_active AND u.deleted_at IS NULL
        AND EXISTS(SELECT FROM organization_members m JOIN workspace_environments e ON e.organization_id=m.organization_id WHERE e.workspace_id=$1 AND m.user_id=u.id)
        AND strpos(lower(concat_ws(' ',u.email,u.display_name)),lower($2))>0 ORDER BY u.display_name,u.id LIMIT 40")
        .bind(ws).bind(q.q.unwrap_or_default()).fetch_all(&mut *tx).await?;
    Ok(Json(json!({"data":rows})))
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/catalog/services/{id}/maintenance-grants",request_body=GrantChange,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Applied explicit grants to the selected logical businesses atomically")))]
pub async fn set_grants(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<GrantChange>,
) -> AppResult<Json<Value>> {
    use std::collections::{BTreeMap, BTreeSet};
    let actor = c.user_id()?;
    let mut tx = serial(&s.db).await?;
    let (ws, admin, _) = catalog_scope(&mut tx, org, id, actor).await?;
    if !admin {
        return Err(grant_denied());
    }
    let mut selected = BTreeMap::from([(id, b.expected_version)]);
    if b.also.len() > 99 || b.add.len() + b.remove.len() > 200 {
        return Err(invalid("Select at most 100 services and 200 grant changes"));
    }
    for other in b.also {
        if selected
            .insert(other.service_id, other.expected_version)
            .is_some()
        {
            return Err(invalid("Duplicate service"));
        }
    }
    let add: BTreeSet<_> = b.add.into_iter().collect();
    let remove: BTreeSet<_> = b.remove.into_iter().collect();
    if !add.is_disjoint(&remove)
        || add
            .iter()
            .chain(&remove)
            .any(|g| !matches!(g.action.as_str(), "confirm_ingress" | "maintain_owner"))
    {
        return Err(invalid("Invalid business action"));
    }
    for (service, version) in selected {
        sqlx::query("SELECT id FROM workspace_services WHERE workspace_id=$1 AND id=$2 FOR UPDATE")
            .bind(ws)
            .bind(service)
            .fetch_optional(&mut *tx)
            .await
            .map_err(concurrent)?
            .ok_or_else(|| AppError::NotFound("Business service".into()))?;
        let before = grants_state(&mut tx, ws, service).await?;
        if before["version"] != version {
            return Err(AppError::Conflict(
                "Grants have changed. Refresh the selected services.".into(),
            ));
        }
        for g in &add {
            let n=sqlx::query("INSERT INTO cmdb_maintenance_grants SELECT $1,$2,u.id,$4 FROM users u WHERE u.id=$3 AND u.is_active AND u.deleted_at IS NULL
              AND EXISTS(SELECT FROM organization_members m JOIN workspace_environments e USING(organization_id) WHERE e.workspace_id=$1 AND m.user_id=u.id)
              ON CONFLICT(workspace_id,service_id,user_id,action) DO UPDATE SET action=excluded.action")
              .bind(ws).bind(service).bind(g.user_id).bind(&g.action).execute(&mut *tx).await?.rows_affected();
            if n != 1 {
                return Err(invalid("Choose an active workspace member"));
            }
        }
        for g in &remove {
            sqlx::query("DELETE FROM cmdb_maintenance_grants WHERE workspace_id=$1 AND service_id=$2 AND user_id=$3 AND action=$4")
            .bind(ws).bind(service).bind(g.user_id).bind(&g.action).execute(&mut *tx).await?;
        }
        let after = grants_state(&mut tx, ws, service).await?;
        if before != after {
            audit(
                &mut tx,
                org,
                actor,
                service,
                "maintenance_grant",
                json!({"before":before,"after":after}),
            )
            .await?;
        }
    }
    let result = grants_state(&mut tx, ws, id).await?;
    tx.commit().await.map_err(concurrent)?;
    Ok(Json(json!({"data":result})))
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ContactChange {
    pub expected_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/catalog/services/{id}/default-contact",request_body=ContactChange,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Shared contact suggestion for environment maintainers")))]
pub async fn set_contact(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<ContactChange>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    let mut tx = serial(&s.db).await?;
    let (ws, _, editor) = catalog_scope(&mut tx, org, id, actor).await?;
    if !editor {
        return Err(AppError::Forbidden(
            "Shared catalog editor permission required".into(),
        ));
    }
    if let Some(user) = b.contact_id {
        if !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM organization_members m JOIN workspace_environments e USING(organization_id) JOIN users u ON u.id=m.user_id
            WHERE e.workspace_id=$1 AND u.id=$2 AND u.is_active AND u.deleted_at IS NULL)").bind(ws).bind(user).fetch_one(&mut *tx).await?{return Err(invalid("Choose an active workspace member"))}
    }
    if sqlx::query("UPDATE workspace_services SET default_contact_id=$3 WHERE workspace_id=$1 AND id=$2 AND default_contact_id IS NOT DISTINCT FROM $4")
        .bind(ws).bind(id).bind(b.contact_id).bind(b.expected_id).execute(&mut *tx).await.map_err(concurrent)?.rows_affected()!=1{return Err(AppError::Conflict("Default contact changed".into()))}
    audit(
        &mut tx,
        org,
        actor,
        id,
        "service_contact",
        json!({"before":b.expected_id,"after":b.contact_id}),
    )
    .await?;
    tx.commit().await.map_err(concurrent)?;
    Ok(Json(
        json!({"data":{"id":id,"default_contact_id":b.contact_id}}),
    ))
}
