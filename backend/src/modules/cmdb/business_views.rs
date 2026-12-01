use super::scoped_read;
use crate::{
    error::{AppError, AppResult},
    middleware::rbac::{require_permission, Permission},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::{
    extract::{Extension, Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

#[derive(Deserialize, utoipa::ToSchema)]
pub struct Subject {
    pub by: String,
    pub id: Uuid,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct SetInput {
    pub name: String,
    #[serde(default)]
    pub members: Vec<Subject>,
    pub rule: Option<SetRule>,
}
#[derive(serde::Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRule {
    pub team_id: Option<Uuid>,
    pub service_class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<std::collections::BTreeMap<String, Vec<String>>>,
}
impl SetRule {
    pub(super) fn validate(&self) -> AppResult<()> {
        if (self.team_id.is_none()
            && self.service_class.is_none()
            && self.enum_values.as_ref().is_none_or(|v| v.is_empty()))
            || self
                .service_class
                .as_deref()
                .is_some_and(|v| !matches!(v, "critical" | "standard" | "support"))
        {
            return Err(AppError::Validation(
                "Select a valid department, service class or business enum condition".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct SavedView {
    pub name: String,
    pub shared: bool,
    pub params: Value,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ReaderScope {
    pub restricted: bool,
    pub grants: Vec<Subject>,
}

async fn has_permission(
    db: &sqlx::PgPool,
    user: Uuid,
    org: Uuid,
    permission: Permission,
) -> AppResult<bool> {
    match require_permission(db, user, org, permission).await {
        Ok(()) => Ok(true),
        Err(AppError::Forbidden(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

fn name(value: &str) -> AppResult<&str> {
    let text = value.trim();
    if text.is_empty() || text.chars().count() > 160 {
        return Err(AppError::Validation(
            "A name of 1–160 characters is required".into(),
        ));
    }
    Ok(text)
}

// The same lookup validates saved scopes and composite set members. A scoped
// transaction resolves the catalog names against the viewer's projected directory.
async fn exists(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    by: &str,
    id: Uuid,
) -> AppResult<bool> {
    if by == "set" {
        return Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM cmdb_business_sets WHERE organization_id=$1 AND id=$2)",
        )
        .bind(org)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?);
    }
    if by == "group" {
        return Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM ci_dynamic_groups WHERE organization_id=$1 AND id=$2)",
        )
        .bind(org)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?);
    }
    if !matches!(
        by,
        "team" | "product" | "application" | "service" | "deployment" | "node"
    ) {
        return Ok(false);
    }
    let sql = format!(
        "WITH {} SELECT EXISTS(SELECT FROM subjects WHERE id=$3)",
        include_str!("perspective_subjects.sql")
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(org)
        .bind(by)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?)
}

async fn validate_view_scope(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    params: &Value,
) -> AppResult<bool> {
    let Some(map) = params.as_object() else {
        return Ok(false);
    };
    if map.len() > 16
        || map.iter().any(|(k, v)| {
            !matches!(
                k.as_str(),
                "by" | "subject"
                    | "tab"
                    | "direction"
                    | "hops"
                    | "ciType"
                    | "match"
                    | "distance"
                    | "binding"
                    | "group"
                    | "find"
                    | "view"
                    | "origin"
                    | "layer"
                    | "network_mode"
                    | "columns"
            ) || v.as_str().is_none_or(|s| s.len() > 512)
        })
    {
        return Ok(false);
    }
    for (key, allowed) in [
        ("direction", &["downstream", "upstream", "both"][..]),
        ("distance", &["direct", "indirect", "all"]),
        ("hops", &["0", "1", "2", "3", "4"]),
        ("binding", &["all", "unbound"]),
        ("network_mode", &["forwarding"]),
    ] {
        if map
            .get(key)
            .is_some_and(|v| !allowed.contains(&v.as_str().unwrap_or("")))
        {
            return Ok(false);
        }
    }
    let by = map.get("by").and_then(Value::as_str).unwrap_or("root");
    if by == "root" {
        return Ok(!map.contains_key("subject"));
    }
    let Some(id) = map
        .get("subject")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
    else {
        return Ok(false);
    };
    exists(tx, org, by, id).await
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/views",responses((status=200,description="Personal and accessible shared views")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn views(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = scoped_read::begin(&s.db, org, user).await?;
    // Resolve all names in one snapshot; an inaccessible shared subject must not even reveal its saved label.
    let items: Vec<Value> = sqlx::query_scalar(
        "WITH env AS (SELECT workspace_id FROM workspace_environments WHERE organization_id=$1),
         subjects(kind,id) AS (
            SELECT 'team', id FROM workspace_teams JOIN env USING(workspace_id)
            UNION ALL SELECT 'product',id FROM workspace_products JOIN env USING(workspace_id)
            UNION ALL SELECT 'application',id FROM workspace_applications JOIN env USING(workspace_id)
            UNION ALL SELECT 'service',id FROM visible_business_services WHERE organization_id=$1
            UNION ALL SELECT 'deployment',id FROM services WHERE organization_id=$1 AND deleted_at IS NULL
            UNION ALL SELECT 'set',id FROM cmdb_business_sets WHERE organization_id=$1
            UNION ALL SELECT 'node',id FROM cmdb_catalog_nodes JOIN env USING(workspace_id)
            UNION ALL SELECT 'group',id FROM ci_dynamic_groups WHERE organization_id=$1
         ), listed AS (
            SELECT v.*, v.owner_id=$2 AS mine, (coalesce(v.params->>'by','root')='root' AND NOT (v.params ? 'subject')
                OR EXISTS(SELECT FROM subjects s WHERE s.kind=v.params->>'by' AND s.id::text=v.params->>'subject')) AS available
            FROM cmdb_saved_views v WHERE v.organization_id=$1 AND (v.owner_id=$2 OR v.shared)
         ) SELECT to_jsonb(l)-'owner_id'-'organization_id' FROM listed l WHERE mine OR available ORDER BY lower(name),id"
    ).bind(org).bind(user).fetch_all(&mut *tx).await?;
    let restricted: bool = sqlx::query_scalar("SELECT current_schema()='cmdb_scoped'")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    let manage = !restricted && has_permission(&s.db, user, org, Permission::ManageCmdb).await?;
    let admin = !restricted && has_permission(&s.db, user, org, Permission::AdminOrg).await?;
    Ok(Json(
        json!({"data":items,"can_manage":manage,"can_admin":admin,"restricted":restricted}),
    ))
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/views",request_body=SavedView,responses((status=200,description="Saved named business view")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn save_view(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(q): Json<SavedView>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = scoped_read::begin(&s.db, org, user).await?;
    if !validate_view_scope(&mut tx, org, &q.params).await? {
        return Err(AppError::Validation(
            "Unavailable or invalid view parameters".into(),
        ));
    }
    let restricted: bool = sqlx::query_scalar("SELECT current_schema()='cmdb_scoped'")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    if q.shared {
        if restricted {
            return Err(AppError::Forbidden(
                "Sharing requires whole-environment access".into(),
            ));
        }
        require_permission(&s.db, user, org, Permission::ManageCmdb).await?;
    }
    let id:Uuid=sqlx::query_scalar("INSERT INTO cmdb_saved_views(organization_id,owner_id,name,shared,params) VALUES ($1,$2,$3,$4,$5)
        ON CONFLICT(organization_id,owner_id,name) DO UPDATE SET shared=excluded.shared,params=excluded.params RETURNING id")
        .bind(org).bind(user).bind(name(&q.name)?).bind(q.shared).bind(q.params).fetch_one(&s.db).await?;
    Ok(Json(json!({"data":{"id":id}})))
}

#[utoipa::path(delete,path="/api/v1/orgs/{org_id}/cmdb/views/{id}",responses((status=200,description="Remove own saved view")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn delete_view(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    if sqlx::query(
        "DELETE FROM cmdb_saved_views WHERE organization_id=$1 AND owner_id=$2 AND id=$3",
    )
    .bind(org)
    .bind(c.user_id()?)
    .bind(id)
    .execute(&s.db)
    .await?
    .rows_affected()
        == 0
    {
        return Err(AppError::NotFound("View".into()));
    }
    Ok(Json(json!({"data":{"id":id}})))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/business-sets",responses((status=200,description="Visible business sets and memberships")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn sets(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',s.id,'name',s.name,'rule',s.rule,'members',
         (SELECT coalesce(jsonb_agg(jsonb_build_object('by',dimension,'id',subject_id) ORDER BY dimension,subject_id),'[]') FROM cmdb_effective_set_members WHERE set_id=s.id))
         FROM cmdb_business_sets s WHERE organization_id=$1 ORDER BY lower(name),id").bind(org).fetch_all(&mut *tx).await?;
    Ok(Json(json!({"data":rows})))
}

async fn save_set_inner(
    s: AppState,
    user: Uuid,
    org: Uuid,
    id: Option<Uuid>,
    mut q: SetInput,
) -> AppResult<Json<Value>> {
    require_permission(&s.db, user, org, Permission::ManageCmdb).await?;
    if q.rule.is_some() && !q.members.is_empty() {
        return Err(AppError::Validation(
            "Choose a rule or manual membership".into(),
        ));
    }
    if (q.members.is_empty() && q.rule.is_none()) || q.members.len() > 200 {
        return Err(AppError::Validation("Choose 1–200 business members".into()));
    }
    let mut tx = s.db.begin().await?;
    if let Some(rule) = q.rule.as_mut() {
        let workspace = super::business_enums::rule_workspace(&mut tx, org).await?;
        super::business_enums::lock_workspace(&mut tx, workspace).await?;
        if let Some(id) = id {
            // Older editors send team/class but do not know the enum predicate. An empty map explicitly clears it.
            let stored: Option<serde_json::Value>=sqlx::query_scalar("SELECT rule->'enum_values' FROM cmdb_business_sets WHERE organization_id=$1 AND id=$2 FOR UPDATE")
                .bind(org).bind(id).fetch_optional(&mut *tx).await?.flatten();
            if rule.enum_values.is_none() {
                rule.enum_values =
                    stored
                        .map(serde_json::from_value)
                        .transpose()
                        .map_err(|_| {
                            AppError::Validation("Invalid stored business enum predicate".into())
                        })?;
            }
        }
        super::business_enums::validate_rule(&mut tx, workspace, rule).await?;
    }
    for m in &q.members {
        if !matches!(m.by.as_str(), "service" | "application" | "product")
            || !exists(&mut tx, org, &m.by, m.id).await?
        {
            return Err(AppError::Validation(
                "Business set member outside catalog".into(),
            ));
        }
    }
    let label = name(&q.name)?;
    let set = if let Some(id) = id {
        let row: Option<Uuid> = sqlx::query_scalar(
            "UPDATE cmdb_business_sets SET name=$3 WHERE organization_id=$1 AND id=$2 RETURNING id",
        )
        .bind(org)
        .bind(id)
        .bind(label)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| {
            if error
                .as_database_error()
                .is_some_and(|e| e.is_unique_violation())
            {
                AppError::Conflict("Business set name exists".into())
            } else {
                error.into()
            }
        })?;
        row.ok_or_else(|| AppError::NotFound("Business set".into()))?
    } else {
        sqlx::query_scalar("INSERT INTO cmdb_business_sets(organization_id,name,created_by) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING RETURNING id").bind(org).bind(label).bind(user).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::Conflict("Business set name exists".into()))?
    };
    sqlx::query("UPDATE cmdb_business_sets SET rule=$2 WHERE id=$1")
        .bind(set)
        .bind(q.rule.as_ref().map(sqlx::types::Json))
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM cmdb_business_set_members WHERE set_id=$1")
        .bind(set)
        .execute(&mut *tx)
        .await?;
    for m in q.members {
        sqlx::query(
            "INSERT INTO cmdb_business_set_members VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
        )
        .bind(set)
        .bind(m.by)
        .bind(m.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":set}})))
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/business-sets",request_body=SetInput,responses((status=200,description="Create business set")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn create_set(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(q): Json<SetInput>,
) -> AppResult<Json<Value>> {
    save_set_inner(s, c.user_id()?, org, None, q).await
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/cmdb/business-sets/{id}",request_body=SetInput,responses((status=200,description="Replace business set")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn update_set(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(q): Json<SetInput>,
) -> AppResult<Json<Value>> {
    save_set_inner(s, c.user_id()?, org, Some(id), q).await
}
#[utoipa::path(delete,path="/api/v1/orgs/{org_id}/cmdb/business-sets/{id}",responses((status=200,description="Remove business set")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn delete_set(
    State(s): State<AppState>,
    Extension(_c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    if sqlx::query("DELETE FROM cmdb_business_sets WHERE id=$1 AND organization_id=$2")
        .bind(id)
        .bind(org)
        .execute(&s.db)
        .await?
        .rows_affected()
        == 0
    {
        return Err(AppError::NotFound("Business set".into()));
    }
    Ok(Json(json!({"data":{"id":id}})))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/reader-scopes",responses((status=200,description="Environment business-reader assignments")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn readers(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    require_permission(&s.db, c.user_id()?, org, Permission::AdminOrg).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',u.id,'name',u.display_name,'restricted',r.user_id IS NOT NULL,'grants',
      (SELECT coalesce(jsonb_agg(jsonb_build_object('by',dimension,'id',subject_id)),'[]') FROM cmdb_business_grants g WHERE g.user_id=u.id AND g.organization_id=$1))
      FROM organization_members m JOIN users u ON u.id=m.user_id LEFT JOIN cmdb_business_readers r ON r.organization_id=$1 AND r.user_id=u.id
      WHERE m.organization_id=$1 AND u.id<>$2 ORDER BY u.display_name,u.id").bind(org).bind(c.user_id()?).fetch_all(&s.db).await?;
    Ok(Json(json!({"data":rows})))
}

#[utoipa::path(put,path="/api/v1/orgs/{org_id}/cmdb/reader-scopes/{id}",request_body=ReaderScope,responses((status=200,description="Configure environment business read scope")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn set_reader(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Json(q): Json<ReaderScope>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    require_permission(&s.db, actor, org, Permission::AdminOrg).await?;
    if actor == id || q.grants.len() > 200 {
        return Err(AppError::Validation("Invalid reader assignment".into()));
    }
    let mut tx = s.db.begin().await?;
    let member:Option<Uuid>=sqlx::query_scalar("SELECT user_id FROM organization_members WHERE organization_id=$1 AND user_id=$2 FOR UPDATE").bind(org).bind(id).fetch_optional(&mut *tx).await?;
    if member.is_none() {
        return Err(AppError::NotFound("Environment member".into()));
    }
    sqlx::query("DELETE FROM cmdb_business_readers WHERE organization_id=$1 AND user_id=$2")
        .bind(org)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if q.restricted {
        sqlx::query("INSERT INTO cmdb_business_readers VALUES($1,$2)")
            .bind(org)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for m in &q.grants {
            if !matches!(m.by.as_str(), "team" | "product")
                || !exists(&mut tx, org, &m.by, m.id).await?
            {
                return Err(AppError::Validation("Invalid reader subject".into()));
            }
            sqlx::query(
                "INSERT INTO cmdb_business_grants VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
            )
            .bind(org)
            .bind(id)
            .bind(&m.by)
            .bind(m.id)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,resource_type,resource_id,field_changes,source) VALUES ($1,$2,'update','reader_scope',$3,$4,'user')")
        .bind(org).bind(actor).bind(id).bind(json!({"restricted":q.restricted,"grants":q.grants.iter().map(|g|json!({"by":g.by,"id":g.id})).collect::<Vec<_>>()})).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id,"restricted":q.restricted}})))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/visibility",responses((status=200,description="Current viewer's CMDB authorization fingerprint")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn visibility(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = scoped_read::begin(&s.db, org, user).await?;
    let (revision, access_revision, restricted): (String, String, bool) = sqlx::query_as(
        r#"WITH access AS (
            SELECT md5(jsonb_build_array(
                $2::uuid, current_schema()='cmdb_scoped',
                (SELECT jsonb_agg(jsonb_build_array(dimension,subject_id) ORDER BY dimension,subject_id)
                 FROM cmdb_business_grants WHERE organization_id=$1 AND user_id=$2),
                (SELECT jsonb_agg(jsonb_build_array(g.service_id,g.action) ORDER BY g.service_id,g.action)
                 FROM cmdb_maintenance_grants g JOIN workspace_environments e USING(workspace_id) WHERE e.organization_id=$1 AND g.user_id=$2),
                (SELECT cmdb_maintenance_admin(workspace_id,$2) FROM workspace_environments WHERE organization_id=$1),
                (SELECT jsonb_agg(role_id ORDER BY role_id) FROM user_roles WHERE organization_id=$1 AND user_id=$2),
                EXISTS(SELECT FROM workspace_catalog_editors ce JOIN workspace_environments e USING(workspace_id)
                       WHERE e.organization_id=$1 AND ce.user_id=$2)
            )::text) AS revision
        )
        SELECT md5(jsonb_build_array(
            access.revision,
            (SELECT md5(string_agg(concat_ws('/',i.deployment_id,i.item,i.version),',' ORDER BY i.deployment_id,i.item)) FROM cmdb_ownership_items i JOIN services d ON d.id=i.deployment_id WHERE d.organization_id=$1 AND d.deleted_at IS NULL),
            (SELECT version FROM workspace_business_enum_schemas JOIN workspace_environments USING(workspace_id)
             WHERE organization_id=$1),
            (SELECT md5(string_agg(concat_ws('/',f.id,f.team_id,f.application_id,f.service_class,f.enum_values::text),',' ORDER BY f.id))
             FROM business_service_fields f JOIN workspace_environments e USING(workspace_id) WHERE e.organization_id=$1),
            (SELECT md5(string_agg(concat_ws('/',b.id,m.dimension,m.subject_id),',' ORDER BY b.id,m.dimension,m.subject_id))
             FROM cmdb_business_sets b LEFT JOIN cmdb_effective_set_members m ON m.set_id=b.id WHERE b.organization_id=$1),
            CASE WHEN current_schema()='cmdb_scoped' THEN (
                SELECT md5(string_agg(concat_ws('/',d.id,d.owner_id,b.ci_id,b.role),',' ORDER BY d.id,b.ci_id))
                FROM services d LEFT JOIN public.service_cis b ON b.service_id=d.id
                WHERE d.organization_id=$1 AND d.deleted_at IS NULL
            ) END
        )::text), access.revision, current_schema()='cmdb_scoped' FROM access"#,
    )
    .bind(org)
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let can_manage = if restricted {
        false
    } else {
        match require_permission(&s.db, user, org, Permission::ManageCmdb).await {
            Ok(()) => true,
            Err(AppError::Forbidden(_)) => false,
            Err(error) => return Err(error),
        }
    };
    Ok(Json(json!({
        "data": revision,
        "meta": {"can_manage": can_manage, "restricted": restricted, "access_revision": access_revision}
    })))
}
