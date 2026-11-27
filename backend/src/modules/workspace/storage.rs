use super::finance::Scope;
use super::*;
use crate::modules::object_storage::{self, StorageQuery};
use axum::extract::Query;

#[utoipa::path(get,path="/api/v1/workspaces/{ws}/object-storage",tag="object-storage",security(("bearer_auth"=[])),responses((status=200,description="Storage inventory and costs of financially authorized accounts")))]
pub async fn overview(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(q): Query<StorageQuery>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let scope = Scope::load(&mut tx, w, user, q.account_id, q.currency.as_deref()).await?;
    Ok(Json(
        object_storage::overview_read(&mut tx, &scope.ids, &scope.currency, q).await?,
    ))
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/object-storage/bills",tag="object-storage",security(("bearer_auth"=[])),responses((status=200,description="Bill evidence for visible source accounts")))]
pub async fn bills(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Query(q): Query<StorageQuery>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let scope = Scope::load(&mut tx, w, user, q.account_id, q.currency.as_deref()).await?;
    if let Some(bucket) = q.bucket_id {
        bucket_org(&mut tx, bucket, &scope.ids).await?;
    }
    Ok(Json(
        object_storage::bills_read(&mut tx, &scope.ids, &scope.currency, q).await?,
    ))
}
async fn bucket_org(db: &mut PgConnection, id: Uuid, accounts: &[Uuid]) -> AppResult<Uuid> {
    sqlx::query_scalar("SELECT b.organization_id FROM storage_bucket_assets b JOIN cloud_accounts a ON (a.organization_id,a.id)=(b.organization_id,b.cloud_account_id)
      WHERE b.id=$1 AND a.id=ANY($2)").bind(id).bind(accounts).fetch_optional(db).await?.ok_or_else(missing)
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/object-storage/buckets/{id}",tag="object-storage",security(("bearer_auth"=[])),responses((status=200,description="Financial detail for a bucket in an authorized source account")))]
pub async fn detail(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((w, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<StorageQuery>,
) -> AppResult<Json<Value>> {
    let user = c.user_id()?;
    let mut tx = transaction(&s, w, user, false).await?;
    let scope = Scope::load(&mut tx, w, user, q.account_id, q.currency.as_deref()).await?;
    let org = bucket_org(&mut tx, id, &scope.ids).await?;
    let local: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM organization_members WHERE organization_id=$1 AND user_id=$2)
        AND NOT EXISTS(SELECT FROM cmdb_business_readers WHERE organization_id=$1 AND user_id=$2)",
    )
    .bind(org)
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    let mut result = object_storage::detail_read(&mut tx, org, id, &scope.currency, q).await?;
    tx.commit().await?;
    result["data"]["local_org"] = json!(local.then_some(org));
    if local {
        use crate::middleware::rbac::Permission;
        for (key, perm) in [
            ("can_bind", Permission::ManageCmdb),
            ("can_allocate", Permission::ManagePools),
            ("can_import", Permission::ManageCloudAccounts),
        ] {
            result["data"][key] = json!(object_storage::allowed(&s.db, org, user, perm).await?);
        }
    } else {
        result["data"]["imports"] = json!([]);
    }
    Ok(Json(result))
}
