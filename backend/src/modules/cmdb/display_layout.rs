use super::analytics_handlers::ensure_org_member;
use crate::middleware::rbac::{require_permission, Permission};
use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};
use axum::{
    extract::{Extension, Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Deserialize, Serialize, Clone, utoipa::ToSchema)]
pub struct FieldGroup {
    id: Uuid,
    name: String,
    attributes: Vec<Uuid>,
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct FieldLayoutRequest {
    revision: i64,
    groups: Vec<FieldGroup>,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ColumnLayoutRequest {
    revision: i64,
    columns: Vec<String>,
}
const STANDARD: [&str; 4] = ["provider", "region", "lifecycle", "tags"];

async fn checked(db: &PgPool, org: Uuid, ty: Uuid, claims: &Claims) -> AppResult<Uuid> {
    let user = claims.user_id()?;
    ensure_org_member(db, org, user).await?;
    let found:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM ci_types WHERE id=$2 AND deleted_at IS NULL AND (organization_id IS NULL OR organization_id=$1))")
        .bind(org).bind(ty).fetch_one(db).await?;
    if !found {
        return Err(AppError::NotFound("CI type not found".into()));
    }
    Ok(user)
}
async fn valid_attributes(db: &mut PgConnection, org: Uuid, ty: Uuid) -> AppResult<HashSet<Uuid>> {
    let rows:Vec<Uuid>=sqlx::query_scalar("SELECT id FROM ci_attributes WHERE ci_type_id=$2 AND (organization_id IS NULL OR organization_id=$1)")
        .bind(org).bind(ty).fetch_all(db).await?;
    Ok(rows.into_iter().collect())
}
fn valid_column(key: &str, attributes: &HashSet<Uuid>) -> bool {
    STANDARD.contains(&key)
        || key
            .strip_prefix("attr:")
            .and_then(|v| v.parse::<Uuid>().ok())
            .is_some_and(|id| attributes.contains(&id) && key == format!("attr:{id}"))
}
fn stale() -> AppError {
    AppError::Conflict("The layout has changed. Reload it before saving.".into())
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/ci-types/{type_id}/field-groups",params(("org_id"=Uuid,Path,description="Environment"),("type_id"=Uuid,Path,description="CI model")),responses((status=200,description="Environment field groups and revision")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn get_groups(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, ty)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let user = checked(&s.db, org, ty, &c).await?;
    let writable=match require_permission(&s.db,user,org,Permission::ManageCmdb).await{
        Ok(())=>sqlx::query_scalar::<_,bool>("SELECT NOT EXISTS(SELECT FROM cmdb_business_readers WHERE organization_id=$1 AND user_id=$2)").bind(org).bind(user).fetch_one(&s.db).await?,
        Err(AppError::Forbidden(_))=>false,
        Err(error)=>return Err(error),
    };
    let mut tx = super::scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let row:Option<(i64,sqlx::types::Json<Vec<FieldGroup>>)>=sqlx::query_as("SELECT revision,groups FROM ci_type_field_layouts WHERE organization_id=$1 AND ci_type_id=$2")
        .bind(org).bind(ty).fetch_optional(&mut *tx).await?;
    let (revision, groups) = row.unwrap_or((0, sqlx::types::Json(vec![])));
    let attrs = valid_attributes(&mut tx, org, ty).await?;
    let mut groups = groups.0;
    for g in &mut groups {
        g.attributes.retain(|a| attrs.contains(a))
    }
    Ok(Json(
        json!({"data":{"revision":revision,"groups":groups,"can_edit":writable}}),
    ))
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/ci-types/{type_id}/field-groups",params(("org_id"=Uuid,Path,description="Environment"),("type_id"=Uuid,Path,description="CI model")),request_body=FieldLayoutRequest,responses((status=200,description="Saved model field groups"),(status=409,description="Layout was concurrently changed")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn put_groups(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, ty)): Path<(Uuid, Uuid)>,
    Json(mut body): Json<FieldLayoutRequest>,
) -> AppResult<Json<Value>> {
    let user = checked(&s.db, org, ty, &c).await?;
    require_permission(&s.db, user, org, Permission::ManageCmdb).await?;
    let mut tx = s.db.begin().await?;
    let attrs = valid_attributes(&mut tx, org, ty).await?;
    let (mut names, mut ids, mut used) = (HashSet::new(), HashSet::new(), HashSet::new());
    if body.groups.len() > 100 {
        return Err(AppError::Validation(
            "At most 100 field groups are supported".into(),
        ));
    }
    for g in &mut body.groups {
        g.name = g.name.trim().to_owned();
        if g.name.is_empty()
            || g.name.chars().count() > 100
            || !ids.insert(g.id)
            || !names.insert(g.name.to_lowercase())
            || g.attributes
                .iter()
                .any(|a| !attrs.contains(a) || !used.insert(*a))
        {
            return Err(AppError::Validation(
                "Field groups require unique IDs, names and visible model attributes".into(),
            ));
        }
    }
    sqlx::query("INSERT INTO ci_type_field_layouts(organization_id,ci_type_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
        .bind(org).bind(ty).execute(&mut *tx).await?;
    let old:Value=sqlx::query_scalar("SELECT groups FROM ci_type_field_layouts WHERE organization_id=$1 AND ci_type_id=$2 AND revision=$3 FOR UPDATE")
        .bind(org).bind(ty).bind(body.revision).fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
    let updated = json!(body.groups);
    let revision:i64=sqlx::query_scalar("UPDATE ci_type_field_layouts SET revision=revision+1,groups=$3 WHERE organization_id=$1 AND ci_type_id=$2 RETURNING revision")
        .bind(org).bind(ty).bind(&updated).fetch_one(&mut *tx).await?;
    sqlx::query("INSERT INTO ci_audit_logs(id,organization_id,user_id,operation,field_changes,source,resource_type,resource_id,resource_name)
        SELECT gen_random_uuid(),$1,$3,'update',$4,'user','ci_type',$2::uuid::text,display_name FROM ci_types WHERE id=$2")
        .bind(org).bind(ty).bind(user).bind(json!({"update_fields":["field_groups"],"pre_data":{"field_groups":old},"cur_data":{"field_groups":updated}})).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"revision":revision,"groups":updated}})))
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/ci-types/{type_id}/columns",params(("org_id"=Uuid,Path,description="Environment"),("type_id"=Uuid,Path,description="CI model")),responses((status=200,description="Ordered optional columns for this user and model")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn get_columns(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, ty)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let user = checked(&s.db, org, ty, &c).await?;
    let mut tx = super::scoped_read::begin(&s.db, org, user).await?;
    let row:Option<(i64,Vec<String>)>=sqlx::query_as("SELECT revision,columns FROM ci_type_column_layouts WHERE organization_id=$1 AND ci_type_id=$2 AND user_id=$3")
        .bind(org).bind(ty).bind(user).fetch_optional(&mut *tx).await?;
    let (revision, mut cols) =
        row.unwrap_or_else(|| (0, STANDARD.iter().map(|v| v.to_string()).collect()));
    let attrs = valid_attributes(&mut tx, org, ty).await?;
    cols.retain(|v| valid_column(v, &attrs));
    Ok(Json(json!({"data":{"revision":revision,"columns":cols}})))
}
#[utoipa::path(put,path="/api/v1/orgs/{org_id}/ci-types/{type_id}/columns",params(("org_id"=Uuid,Path,description="Environment"),("type_id"=Uuid,Path,description="CI model")),request_body=ColumnLayoutRequest,responses((status=200,description="Saved personal column order"),(status=409,description="Layout was concurrently changed")),security(("bearer_auth"=[])),tag="cmdb")]
pub async fn put_columns(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, ty)): Path<(Uuid, Uuid)>,
    Json(body): Json<ColumnLayoutRequest>,
) -> AppResult<Json<Value>> {
    let user = checked(&s.db, org, ty, &c).await?;
    let mut tx = s.db.begin().await?;
    let attrs = valid_attributes(&mut tx, org, ty).await?;
    let mut seen = HashSet::new();
    if body.columns.len() > 200
        || body
            .columns
            .iter()
            .any(|v| !valid_column(v, &attrs) || !seen.insert(v))
    {
        return Err(AppError::Validation(
            "Unknown or duplicate optional column".into(),
        ));
    }
    sqlx::query("INSERT INTO ci_type_column_layouts(organization_id,ci_type_id,user_id) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
        .bind(org).bind(ty).bind(user).execute(&mut *tx).await?;
    let revision:i64=sqlx::query_scalar("UPDATE ci_type_column_layouts SET revision=revision+1,columns=$4 WHERE organization_id=$1 AND ci_type_id=$2 AND user_id=$3 AND revision=$5 RETURNING revision")
        .bind(org).bind(ty).bind(user).bind(&body.columns).bind(body.revision).fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
    tx.commit().await?;
    Ok(Json(
        json!({"data":{"revision":revision,"columns":body.columns}}),
    ))
}
