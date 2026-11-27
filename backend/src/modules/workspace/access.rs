use super::*;
async fn administrator(db: &mut PgConnection, w: Uuid, u: Uuid) -> AppResult<()> {
    if !sqlx::query_scalar::<_, bool>("SELECT workspace_access_admin($1,$2)")
        .bind(w)
        .bind(u)
        .fetch_one(db)
        .await?
    {
        return Err(AppError::Forbidden(
            "Workspace access administrator required".into(),
        ));
    }
    Ok(())
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/visibility",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Workspace authorization revision")))]
pub async fn visibility(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, false).await?;
    let data:Value=sqlx::query_scalar("SELECT jsonb_build_object('access_admin',workspace_access_admin($1,$2),'revision',md5(jsonb_build_array(
       workspace_access_admin($1,$2),(SELECT jsonb_agg(to_jsonb(a) ORDER BY a.account_id) FROM workspace_accounts($1,$2) a),
       (SELECT jsonb_agg(to_jsonb(f) ORDER BY f.id) FROM workspace_expense_accounts($1,$2) f),
       (SELECT jsonb_agg(to_jsonb(p) ORDER BY service_id) FROM workspace_catalog_access($1,$2) p),
       (SELECT jsonb_agg(to_jsonb(d) ORDER BY deployment_id) FROM workspace_deployment_access($1,$2) d),
       (SELECT jsonb_agg(product_id ORDER BY product_id) FROM workspace_product_readers WHERE workspace_id=$1 AND user_id=$2)
    )::text))").bind(w).bind(u).fetch_one(&mut *tx).await?;
    Ok(Json(json!({"data":data})))
}
#[utoipa::path(get,path="/api/v1/workspaces/{ws}/read-grants",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Workspace access administration directory and audit")))]
pub async fn directory(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    let mut tx = transaction(&s, w, actor, false).await?;
    administrator(&mut tx, w, actor).await?;
    let data:Value=sqlx::query_scalar("SELECT jsonb_build_object(
      'members',coalesce((SELECT jsonb_agg(jsonb_build_object('id',u.id,'name',u.display_name,'email',u.email) ORDER BY u.display_name,u.id) FROM users u WHERE workspace_member($1,u.id)),'[]'),
      'accounts',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY name,id) FROM cloud_accounts WHERE workspace_id=$1 AND deleted_at IS NULL),'[]'),
      'products',coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY name,id) FROM workspace_products WHERE workspace_id=$1),'[]'),
      'grants',coalesce((SELECT jsonb_agg(to_jsonb(g) ORDER BY kind,resource_id,user_id) FROM (
        SELECT 'account' AS kind,account_id AS resource_id,user_id FROM workspace_account_readers WHERE workspace_id=$1
        UNION SELECT 'account',account_id,user_id FROM workspace_imported_account_readers WHERE workspace_id=$1
        UNION SELECT 'expense',account_id,user_id FROM workspace_expense_readers WHERE workspace_id=$1
        UNION SELECT 'product',product_id,user_id FROM workspace_product_readers WHERE workspace_id=$1) g),'[]'),
      'history',coalesce((SELECT jsonb_agg(to_jsonb(h) ORDER BY created_at DESC,id DESC) FROM (
        SELECT l.id,l.action,l.kind,l.resource_id,l.subject_id,l.created_at,coalesce(u.display_name,l.source) actor FROM workspace_access_audit l
        LEFT JOIN users u ON u.id=l.actor_id WHERE l.workspace_id=$1 AND l.action IN ('grant','revoke','bootstrap') ORDER BY l.created_at DESC,l.id DESC LIMIT 50) h),'[]'))")
      .bind(w).fetch_one(&mut *tx).await?;
    Ok(Json(json!({"data":data})))
}
async fn change(
    s: AppState,
    c: Claims,
    ids: (Uuid, String, Uuid, Uuid),
    allow: bool,
) -> AppResult<Json<Value>> {
    let (w, kind, id, user) = ids;
    let actor = c.user_id()?;
    let mut tx = transaction(&s, w, actor, true).await?;
    administrator(&mut tx, w, actor).await?;
    let changed: bool = sqlx::query_scalar("SELECT CASE WHEN $3='expense' THEN workspace_set_expense_reader($1,$2,$4,$5,$6) ELSE workspace_set_reader($1,$2,$3,$4,$5,$6) END")
        .bind(w)
        .bind(actor)
        .bind(&kind)
        .bind(id)
        .bind(user)
        .bind(allow)
        .fetch_one(&mut *tx)
        .await
        .map_err(
            |e| match e.as_database_error().and_then(|e| e.code()).as_deref() {
                Some("22023") => AppError::Validation(
                    "Select an active workspace member and a resource in this workspace".into(),
                ),
                _ => e.into(),
            },
        )?;
    tx.commit().await?;
    Ok(Json(json!({"data":{"changed":changed,"granted":allow}})))
}
#[utoipa::path(put,path="/api/v1/workspaces/{ws}/read-grants/{kind}/{resource}/{recipient}",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Grant one resource read action")))]
pub async fn grant(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(ids): Path<(Uuid, String, Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    change(s, c, ids, true).await
}
#[utoipa::path(delete,path="/api/v1/workspaces/{ws}/read-grants/{kind}/{resource}/{recipient}",tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Revoke one explicit read grant")))]
pub async fn revoke(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(ids): Path<(Uuid, String, Uuid, Uuid)>,
) -> AppResult<Json<Value>> {
    change(s, c, ids, false).await
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceMemberInput {
    email: String,
}
#[utoipa::path(post,path="/api/v1/workspaces/{ws}/read-members",request_body=WorkspaceMemberInput,tag="workspace",security(("bearer_auth"=[])),responses((status=200,description="Add an existing identity to the workspace directory without environment roles")))]
pub async fn add_member(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(w): Path<Uuid>,
    Json(b): Json<WorkspaceMemberInput>,
) -> AppResult<Json<Value>> {
    let u = c.user_id()?;
    let mut tx = transaction(&s, w, u, true).await?;
    administrator(&mut tx, w, u).await?;
    let ids:Vec<Uuid>=sqlx::query_scalar("SELECT id FROM users WHERE lower(email)=lower($1) AND is_active AND deleted_at IS NULL FOR SHARE").bind(b.email.trim()).fetch_all(&mut *tx).await?;
    let [id] = ids.as_slice() else {
        return Err(AppError::Validation(
            "Enter one active registered email address".into(),
        ));
    };
    let n=sqlx::query("INSERT INTO workspace_directory_members(workspace_id,user_id) VALUES($1,$2) ON CONFLICT DO NOTHING").bind(w).bind(id).execute(&mut *tx).await?.rows_affected();
    if n > 0 {
        audit(&mut tx, w, u, "member", *id, "add_member", json!({})).await?
    }
    tx.commit().await?;
    Ok(Json(json!({"data":{"id":id,"changed":n>0}})))
}
