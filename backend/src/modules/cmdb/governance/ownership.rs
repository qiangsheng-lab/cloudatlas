use super::*;
use sqlx::PgConnection;
use std::collections::HashSet;

#[derive(Serialize, Deserialize, utoipa::ToSchema)]
pub struct OwnershipBatch {
    ci_ids: Vec<Uuid>,
    action: String,
    from_deployment: Option<Uuid>,
    to_deployment: Option<Uuid>,
    catalog_service: Option<Uuid>,
    role: Option<String>,
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ApplyPreview {
    operation_id: Uuid,
}

impl OwnershipBatch {
    fn validate(&self) -> AppResult<()> {
        let valid_target = self.to_deployment.is_some() || self.catalog_service.is_some();
        let valid = match self.action.as_str() {
            "bind" => self.from_deployment.is_none() && valid_target,
            "transfer" => {
                self.from_deployment.is_some()
                    && valid_target
                    && self.from_deployment != self.to_deployment
            }
            "remove" => self.from_deployment.is_some() && !valid_target,
            _ => false,
        };
        if !valid
            || self.ci_ids.is_empty()
            || self.ci_ids.len() > 200
            || self.ci_ids.iter().collect::<HashSet<_>>().len() != self.ci_ids.len()
            || self
                .role
                .as_ref()
                .is_some_and(|v| v.trim().is_empty() || v.chars().count() > 100)
        {
            return Err(AppError::Validation(
                "Choose 1 to 200 distinct CIs and valid source/target deployments".into(),
            ));
        }
        Ok(())
    }
}

async fn bindings(db: &mut PgConnection, org: Uuid, id: Uuid) -> AppResult<Value> {
    Ok(sqlx::query_scalar("SELECT coalesce(jsonb_agg(jsonb_build_object('id',b.id,'deployment_id',d.id,'role',b.role) ORDER BY d.id),'[]') FROM service_cis b JOIN services d ON d.id=b.service_id WHERE b.ci_id=$1 AND d.organization_id=$2 AND d.deleted_at IS NULL").bind(id).bind(org).fetch_one(db).await?)
}

async fn target(
    db: &mut PgConnection,
    org: Uuid,
    actor: Uuid,
    b: &OwnershipBatch,
    create: bool,
) -> AppResult<Option<Uuid>> {
    let mut ws = None;
    if let Some(service) = b.catalog_service {
        ws=Some(sqlx::query_scalar::<_,Uuid>("SELECT s.workspace_id FROM workspace_services s JOIN workspace_environments e ON e.workspace_id=s.workspace_id WHERE s.id=$1 AND e.organization_id=$2 FOR UPDATE OF s").bind(service).bind(org).fetch_optional(&mut *db).await?.ok_or_else(||AppError::NotFound("Catalog service".into()))?);
    }
    if let Some(id) = b.to_deployment {
        let allowed:Option<Uuid>=sqlx::query_scalar("SELECT d.id FROM services d WHERE d.id=$1 AND d.organization_id=$2 AND d.deleted_at IS NULL AND ($3::uuid IS NULL OR EXISTS(SELECT 1 FROM workspace_service_deployments m WHERE m.organization_id=$2 AND m.deployment_id=d.id AND m.catalog_service_id=$3)) FOR SHARE OF d").bind(id).bind(org).bind(b.catalog_service).fetch_optional(&mut *db).await?;
        return allowed
            .map(Some)
            .ok_or_else(|| AppError::NotFound("Target deployment".into()));
    }
    if let (Some(ws), Some(service)) = (ws, b.catalog_service) {
        let existing:Option<Uuid>=sqlx::query_scalar("SELECT d.id FROM workspace_service_deployments m JOIN services d ON d.id=m.deployment_id WHERE m.organization_id=$1 AND m.catalog_service_id=$2 AND m.is_default AND d.deleted_at IS NULL FOR SHARE OF m,d").bind(org).bind(service).fetch_optional(&mut *db).await?;
        if existing.is_some() || !create {
            return Ok(existing);
        }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO services(id,organization_id,name,created_by) VALUES($1,$2,$3,$4)")
            .bind(id)
            .bind(org)
            .bind(format!("deployment-{id}"))
            .bind(actor)
            .execute(&mut *db)
            .await?;
        sqlx::query("INSERT INTO workspace_service_deployments(workspace_id,organization_id,catalog_service_id,deployment_id,is_default) VALUES($1,$2,$3,$4,true)").bind(ws).bind(org).bind(service).bind(id).execute(db).await?;
        return Ok(Some(id));
    }
    Ok(None)
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/ownership/preview",request_body=OwnershipBatch,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Review bindings without creating deployments or changing CIs")))]
pub async fn preview(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<OwnershipBatch>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    require_permission(&s.db, actor, org, Permission::ManageCmdb).await?;
    b.validate()?;
    let mut tx = s.db.begin().await?;
    let dest = target(&mut tx, org, actor, &b, false).await?;
    if b.from_deployment.is_some() && dest == b.from_deployment {
        return Err(AppError::Validation(
            "Transfer requires a different deployment".into(),
        ));
    }
    if let Some(from) = b.from_deployment {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM services WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL",
        )
        .bind(org)
        .bind(from)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Source deployment".into()))?;
    }
    let op = Uuid::new_v4();
    let mut request = json!(b);
    request["resolved_target"] = json!(dest);
    sqlx::query("DELETE FROM cmdb_ownership_operations WHERE created_at < now()-interval '7 days'")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO cmdb_ownership_operations(id,organization_id,user_id,request) VALUES($1,$2,$3,$4)").bind(op).bind(org).bind(actor).bind(request).execute(&mut *tx).await?;
    let snapshots: Vec<(Uuid, Option<String>, Value)> = sqlx::query_as(
        "SELECT chosen.id,coalesce(nullif(c.display_name,''),c.name),
                coalesce(jsonb_agg(jsonb_build_object('id',b.id,'deployment_id',d.id,'role',b.role)
                  ORDER BY d.id) FILTER (WHERE d.id IS NOT NULL),'[]')
         FROM unnest($2::uuid[]) WITH ORDINALITY chosen(id,ord)
         LEFT JOIN cis c ON c.id=chosen.id AND c.organization_id=$1 AND c.deleted_at IS NULL
         LEFT JOIN service_cis b ON b.ci_id=c.id
         LEFT JOIN services d ON d.id=b.service_id AND d.organization_id=$1 AND d.deleted_at IS NULL
         GROUP BY chosen.ord,chosen.id,c.id ORDER BY chosen.ord",
    )
    .bind(org)
    .bind(&b.ci_ids)
    .fetch_all(&mut *tx)
    .await?;
    let mut rows = Vec::with_capacity(snapshots.len());
    for (ci, name, before) in snapshots {
        let has_source = b.from_deployment.is_none_or(|id| {
            before
                .as_array()
                .into_iter()
                .flatten()
                .any(|v| v["deployment_id"] == json!(id))
        });
        let reason = if name.is_none() {
            Some("unavailable")
        } else if !has_source {
            Some("source_missing")
        } else {
            None
        };
        rows.push(json!({"ci_id":ci,"name":name,"before":before,"reason":reason}));
    }
    sqlx::query(
        "INSERT INTO cmdb_ownership_operation_items(operation_id,ci_id,before_bindings,result)
         SELECT $1,r.ci_id,r.before,CASE WHEN r.reason IS NOT NULL THEN
             jsonb_build_object('ci_id',r.ci_id,'status','rejected','reason',r.reason) END
         FROM jsonb_to_recordset($2) r(ci_id uuid,before jsonb,reason text)",
    )
    .bind(op)
    .bind(json!(rows))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"data":{"operation_id":op,"rows":rows,"target":dest,"creates_default":dest.is_none() && b.catalog_service.is_some(),"request":b}}),
    ))
}

// When the preview authorized creation, only this operation may choose the new default.
// A default created or remapped by a different request requires a fresh preview.
async fn reviewed_target(
    db: &mut PgConnection,
    org: Uuid,
    actor: Uuid,
    op: Uuid,
    b: &OwnershipBatch,
    expected: Option<Uuid>,
) -> AppResult<Option<Uuid>> {
    let current = target(db, org, actor, b, false).await?;
    if current != expected {
        return Err(AppError::Conflict("The target has changed".into()));
    }
    if current.is_none() && b.catalog_service.is_some() {
        let created = target(db, org, actor, b, true).await?;
        sqlx::query("UPDATE cmdb_ownership_operations SET request=jsonb_set(request,'{resolved_target}',to_jsonb($2::uuid)) WHERE id=$1")
            .bind(op).bind(created).execute(db).await?;
        return Ok(created);
    }
    Ok(current)
}

async fn apply_one(
    db: &sqlx::PgPool,
    org: Uuid,
    actor: Uuid,
    op: Uuid,
    ci: Uuid,
    b: &OwnershipBatch,
) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    // Protect predicates covering existing single-CI bind/remove callers as well.
    sqlx::query("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE")
        .execute(&mut *tx)
        .await?;
    let (snapshot,cached,expected,expired):(Value,Option<Value>,Option<Uuid>,bool)=sqlx::query_as("SELECT i.before_bindings,i.result,(o.request->>'resolved_target')::uuid,o.created_at<now()-interval '30 minutes' FROM cmdb_ownership_operation_items i JOIN cmdb_ownership_operations o ON o.id=i.operation_id WHERE o.organization_id=$1 AND o.user_id=$2 AND i.operation_id=$3 AND i.ci_id=$4 FOR UPDATE OF i").bind(org).bind(actor).bind(op).bind(ci).fetch_one(&mut *tx).await?;
    if let Some(result) = cached {
        return Ok(result);
    }
    let name:Option<String>=sqlx::query_scalar("SELECT coalesce(nullif(display_name,''),name) FROM cis WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL FOR UPDATE").bind(org).bind(ci).fetch_optional(&mut *tx).await?;
    let before = bindings(&mut tx, org, ci).await?;
    let mut status = "conflict";
    let mut reason = None;
    if expired {
        reason = Some("expired");
    } else if name.is_none() {
        status = "rejected";
        reason = Some("unavailable");
    } else if before != snapshot {
        reason = Some("bindings_changed");
    } else {
        match reviewed_target(&mut tx, org, actor, op, b, expected).await {
            Err(AppError::NotFound(_) | AppError::Conflict(_)) => {
                reason = Some("target_changed");
            }
            Err(e) => return Err(e),
            Ok(dest) => {
                if dest.is_some() && dest == b.from_deployment {
                    reason = Some("target_changed");
                } else {
                    let mut changed = 0;
                    if let Some(id) = dest {
                        changed+=sqlx::query("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,$3) ON CONFLICT(service_id,ci_id) DO UPDATE SET role=excluded.role WHERE excluded.role IS NOT NULL AND service_cis.role IS DISTINCT FROM excluded.role").bind(id).bind(ci).bind(&b.role).execute(&mut *tx).await?.rows_affected();
                    }
                    if let Some(id) = b.from_deployment {
                        changed +=
                            sqlx::query("DELETE FROM service_cis WHERE service_id=$1 AND ci_id=$2")
                                .bind(id)
                                .bind(ci)
                                .execute(&mut *tx)
                                .await?
                                .rows_affected();
                    }
                    status = if changed > 0 { "applied" } else { "unchanged" };
                    if changed > 0 {
                        let after = bindings(&mut tx, org, ci).await?;
                        let catalog:Value=sqlx::query_scalar("SELECT coalesce(jsonb_agg(jsonb_build_object('deployment_id',d.id,'service_id',m.catalog_service_id,'application_id',s.application_id,'product_id',a.product_id,'team_id',s.team_id)),'[]') FROM services d LEFT JOIN workspace_service_deployments m ON m.deployment_id=d.id AND m.organization_id=$1 LEFT JOIN workspace_catalog_services s ON s.id=m.catalog_service_id AND s.workspace_id=m.workspace_id LEFT JOIN workspace_applications a ON a.id=s.application_id AND a.workspace_id=s.workspace_id WHERE d.organization_id=$1 AND d.id=ANY($2)").bind(org).bind([dest,b.from_deployment].into_iter().flatten().collect::<Vec<_>>()).fetch_one(&mut *tx).await?;
                        sqlx::query("INSERT INTO ci_audit_logs(ci_id,organization_id,user_id,operation,source,resource_type,resource_id,resource_name,field_changes) VALUES($1,$2,$3,'ownership','user','ci',$4,$5,$6)").bind(ci).bind(org).bind(actor).bind(ci.to_string()).bind(name).bind(json!({"operation_id":op,"action":b.action,"before":before,"after":after,"catalog":catalog})).execute(&mut *tx).await?;
                    }
                }
            }
        }
    }
    let result = json!({"ci_id":ci,"status":status,"reason":reason});
    sqlx::query(
        "UPDATE cmdb_ownership_operation_items SET result=$3 WHERE operation_id=$1 AND ci_id=$2",
    )
    .bind(op)
    .bind(ci)
    .bind(&result)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result)
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/ownership/apply",request_body=ApplyPreview,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Apply a scoped preview with per-CI idempotent results")))]
pub async fn apply(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(p): Json<ApplyPreview>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    require_permission(&s.db, actor, org, Permission::ManageCmdb).await?;
    let req:Value=sqlx::query_scalar("SELECT request FROM cmdb_ownership_operations WHERE id=$1 AND organization_id=$2 AND user_id=$3").bind(p.operation_id).bind(org).bind(actor).fetch_optional(&s.db).await?.ok_or_else(||AppError::NotFound("Ownership preview".into()))?;
    let b: OwnershipBatch =
        serde_json::from_value(req).map_err(|e| AppError::Internal(e.into()))?;
    let mut results = Vec::new();
    for ci in &b.ci_ids {
        let mut attempts = 0;
        loop {
            match apply_one(&s.db, org, actor, p.operation_id, *ci, &b).await {
                Ok(v) => {
                    results.push(v);
                    break;
                }
                Err(AppError::Database(e))
                    if attempts < 3
                        && e.as_database_error()
                            .and_then(|e| e.code())
                            .as_deref()
                            .is_some_and(|v| matches!(v, "40001" | "40P01")) =>
                {
                    attempts += 1
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(Json(
        json!({"data":{"operation_id":p.operation_id,"results":results}}),
    ))
}
