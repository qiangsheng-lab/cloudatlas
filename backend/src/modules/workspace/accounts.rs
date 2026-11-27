use super::*;
use crate::modules::cloud::{
    dto::{CloudAccountResponse, CreateCloudAccountRequest, UpdateCloudAccountRequest},
    handlers as cloud,
    models::CloudAccount,
};
use crate::utils::pagination::{page_meta_json, PageQuery};
use axum::{extract::Query, http::StatusCode};

async fn manage(db: &mut PgConnection, w: Uuid, u: Uuid, id: Uuid) -> AppResult<Uuid> {
    let row:Option<(Uuid,bool)>=sqlx::query_as("SELECT a.organization_id,v.can_manage FROM workspace_accounts($1,$2) v JOIN cloud_accounts a ON a.id=v.account_id WHERE a.id=$3")
        .bind(w).bind(u).bind(id).fetch_optional(db).await?;
    match row {
        Some((org, true)) => Ok(org),
        Some((_, false)) => Err(AppError::Forbidden(
            "Cloud account management permission required".into(),
        )),
        None => Err(missing()),
    }
}
async fn can_create(db: &mut PgConnection, w: Uuid, u: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT FROM workspace_organizations e WHERE e.workspace_id=$1 AND workspace_environment_manager(e.organization_id,$2,false))").bind(w).bind(u).fetch_one(db).await?)
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/cloud-accounts",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Authorized cloud connection summaries")))]
pub async fn list(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(p): Query<PageQuery>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let page = p.resolve(50, 200);
    let(total,can_maintain,data):(i64,bool,Value)=sqlx::query_as("WITH visible AS MATERIALIZED (SELECT * FROM workspace_accounts($1,$2)), sliced AS (
      SELECT jsonb_build_object('id',a.id,'name',a.name,'provider',a.provider,'is_active',a.is_active,
      'credential_status',coalesce(a.credential_status,'pending'),'access_key_tail',a.access_key_tail,'can_manage',v.can_manage,
      'legacy_org_id',CASE WHEN v.legacy_read THEN a.organization_id END,
      'resource_count',a.resource_count,
      'last_sync_at',a.last_sync_at,
      'last_sync_status',a.last_sync_status,
      'currency',a.currency) AS record,lower(a.name) n,a.id
      FROM visible v JOIN cloud_accounts a ON a.id=v.account_id ORDER BY lower(a.name),a.id LIMIT $3 OFFSET $4)
      SELECT (SELECT count(*) FROM visible),EXISTS(SELECT FROM visible WHERE can_manage),coalesce((SELECT jsonb_agg(record ORDER BY n,id) FROM sliced),'[]')")
      .bind(w).bind(u).bind(page.limit).bind(page.offset).fetch_one(&mut *tx).await?;
    Ok(Json(
        json!({"data":data,"meta":page_meta_json(total,&page),"can_maintain":can_maintain,"can_create":can_create(&mut tx,w,u).await?,
        "can_grant":sqlx::query_scalar::<_,bool>("SELECT workspace_access_admin($1,$2)").bind(w).bind(u).fetch_one(&mut *tx).await?}),
    ))
}

async fn neutral_storage(db: &mut PgConnection, w: Uuid) -> AppResult<Uuid> {
    sqlx::query("SELECT id FROM business_workspaces WHERE id=$1 FOR UPDATE")
        .bind(w)
        .fetch_one(&mut *db)
        .await?;
    if let Some(org) = sqlx::query_scalar(
        "SELECT organization_id FROM workspace_inventory_scopes WHERE workspace_id=$1",
    )
    .bind(w)
    .fetch_optional(&mut *db)
    .await?
    {
        return Ok(org);
    }
    let org:Uuid=sqlx::query_scalar("INSERT INTO organizations(name,slug) SELECT name||' · inventory','ws-inventory-'||id FROM business_workspaces WHERE id=$1 RETURNING id")
        .bind(w).fetch_one(&mut *db).await?;
    sqlx::query("INSERT INTO workspace_inventory_scopes VALUES($1,$2)")
        .bind(w)
        .bind(org)
        .execute(db)
        .await?;
    Ok(org)
}

#[utoipa::path(post,path="/api/v1/workspaces/{ws}/cloud-accounts",request_body=CreateCloudAccountRequest,tag="workspace",security(("bearer_auth"=[])),responses((status=201,description="Registered a workspace-owned connection")))]
pub async fn create(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Json(b): Json<CreateCloudAccountRequest>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    if !can_create(&mut tx, w, u).await? {
        return Err(AppError::Forbidden(
            "Cloud account creation permission required".into(),
        ));
    }
    let org = neutral_storage(&mut tx, w).await?;
    let a = cloud::insert_account(&mut tx, org, Some(u), b, &s.config.encryption_key).await?;
    audit(&mut tx, w, u, "account", a.id, "create", json!({})).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"data":a}))))
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/cloud-accounts/{id}",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Management settings for an authorized account manager")))]
pub async fn detail(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let mut tx = transaction(&s, w, c.user_id()?, false).await?;
    manage(&mut tx, w, c.user_id()?, id).await?;
    let q = format!(
        "{} WHERE workspace_id=$1 AND id=$2 AND deleted_at IS NULL",
        cloud::ACCOUNT_SELECT
    );
    let a: CloudAccount = sqlx::query_as(sqlx::AssertSqlSafe(q.as_str()))
        .bind(w)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let has: bool = sqlx::query_scalar(
        "SELECT coalesce(credential_status='configured',false) FROM cloud_accounts WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    Ok(Json(
        json!({"data":CloudAccountResponse::from_account(a,has)}),
    ))
}
#[utoipa::path(put,path="/api/v1/workspaces/{ws}/cloud-accounts/{id}",request_body=UpdateCloudAccountRequest,tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Manage a specific account; credentials are write-only")))]
pub async fn update(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<UpdateCloudAccountRequest>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    let org = manage(&mut tx, w, u, id).await?;
    let credential_change = b.credentials.as_ref().is_some_and(|v| {
        v == "__CLEAR__" || crate::modules::cloud::credentials::credentials_have_content(v)
    });
    let a = cloud::modify_account(&mut tx, org, id, b, &s.config.encryption_key).await?;
    audit(
        &mut tx,
        w,
        u,
        "account",
        id,
        if credential_change {
            "credentials_changed"
        } else {
            "edit"
        },
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"data":a})))
}
#[utoipa::path(delete,path="/api/v1/workspaces/{ws}/cloud-accounts/{id}",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Archive workspace account")))]
pub async fn remove(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    manage(&mut tx, w, u, id).await?;
    sqlx::query("UPDATE cloud_accounts SET deleted_at=now() WHERE id=$1 AND workspace_id=$2")
        .bind(id)
        .bind(w)
        .execute(&mut *tx)
        .await?;
    audit(&mut tx, w, u, "account", id, "archive", json!({})).await?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id}})))
}
#[utoipa::path(post,path="/api/v1/workspaces/{ws}/cloud-accounts/{id}/test",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Test selected cloud connection")))]
pub async fn test(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let scope = crate::modules::cloud::collection::CollectionScope::Workspace {
        workspace: w,
        user: c.user_id()?,
    };
    let account = scope
        .account(&mut *s.db.acquire().await?, id, false)
        .await?;
    cloud::test_connection_with_account(&s, account).await
}
#[utoipa::path(post,path="/api/v1/workspaces/{ws}/cloud-accounts/{id}/sync",tag="workspace",security(("bearer_auth"=[])),responses((status=202,description="Start discovery for the selected account and profile")))]
pub async fn sync(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let u = c.user_id()?;
    let scope = crate::modules::cloud::collection::CollectionScope::Workspace {
        workspace: w,
        user: u,
    };
    let job = cloud::launch_scoped_sync(&s, scope, id, &u.to_string())
        .await?
        .ok_or_else(|| AppError::Conflict("Discovery in progress".into()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"data":super::collection::job_summary(&job,true)})),
    ))
}
#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceDiscoveryProfile {
    regions: Vec<String>,
    pool_id: Option<Uuid>,
    directory_id: Option<Uuid>,
    new_directory: Option<String>,
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/cloud-accounts/{id}/discovery-profile",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Discovery scope, regions and host resource pools")))]
pub async fn profile(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    manage(&mut tx, w, u, id).await?;
    let data:Value=sqlx::query_scalar("SELECT jsonb_build_object('supports_regions',a.provider='alibaba','regions',coalesce(to_jsonb(p.regions),'[]'),
     'directory_id',p.directory_id,'pool_id',d.workspace_pool_id,'pools',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY name,id) FROM workspace_resource_pools WHERE workspace_id=$2),'[]'),
     'default_regions',CASE WHEN jsonb_typeof(a.config->'regions')='array' THEN a.config->'regions' ELSE '[]'::jsonb END)
     FROM cloud_accounts a LEFT JOIN workspace_discovery_profiles p ON p.account_id=a.id LEFT JOIN cmdb_host_directories d ON d.id=p.directory_id WHERE a.id=$1")
     .bind(id).bind(w).fetch_one(&mut *tx).await?;
    Ok(Json(json!({"data":data})))
}
#[utoipa::path(put,path="/api/v1/workspaces/{ws}/cloud-accounts/{id}/discovery-profile",request_body=WorkspaceDiscoveryProfile,tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Save discovery selection for future jobs")))]
pub async fn save_profile(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Json(mut b): Json<WorkspaceDiscoveryProfile>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    let org = manage(&mut tx, w, u, id).await?;
    if !b.regions.is_empty()
        && !sqlx::query_scalar::<_, bool>(
            "SELECT provider='alibaba' FROM cloud_accounts WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(AppError::Validation(
            "This provider uses its configured discovery scope".into(),
        ));
    }
    b.regions.sort();
    b.regions.dedup();
    if b.regions.len() > 120
        || b.regions.iter().any(|r| {
            r.is_empty()
                || r.len() > 64
                || !r
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return Err(AppError::Validation(
            "Enter valid region identifiers".into(),
        ));
    }
    if [
        b.pool_id.is_some(),
        b.directory_id.is_some(),
        b.new_directory.is_some(),
    ]
    .into_iter()
    .filter(|v| *v)
    .count()
        > 1
    {
        return Err(AppError::Validation("Choose one resource pool".into()));
    }
    let pool = if let Some(name) = b.new_directory.as_deref().map(str::trim) {
        if name.is_empty() || name.chars().count() > 160 {
            return Err(AppError::Validation("Choose one resource pool".into()));
        }
        Some(sqlx::query_scalar("INSERT INTO workspace_resource_pools(workspace_id,name) SELECT $1,$2 WHERE NOT EXISTS (SELECT FROM workspace_resource_pools WHERE workspace_id=$1 AND name=$2) RETURNING id")
            .bind(w).bind(name).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::Conflict("A resource pool already uses this name".into()))?)
    } else if let Some(local) = b.directory_id {
        Some(sqlx::query_scalar("SELECT workspace_pool_id FROM cmdb_host_directories WHERE organization_id=$1 AND id=$2 AND workspace_pool_id IS NOT NULL")
            .bind(org).bind(local).fetch_optional(&mut *tx).await?.ok_or_else(missing)?)
    } else {
        b.pool_id
    };
    let directory: Option<Uuid> = if let Some(pool) = pool {
        Some(
            sqlx::query_scalar::<_, Option<Uuid>>("SELECT workspace_pool_directory($1,$2,$3)")
                .bind(w)
                .bind(org)
                .bind(pool)
                .fetch_one(&mut *tx)
                .await?
                .ok_or_else(missing)?,
        )
    } else {
        None
    };
    sqlx::query("INSERT INTO workspace_discovery_profiles(account_id,organization_id,regions,directory_id) VALUES($1,$2,$3,$4)
      ON CONFLICT(account_id) DO UPDATE SET regions=excluded.regions,directory_id=excluded.directory_id")
      .bind(id).bind(org).bind(&b.regions).bind(directory).execute(&mut *tx).await?;
    audit(
        &mut tx,
        w,
        u,
        "account",
        id,
        "discovery_profile",
        json!({"regions":b.regions,"pool_id":pool,"directory_id":directory}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"data":{"regions":b.regions,"pool_id":pool,"directory_id":directory}}),
    ))
}
