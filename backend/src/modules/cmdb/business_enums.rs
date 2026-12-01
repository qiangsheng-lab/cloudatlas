//! Shared business-enum vocabulary with stable field/choice codes. Schema replacements
//! serialize with assignments and set-rule edits across every environment in the workspace.
use super::{catalog, scoped_read, template_revisions};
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
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgConnection;
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Deserialize, Serialize, utoipa::ToSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BusinessEnumChoice {
    pub code: String,
    pub label: String,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BusinessEnumField {
    pub key: String,
    pub label: String,
    pub choices: Vec<BusinessEnumChoice>,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BusinessEnumSchema {
    pub version: i64,
    pub fields: Vec<BusinessEnumField>,
}
pub(super) type Predicates = BTreeMap<String, Vec<String>>;
pub(super) type Assignments = BTreeMap<String, Option<String>>;

fn invalid(message: &str) -> AppError {
    AppError::Validation(message.to_owned())
}
fn valid_code(code: &str) -> bool {
    code.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && code.len() <= 64
        && code
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}
fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.trim() == label
        && label.chars().count() <= 160
        && !label.chars().any(char::is_control)
}
fn validate_fields(fields: &[BusinessEnumField]) -> AppResult<()> {
    let mut keys = HashSet::new();
    if fields.len() > 64 {
        return Err(invalid("At most 64 business enum fields are supported"));
    }
    for field in fields {
        if !valid_code(&field.key)
            || !valid_label(&field.label)
            || !keys.insert(&field.key)
            || field.choices.is_empty()
            || field.choices.len() > 128
        {
            return Err(invalid(
                "Use unique field keys, a label and 1–128 enum choices",
            ));
        }
        let mut codes = HashSet::new();
        if field
            .choices
            .iter()
            .any(|c| !valid_code(&c.code) || !valid_label(&c.label) || !codes.insert(&c.code))
        {
            return Err(invalid("Use distinct stable choice codes and valid labels"));
        }
    }
    Ok(())
}
pub(super) async fn schema(
    conn: &mut PgConnection,
    workspace: Uuid,
) -> AppResult<BusinessEnumSchema> {
    let row: Option<(i64, sqlx::types::Json<Vec<BusinessEnumField>>)> = sqlx::query_as(
        "SELECT version,fields FROM workspace_business_enum_schemas WHERE workspace_id=$1",
    )
    .bind(workspace)
    .fetch_optional(conn)
    .await?;
    Ok(row
        .map(|(version, fields)| BusinessEnumSchema {
            version,
            fields: fields.0,
        })
        .unwrap_or_else(|| BusinessEnumSchema {
            version: 0,
            fields: Vec::new(),
        }))
}
pub(super) async fn lock_workspace(conn: &mut PgConnection, ws: Uuid) -> AppResult<()> {
    sqlx::query("SELECT id FROM business_workspaces WHERE id=$1 FOR SHARE")
        .bind(ws)
        .fetch_one(conn)
        .await?;
    Ok(())
}
fn options<'a>(fields: &'a [BusinessEnumField], key: &str) -> AppResult<&'a [BusinessEnumChoice]> {
    fields
        .iter()
        .find(|f| f.key == key)
        .map(|f| f.choices.as_slice())
        .ok_or_else(|| invalid("Unknown business enum field in this workspace"))
}
pub(super) async fn validate_patch(
    conn: &mut PgConnection,
    ws: Uuid,
    patch: &Assignments,
) -> AppResult<()> {
    if patch.is_empty() {
        return Ok(());
    }
    lock_workspace(conn, ws).await?;
    let allowed = schema(conn, ws).await?;
    for (key, code) in patch {
        let choices = options(&allowed.fields, key)?;
        if code
            .as_ref()
            .is_some_and(|v| !choices.iter().any(|c| c.code == *v))
        {
            return Err(invalid("Unknown business enum choice for this field"));
        }
    }
    Ok(())
}
pub(super) fn validate_predicates(
    fields: &[BusinessEnumField],
    filters: &Predicates,
) -> AppResult<()> {
    for (key, codes) in filters {
        let allowed = options(fields, key)?;
        let mut seen = HashSet::new();
        if codes.is_empty()
            || codes
                .iter()
                .any(|v| !seen.insert(v) || !allowed.iter().any(|c| c.code == *v))
        {
            return Err(invalid(
                "Select valid distinct enum choices for every rule field",
            ));
        }
    }
    Ok(())
}
pub(super) async fn rule_workspace(conn: &mut PgConnection, org: Uuid) -> AppResult<Uuid> {
    sqlx::query_scalar("SELECT workspace_id FROM workspace_environments WHERE organization_id=$1")
        .bind(org)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| invalid("Dynamic business rules require a shared business catalog"))
}
pub(super) async fn validate_rule(
    conn: &mut PgConnection,
    ws: Uuid,
    rule: &super::business_views::SetRule,
) -> AppResult<()> {
    rule.validate()?;
    if let Some(team) = rule.team_id {
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workspace_teams WHERE workspace_id=$1 AND id=$2)",
        )
        .bind(ws)
        .bind(team)
        .fetch_one(&mut *conn)
        .await?;
        if !found {
            return Err(invalid("Unknown department"));
        }
    }
    if let Some(filters) = &rule.enum_values {
        validate_predicates(&schema(conn, ws).await?.fields, filters)?;
    }
    Ok(())
}
fn response(schema: &BusinessEnumSchema, editable: bool) -> Json<Value> {
    Json(json!({"data":{"version":schema.version,"fields":schema.fields,"can_edit":editable}}))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/catalog/enum-fields",params(("org_id"=Uuid,Path,description="Environment organization")),responses((status=200,description="Shared business field keys, choice codes and localized catalog labels")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn list(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = scoped_read::begin(&s.db, org, user).await?;
    let row: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT e.workspace_id,current_schema()<>'cmdb_scoped' AND EXISTS(
   SELECT FROM workspace_catalog_editors x WHERE x.workspace_id=e.workspace_id AND x.user_id=$2
 ) FROM workspace_environments e WHERE e.organization_id=$1",
    )
    .bind(org)
    .bind(user)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((ws, eligible)) = row else {
        return Ok(response(
            &BusinessEnumSchema {
                version: 0,
                fields: vec![],
            },
            false,
        ));
    };
    let defs = schema(&mut tx, ws).await?;
    tx.commit().await?;
    let edit = if eligible {
        match require_permission(&s.db, user, org, Permission::ManageCmdb).await {
            Ok(()) => true,
            Err(AppError::Forbidden(_)) => false,
            Err(e) => return Err(e),
        }
    } else {
        false
    };
    Ok(response(&defs, edit))
}

#[utoipa::path(put,path="/api/v1/orgs/{org_id}/catalog/enum-fields",params(("org_id"=Uuid,Path,description="Environment organization")),request_body=BusinessEnumSchema,responses((status=200,description="Replaced versioned shared enum vocabulary"),(status=409,description="Stale version or field/choice in use"),(status=422,description="Invalid field or choice")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn replace(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(mut input): Json<BusinessEnumSchema>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    template_revisions::writer(&s.db, org, user).await?;
    let ws = catalog::editor(&s.db, org, user).await?;
    validate_fields(&input.fields)?;
    let mut tx = s.db.begin().await?;
    sqlx::query("SELECT id FROM business_workspaces WHERE id=$1 FOR UPDATE")
        .bind(ws)
        .fetch_one(&mut *tx)
        .await?;
    let stored = schema(&mut tx, ws).await?;
    if stored.version != input.version {
        return Err(AppError::Conflict(
            "Business enum definitions changed; refresh the schema".into(),
        ));
    }
    if stored.fields == input.fields {
        return Ok(response(&stored, true));
    }
    let fields = json!(input.fields);
    let in_use:bool=sqlx::query_scalar("WITH allowed AS (
   SELECT f->>'key' AS key,c->>'code' AS code FROM jsonb_array_elements($2) f CROSS JOIN LATERAL jsonb_array_elements(f->'choices') c
 ), used AS (
   SELECT v.key,v.value AS code FROM workspace_services s CROSS JOIN LATERAL jsonb_each_text(s.enum_values) v WHERE s.workspace_id=$1
   UNION
   SELECT p.key,v.code FROM workspace_environments e JOIN cmdb_business_sets b ON b.organization_id=e.organization_id
   CROSS JOIN LATERAL jsonb_each(b.rule->'enum_values') p CROSS JOIN LATERAL jsonb_array_elements_text(p.value) v(code)
   WHERE e.workspace_id=$1
 ) SELECT EXISTS(SELECT FROM used u WHERE NOT EXISTS(SELECT FROM allowed a WHERE (a.key,a.code)=(u.key,u.code)))")
 .bind(ws).bind(&fields).fetch_one(&mut *tx).await?;
    if in_use {
        return Err(AppError::Conflict(
            "A service or saved business rule uses the field or choice being removed".into(),
        ));
    }
    input.version += 1;
    sqlx::query(
        "INSERT INTO workspace_business_enum_schemas(workspace_id,version,fields) VALUES($1,$2,$3)
  ON CONFLICT(workspace_id) DO UPDATE SET version=excluded.version,fields=excluded.fields",
    )
    .bind(ws)
    .bind(input.version)
    .bind(fields)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO ci_audit_logs(organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes)
 VALUES($1,$2,'update','user','business_enum_schema',$3,'Business enum fields',$4)")
 .bind(org).bind(user).bind(ws.to_string()).bind(json!({"before":stored,"after":input})).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(response(&input, true))
}
