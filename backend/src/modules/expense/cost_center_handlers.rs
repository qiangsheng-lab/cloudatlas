use crate::modules::cmdb::scoped_read::ensure_whole_environment;
use super::settlement::{write_assignment, writer, AssignmentInput};
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    Json,
};
use chrono::{NaiveDate, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};

use super::dto::{CreateCostCenterRequest, UpdateCostCenterRequest};

async fn ensure_org_member(db: &sqlx::PgPool, org_id: Uuid, user_id: Uuid) -> AppResult<()> {
    let row = sqlx::query(
        "SELECT id FROM organization_members WHERE organization_id = $1 AND user_id = $2",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(db)
    .await?;

    if row.is_none() {
        return Err(AppError::Forbidden(
            "You are not a member of this organization".into(),
        ));
    }
    Ok(())
}

fn row_to_json(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id":              r.try_get::<Uuid, _>("id").ok(),
        "organization_id": r.try_get::<Uuid, _>("organization_id").ok(),
        "code":            r.try_get::<String, _>("code").unwrap_or_default(),
        "name":            r.try_get::<String, _>("name").unwrap_or_default(),
        "description":     r.try_get::<Option<String>, _>("description").unwrap_or(None),
        "parent_id":       r.try_get::<Option<Uuid>, _>("parent_id").unwrap_or(None),
        "owner_id":        r.try_get::<Option<Uuid>, _>("owner_id").unwrap_or(None),
        "created_at":      r.try_get::<chrono::DateTime<Utc>, _>("created_at").ok(),
        "updated_at":      r.try_get::<chrono::DateTime<Utc>, _>("updated_at").ok(),
    })
}

// ─── list_cost_centers ────────────────────────────────────────────────────────

pub async fn list_cost_centers(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let rows = sqlx::query(
        "SELECT id, organization_id, code, name, description, parent_id, owner_id, created_at, updated_at
         FROM cost_centers
         WHERE organization_id = $1
         ORDER BY name",
    )
    .bind(org_id)
    .fetch_all(&state.db)
    .await?;

    let data: Vec<Value> = rows.iter().map(row_to_json).collect();
    Ok(Json(
        json!({ "data": data, "meta": { "total": data.len() } }),
    ))
}

// ─── create_cost_center ───────────────────────────────────────────────────────

pub async fn create_cost_center(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Json(body): Json<CreateCostCenterRequest>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    if body.code.trim().is_empty() {
        return Err(AppError::Validation(
            "Cost center code cannot be empty".into(),
        ));
    }
    if body.name.trim().is_empty() {
        return Err(AppError::Validation(
            "Cost center name cannot be empty".into(),
        ));
    }

    let row = sqlx::query(
        r#"INSERT INTO cost_centers (id, organization_id, code, name, description, parent_id, owner_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7)
           RETURNING id, organization_id, code, name, description, parent_id, owner_id, created_at, updated_at"#,
    )
    .bind(Uuid::new_v4())
    .bind(org_id)
    .bind(body.code.trim())
    .bind(body.name.trim())
    .bind(body.description.as_deref())
    .bind(body.parent_id)
    .bind(body.owner_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if e.to_string().contains("unique") || e.to_string().contains("duplicate") {
            AppError::Conflict("A cost center with this code already exists".into())
        } else {
            AppError::Database(e)
        }
    })?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": row_to_json(&row) })),
    ))
}

// ─── get_cost_center ──────────────────────────────────────────────────────────

pub async fn get_cost_center(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;

    let row = sqlx::query(
        "SELECT id, organization_id, code, name, description, parent_id, owner_id, created_at, updated_at
         FROM cost_centers WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Cost center not found".into()))?;

    let org_id: Uuid = row
        .try_get("organization_id")
        .map_err(|_| AppError::NotFound("Cost center not found".into()))?;
    ensure_whole_environment(&state.db, user_id, org_id).await?;

    ensure_org_member(&state.db, org_id, user_id).await?;
    Ok(Json(json!({ "data": row_to_json(&row) })))
}

// ─── update_cost_center ───────────────────────────────────────────────────────

pub async fn update_cost_center(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateCostCenterRequest>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;

    let existing = sqlx::query("SELECT organization_id FROM cost_centers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Cost center not found".into()))?;

    let org_id: Uuid = existing
        .try_get("organization_id")
        .map_err(|_| AppError::NotFound("Cost center not found".into()))?;
    ensure_whole_environment(&state.db, user_id, org_id).await?;
    crate::middleware::rbac::require_permission(
        &state.db,
        user_id,
        org_id,
        crate::middleware::rbac::Permission::AdminOrg,
    )
    .await?;

    let now = Utc::now();
    let row = sqlx::query(
        r#"UPDATE cost_centers
           SET code        = COALESCE($2, code),
               name        = COALESCE($3, name),
               description = COALESCE($4, description),
               parent_id   = COALESCE($5, parent_id),
               owner_id    = COALESCE($6, owner_id),
               updated_at  = $7
           WHERE id = $1
           RETURNING id, organization_id, code, name, description, parent_id, owner_id, created_at, updated_at"#,
    )
    .bind(id)
    .bind(body.code.as_deref())
    .bind(body.name.as_deref())
    .bind(body.description.as_deref())
    .bind(body.parent_id)
    .bind(body.owner_id)
    .bind(now)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Cost center not found".into()))?;

    Ok(Json(json!({ "data": row_to_json(&row) })))
}

// ─── delete_cost_center ───────────────────────────────────────────────────────

pub async fn delete_cost_center(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;

    let existing = sqlx::query("SELECT organization_id FROM cost_centers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Cost center not found".into()))?;

    let org_id: Uuid = existing
        .try_get("organization_id")
        .map_err(|_| AppError::NotFound("Cost center not found".into()))?;
    ensure_whole_environment(&state.db, user_id, org_id).await?;
    crate::middleware::rbac::require_permission(
        &state.db,
        user_id,
        org_id,
        crate::middleware::rbac::Permission::AdminOrg,
    )
    .await?;

    let result = sqlx::query("DELETE FROM cost_centers WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(|error| {
            if error
                .as_database_error()
                .is_some_and(|e| e.is_foreign_key_violation())
            {
                AppError::Conflict(
                    "This cost center is referenced by settlement history or a child center".into(),
                )
            } else {
                AppError::Database(error)
            }
        })?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound("Cost center not found".into()));
    }

    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "message": "Cost center deleted" } })),
    ))
}

// ─── cost_center_expenses ─────────────────────────────────────────────────────

pub async fn cost_center_expenses(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;

    let org_id: Uuid = sqlx::query_scalar("SELECT organization_id FROM cost_centers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Cost center not found".into()))?;
    ensure_whole_environment(&state.db, user_id, org_id).await?;
    let currency = crate::modules::billing::fx::org_currency(&state.db, org_id).await;

    // A bill may reach the same cost center through several services. Count it once.
    let (total_cost, resource_count): (f64, i64) = sqlx::query_as(
        r#"SELECT
               (COALESCE(SUM(e.cost), 0) + COALESCE((SELECT sum(amount) FROM showback_adjustments
                   WHERE organization_id=$2 AND cost_center_id=$1 AND currency=$3 AND
                   posting_date BETWEEN DATE_TRUNC('month', CURRENT_DATE)::date AND CURRENT_DATE),0))::float8 AS total_cost,
               COUNT(DISTINCT (e.cloud_account_id, e.cloud_resource_id)) AS resource_count
           FROM expenses e
           WHERE e.organization_id = $2 AND e.currency = $3
             AND e.date BETWEEN DATE_TRUNC('month', CURRENT_DATE)::date AND CURRENT_DATE
             AND EXISTS (
                 SELECT 1
                 FROM services svc
                 JOIN service_cis sc ON sc.service_id = svc.id
                 JOIN ci_finops_resource_ids c ON c.ci_id = sc.ci_id AND c.organization_id = svc.organization_id
                 CROSS JOIN LATERAL showback_rule_at($2,svc.id,e.date) rule
                 WHERE rule.cost_center_id = $1 AND svc.organization_id = $2 AND svc.deleted_at IS NULL
                   AND c.cloud_resource_id = e.cloud_resource_id
                   AND c.cloud_account_id = e.cloud_account_id
             )"#,
    )
    .bind(id)
    .bind(org_id)
    .bind(&currency)
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({
        "data": {
            "cost_center_id":    id,
            "total_cost":        total_cost,
            "currency":          currency,
            "resource_count":    resource_count,
            "period":            "current_month",
        }
    })))
}

// ─── Business Capabilities (T17 — gap closure) ───────────────────────────────

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct CreateBusinessCapabilityRequest {
    /// An explicit service to which this capability assigns costs.
    pub service_id: Option<Uuid>,
    pub effective_from: Option<NaiveDate>,
    pub name: String,
    pub description: Option<String>,
    /// Owning cost center (validated against the org).
    pub cost_center_id: Option<Uuid>,
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct UpdateBusinessCapabilityRequest {
    pub service_id: Option<Uuid>,
    pub effective_from: Option<NaiveDate>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub cost_center_id: Option<Uuid>,
}

/// GET /api/v1/orgs/{org_id}/business-capabilities
#[utoipa::path(
    get,
    path = "/api/v1/orgs/{org_id}/business-capabilities",
    params(("org_id" = Uuid, Path, description = "Organization ID")),
    responses(
        (status = 200, description = "Business capabilities with their cost centers"),
    ),
    security(("bearer_auth" = [])),
    tag = "expenses",
)]
pub async fn list_business_capabilities(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let rows = sqlx::query(
        r#"SELECT bc.id, bc.name, bc.description, bc.cost_center_id, bc.service_id, bc.created_at,
                  cc.code AS cost_center_code, cc.name AS cost_center_name
           FROM business_capabilities bc
           LEFT JOIN cost_centers cc ON cc.id = bc.cost_center_id
           WHERE bc.organization_id = $1
           ORDER BY bc.name"#,
    )
    .bind(org_id)
    .fetch_all(&state.db)
    .await?;

    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.try_get::<Uuid, _>("id").ok(),
                "name": r.try_get::<String, _>("name").unwrap_or_default(),
                "description": r.try_get::<Option<String>, _>("description").unwrap_or(None),
                "cost_center_id": r.try_get::<Option<Uuid>, _>("cost_center_id").unwrap_or(None),
                "service_id": r.try_get::<Option<Uuid>, _>("service_id").unwrap_or(None),
                "cost_center_code": r.try_get::<Option<String>, _>("cost_center_code").unwrap_or(None),
                "cost_center_name": r.try_get::<Option<String>, _>("cost_center_name").unwrap_or(None),
                "created_at": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at").ok(),
            })
        })
        .collect();

    Ok(Json(json!({ "data": data, "total": data.len() })))
}

/// POST /api/v1/orgs/{org_id}/business-capabilities
#[utoipa::path(
    post,
    path = "/api/v1/orgs/{org_id}/business-capabilities",
    params(("org_id" = Uuid, Path, description = "Organization ID")),
    request_body = CreateBusinessCapabilityRequest,
    responses(
        (status = 201, description = "Capability created"),
        (status = 422, description = "Name empty or cost_center_id not in org"),
    ),
    security(("bearer_auth" = [])),
    tag = "expenses",
)]
pub async fn create_business_capability(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Json(body): Json<CreateBusinessCapabilityRequest>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    if body.name.trim().is_empty() {
        return Err(AppError::Validation(
            "Capability name cannot be empty".into(),
        ));
    }
    if let Some(cc_id) = body.cost_center_id {
        let ok = sqlx::query("SELECT id FROM cost_centers WHERE id = $1 AND organization_id = $2")
            .bind(cc_id)
            .bind(org_id)
            .fetch_optional(&state.db)
            .await?;
        if ok.is_none() {
            return Err(AppError::Validation(
                "cost_center_id does not belong to this organization".into(),
            ));
        }
    }

    let mut tx = writer(&state.db, org_id).await?;
    let row = sqlx::query(
        r#"INSERT INTO business_capabilities (organization_id, name, description, cost_center_id, service_id)
           VALUES ($1, $2, $3, $4, $5)
           RETURNING id, name, created_at"#,
    )
    .bind(org_id)
    .bind(body.name.trim())
    .bind(body.description.as_deref())
    .bind(body.cost_center_id)
    .bind(body.service_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if e.to_string().contains("unique") || e.to_string().contains("duplicate") {
            AppError::Conflict("A business capability already uses this name or service".into())
        } else {
            AppError::Database(e)
        }
    })?;

    if let Some(service_id) = body.service_id {
        write_assignment(
            &mut tx,
            org_id,
            user_id,
            &AssignmentInput {
                service_id,
                cost_center_id: body.cost_center_id,
                effective_from: body
                    .effective_from
                    .unwrap_or_else(|| Utc::now().date_naive()),
            },
            Some(row.get("id")),
        )
        .await?;
    }
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": {
                "id": row.get::<Uuid, _>("id"),
                "name": row.get::<String, _>("name"),
                "created_at": row.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            }
        })),
    ))
}

/// PUT /api/v1/business-capabilities/{id}
#[utoipa::path(
    put,
    path = "/api/v1/business-capabilities/{id}",
    params(("id" = Uuid, Path, description = "Capability ID")),
    request_body = UpdateBusinessCapabilityRequest,
    responses(
        (status = 200, description = "Capability updated"),
        (status = 404, description = "Capability not found"),
        (status = 422, description = "cost_center_id not in org"),
    ),
    security(("bearer_auth" = [])),
    tag = "expenses",
)]
pub async fn update_business_capability(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(capability_id): Path<Uuid>,
    Json(body): Json<UpdateBusinessCapabilityRequest>,
) -> AppResult<Json<Value>> {
    // Org derived from the existing row.
    let existing =
        sqlx::query("SELECT id, organization_id FROM business_capabilities WHERE id = $1")
            .bind(capability_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("Business capability not found".into()))?;
    let org_id: Uuid = existing.try_get("organization_id")?;

    let user_id = claims.user_id()?;
    ensure_whole_environment(&state.db, user_id, org_id).await?;
    crate::middleware::rbac::require_permission(
        &state.db,
        user_id,
        org_id,
        crate::middleware::rbac::Permission::AdminOrg,
    )
    .await?;

    if let Some(cc_id) = body.cost_center_id {
        let ok = sqlx::query("SELECT id FROM cost_centers WHERE id = $1 AND organization_id = $2")
            .bind(cc_id)
            .bind(org_id)
            .fetch_optional(&state.db)
            .await?;
        if ok.is_none() {
            return Err(AppError::Validation(
                "cost_center_id does not belong to this organization".into(),
            ));
        }
    }

    let mut tx = writer(&state.db, org_id).await?;
    let (old_service,old_center): (Option<Uuid>,Option<Uuid>)=sqlx::query_as(
        "SELECT service_id,cost_center_id FROM business_capabilities WHERE organization_id=$1 AND id=$2 FOR UPDATE")
        .bind(org_id).bind(capability_id).fetch_optional(&mut *tx).await?
        .ok_or_else(|| AppError::NotFound("Business capability not found".into()))?;
    if let (Some(old), Some(requested)) = (old_service, body.service_id) {
        if old != requested {
            return Err(AppError::Conflict(
                "This capability is already linked to a service".into(),
            ));
        }
    }
    let center = body.cost_center_id.or(old_center);
    let service = body.service_id.or(old_service);
    if let Some(service_id) = service {
        if service != old_service || center != old_center || body.effective_from.is_some() {
            write_assignment(
                &mut tx,
                org_id,
                user_id,
                &AssignmentInput {
                    service_id,
                    cost_center_id: center,
                    effective_from: body
                        .effective_from
                        .unwrap_or_else(|| Utc::now().date_naive()),
                },
                Some(capability_id),
            )
            .await?;
        }
    }

    let row = sqlx::query(
        r#"UPDATE business_capabilities
           SET name = COALESCE($2, name), description = COALESCE($3, description),
               cost_center_id = $4, service_id=$5
           WHERE id = $1
           RETURNING id, name, description, cost_center_id, service_id"#,
    )
    .bind(capability_id)
    .bind(body.name.as_deref())
    .bind(body.description.as_deref())
    .bind(center)
    .bind(service)
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| {
        if error
            .as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            AppError::Conflict("A business capability already uses this name or service".into())
        } else {
            AppError::Database(error)
        }
    })?;
    tx.commit().await?;

    Ok(Json(json!({
        "data": {
            "id": row.get::<Uuid, _>("id"),
            "name": row.get::<String, _>("name"),
            "description": row.get::<Option<String>, _>("description"),
            "service_id": row.get::<Option<Uuid>,_>("service_id"),
            "cost_center_id": row.get::<Option<Uuid>, _>("cost_center_id"),
        }
    })))
}

/// DELETE /api/v1/business-capabilities/{id}
#[utoipa::path(
    delete,
    path = "/api/v1/business-capabilities/{id}",
    params(("id" = Uuid, Path, description = "Capability ID")),
    responses(
        (status = 204, description = "Capability deleted"),
        (status = 404, description = "Capability not found"),
    ),
    security(("bearer_auth" = [])),
    tag = "expenses",
)]
pub async fn delete_business_capability(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(capability_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let existing =
        sqlx::query("SELECT id, organization_id FROM business_capabilities WHERE id = $1")
            .bind(capability_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("Business capability not found".into()))?;
    let org_id: Uuid = existing.try_get("organization_id")?;

    let user_id = claims.user_id()?;
    ensure_whole_environment(&state.db, user_id, org_id).await?;
    crate::middleware::rbac::require_permission(
        &state.db,
        user_id,
        org_id,
        crate::middleware::rbac::Permission::AdminOrg,
    )
    .await?;

    let mut tx = writer(&state.db, org_id).await?;
    // Retire this capability's active and scheduled rules prospectively.
    // Independent manual decisions and already issued reports stay authoritative.
    sqlx::query(
        "WITH linked AS (SELECT service_id FROM business_capabilities WHERE id=$1 AND organization_id=$2),
         dates AS (SELECT CURRENT_DATE AS day UNION SELECT a.effective_from FROM showback_assignments a
             JOIN linked l USING(service_id) WHERE a.organization_id=$2 AND a.effective_from>CURRENT_DATE)
         INSERT INTO showback_assignments(organization_id,service_id,cost_center_id,effective_from,source,source_capability_id,created_by)
         SELECT $2,l.service_id,NULL,d.day,'capability',$1,$3 FROM linked l CROSS JOIN dates d
         CROSS JOIN LATERAL showback_rule_at($2,l.service_id,d.day) rule
         WHERE rule.source_capability_id=$1 AND rule.cost_center_id IS NOT NULL"
    ).bind(capability_id).bind(org_id).bind(user_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM business_capabilities WHERE id = $1")
        .bind(capability_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
