use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};

async fn ensure_org_member(db: &sqlx::PgPool, org_id: Uuid, user_id: Uuid) -> AppResult<()> {
    sqlx::query("SELECT id FROM organization_members WHERE organization_id = $1 AND user_id = $2")
        .bind(org_id)
        .bind(user_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::Forbidden("Not a member of this organization".into()))?;
    Ok(())
}

#[derive(Deserialize)]
pub struct CreateAlertRequest {
    /// Budget the alert watches. Either this or `pool_id` must be provided;
    /// when only `pool_id` is given the pool's active budget is resolved.
    pub budget_id: Option<Uuid>,
    pub pool_id: Option<Uuid>,
    pub alert_type: String,
    pub threshold: f64,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Deserialize)]
pub struct UpdateAlertRequest {
    pub alert_type: Option<String>,
    pub threshold: Option<f64>,
    pub is_active: Option<bool>,
}

pub async fn list_alerts(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let bounds = page.resolve(50, 200);

    let rows = sqlx::query(
        r#"SELECT ba.id, ba.budget_id, ba.alert_type::text, ba.threshold::float8,
                  b.pool_id, b.name AS budget_name, b.currency::text AS currency, b.period::text AS period,
                  ba.is_active, ba.last_triggered_at, ba.created_at, ba.description
           FROM budget_alerts ba
           JOIN budgets b ON b.id = ba.budget_id
           WHERE ba.organization_id = $1
           ORDER BY ba.created_at DESC, ba.id DESC
           LIMIT $2 OFFSET $3"#,
    )
    .bind(org_id)
    .bind(bounds.limit)
    .bind(bounds.offset)
    .fetch_all(&state.db)
    .await?;

    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)
           FROM budget_alerts ba JOIN budgets b ON b.id = ba.budget_id
           WHERE ba.organization_id = $1"#,
    )
    .bind(org_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id":               r.try_get::<Uuid, _>("id").ok(),
                "budget_id":        r.try_get::<Uuid, _>("budget_id").ok(),
                "budget_name":      r.get::<String, _>("budget_name"),
                "currency":         r.get::<String, _>("currency"),
                "description":      r.get::<Option<String>, _>("description"),
                "period":           r.get::<String, _>("period"),
                "pool_id":          r.try_get::<Option<Uuid>, _>("pool_id").unwrap_or(None),
                "alert_type":       r.try_get::<String, _>("alert_type").unwrap_or_default(),
                "threshold":        r.try_get::<f64, _>("threshold").unwrap_or(0.0),
                "is_active":        r.try_get::<bool, _>("is_active").unwrap_or(true),
                "last_triggered_at": r.try_get::<Option<chrono::DateTime<Utc>>, _>("last_triggered_at").unwrap_or(None),
                "created_at":       r.try_get::<chrono::DateTime<Utc>, _>("created_at").ok(),
            })
        })
        .collect();

    Ok(Json(
        json!({ "data": data, "meta": page_meta_json(total, &bounds) }),
    ))
}

fn validate_threshold(value: f64, kind: &str) -> AppResult<()> {
    if !value.is_finite()
        || value < 0.0001
        || value >= 1e14
        || (kind == "percentage" && value > 100.0)
    {
        return Err(AppError::Validation(
            "Choose a positive threshold (up to 100 for percentage alerts)".into(),
        ));
    }
    Ok(())
}

pub async fn create_alert(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Json(body): Json<CreateAlertRequest>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let alert_type = body.alert_type.to_lowercase();
    if alert_type != "absolute" && alert_type != "percentage" {
        return Err(AppError::Validation(
            "alert_type must be 'absolute' or 'percentage'".into(),
        ));
    }

    validate_threshold(body.threshold, &alert_type)?;
    // Older clients specify a pool. Only resolve an unambiguous active budget.
    let budget_id = match (body.budget_id, body.pool_id) {
        (Some(id), pool) => sqlx::query_scalar::<_, Uuid>(
            "SELECT b.id FROM budgets b LEFT JOIN pools p ON p.id=b.pool_id AND p.organization_id=b.organization_id
             WHERE b.id=$1 AND b.organization_id=$2 AND b.is_active AND b.amount>0
               AND ($3::uuid IS NULL OR b.pool_id=$3) AND (b.pool_id IS NULL OR (p.id IS NOT NULL AND p.deleted_at IS NULL))",
        )
        .bind(id).bind(org_id).bind(pool).fetch_optional(&state.db).await?
        .ok_or_else(|| AppError::NotFound("Active budget not found".into()))?,
        (None, Some(pool)) => {
            let ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT b.id FROM budgets b JOIN pools p ON p.id=b.pool_id AND p.organization_id=b.organization_id
                 WHERE b.organization_id=$1 AND b.pool_id=$2 AND b.is_active AND b.amount>0 AND p.deleted_at IS NULL LIMIT 2",
            ).bind(org_id).bind(pool).fetch_all(&state.db).await?;
            match ids.as_slice() {
                [id] => *id,
                [] => return Err(AppError::Validation("Pool has no active budget".into())),
                _ => return Err(AppError::Validation("Select a budget_id for this pool".into())),
            }
        }
        _ => return Err(AppError::Validation("Select a budget".into())),
    };

    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO budget_alerts (id, budget_id, organization_id, alert_type, threshold, description)
           VALUES ($1, $2, $3, $4::budget_alert_type, $5, $6)"#,
    )
    .bind(id)
    .bind(budget_id)
    .bind(org_id)
    .bind(&alert_type)
    .bind(body.threshold)
    .bind(body.description.as_deref())
    .execute(&state.db)
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": {
                "id": id,
                "budget_id": budget_id,
                "alert_type": alert_type,
                "threshold": body.threshold,
                "is_active": true,
                "created_at": Utc::now(),
            }
        })),
    ))
}

pub async fn update_alert(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org_id, alert_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateAlertRequest>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let mut tx = state.db.begin().await?;
    let current = sqlx::query_as::<_, (String, f64)>(
        "SELECT alert_type::text, threshold::float8 FROM budget_alerts WHERE id=$1 AND organization_id=$2 FOR UPDATE",
    ).bind(alert_id).bind(org_id).fetch_optional(&mut *tx).await?
     .ok_or_else(|| AppError::NotFound("Alert not found".into()))?;
    let kind = body
        .alert_type
        .as_deref()
        .unwrap_or(&current.0)
        .to_lowercase();
    if !matches!(kind.as_str(), "percentage" | "absolute") {
        return Err(AppError::Validation("Unknown alert type".into()));
    }
    validate_threshold(body.threshold.unwrap_or(current.1), &kind)?;
    let row = sqlx::query(
        r#"UPDATE budget_alerts
           SET
               alert_type = COALESCE($3::budget_alert_type, alert_type),
               threshold = COALESCE($4, threshold),
               is_active = COALESCE($5, is_active)
           WHERE id = $1 AND organization_id = $2
           RETURNING id, budget_id, alert_type::text, threshold::float8, is_active, last_triggered_at, created_at"#,
    )
    .bind(alert_id)
    .bind(org_id)
    .bind(&kind)
    .bind(body.threshold)
    .bind(body.is_active)
    .fetch_optional(&mut *tx)
    .await?;

    tx.commit().await?;
    let r = row.ok_or_else(|| AppError::NotFound(format!("Alert {alert_id} not found")))?;

    Ok(Json(json!({
        "data": {
            "id": r.try_get::<Uuid, _>("id").ok(),
            "budget_id": r.try_get::<Uuid, _>("budget_id").ok(),
            "alert_type": r.try_get::<String, _>("alert_type").unwrap_or_default(),
            "threshold": r.try_get::<f64, _>("threshold").unwrap_or(0.0),
            "is_active": r.try_get::<bool, _>("is_active").unwrap_or(true),
            "last_triggered_at": r.try_get::<Option<chrono::DateTime<Utc>>, _>("last_triggered_at").unwrap_or(None),
            "created_at": r.try_get::<chrono::DateTime<Utc>, _>("created_at").ok()
        }
    })))
}

pub async fn delete_alert(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((org_id, alert_id)): Path<(Uuid, Uuid)>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let result = sqlx::query("DELETE FROM budget_alerts WHERE id = $1 AND organization_id = $2")
        .bind(alert_id)
        .bind(org_id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("Alert {alert_id} not found")));
    }

    Ok((StatusCode::NO_CONTENT, Json(json!({}))))
}

pub async fn list_events(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let bounds = page.resolve(50, 200);
    let (limit, offset) = (bounds.limit, bounds.offset);

    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM (
                       SELECT ae.id FROM alert_events ae WHERE ae.organization_id = $1
                       UNION ALL
                       SELECT we.id FROM webhook_events we
                       JOIN webhooks w ON w.id = we.webhook_id
                       WHERE w.organization_id = $1
                   ) e"#,
    )
    .bind(org_id)
    .bind(org_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    let rows = sqlx::query(
        r#"SELECT id, kind, title, details, created_at
                     FROM (
                         SELECT
                             ae.id,
                             'alert'::text AS kind,
                             ae.message AS title,
                             jsonb_build_object(
                                 'pool_id', ae.pool_id,
                                 'budget_id', ae.budget_id,
                                 'alert_type', ae.alert_type::text,
                                 'threshold', ae.threshold::float8,
                                 'actual_value', ae.actual_value::float8
                             ) AS details,
                             ae.created_at
                         FROM alert_events ae
                         WHERE ae.organization_id = $1

                         UNION ALL

                         SELECT
                             we.id,
                             'webhook'::text AS kind,
                             we.event_type AS title,
                             jsonb_build_object(
                                 'webhook_id', w.id,
                                 'webhook_name', w.name,
                                 'status', we.status,
                                 'attempts', we.attempts,
                                 'response_status', we.response_status
                             ) AS details,
                             we.created_at
                         FROM webhook_events we
                         JOIN webhooks w ON w.id = we.webhook_id
                         WHERE w.organization_id = $1
                     ) e
                     ORDER BY created_at DESC
                     LIMIT $2 OFFSET $3"#,
    )
    .bind(org_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;

    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                    "id": r.try_get::<Uuid, _>("id").ok(),
                    "kind": r.try_get::<String, _>("kind").unwrap_or_default(),
                    "title": r.try_get::<String, _>("title").unwrap_or_default(),
                    "details": r.try_get::<Value, _>("details").unwrap_or(json!({})),
                    "created_at": r.try_get::<chrono::DateTime<Utc>, _>("created_at").ok(),
            })
        })
        .collect();

    Ok(Json(
        json!({ "data": data, "meta": page_meta_json(total, &bounds) }),
    ))
}

pub async fn list_alert_events(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> AppResult<Json<Value>> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let bounds = page.resolve(50, 200);
    let (limit, offset) = (bounds.limit, bounds.offset);

    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM alert_events WHERE organization_id = $1")
            .bind(org_id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);

    let rows = sqlx::query(
        r#"SELECT id, budget_alert_id, budget_id, pool_id,
                  alert_type::text, threshold::float8, actual_value::float8,
                  message, acknowledged_at, created_at, currency::text, threshold_amount::float8, resolved_at, period_start, period_end
           FROM alert_events
           WHERE organization_id = $1
           ORDER BY created_at DESC
           LIMIT $2 OFFSET $3"#,
    )
    .bind(org_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;

    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id":                r.try_get::<Uuid, _>("id").ok(),
                "currency":          r.get::<Option<String>, _>("currency"),
                "period_start":      r.get::<Option<chrono::NaiveDate>, _>("period_start"),
                "period_end":        r.get::<Option<chrono::NaiveDate>, _>("period_end"),
                "threshold_amount":  r.get::<Option<f64>, _>("threshold_amount"),
                "resolved_at":       r.get::<Option<chrono::DateTime<Utc>>, _>("resolved_at"),
                "budget_alert_id":   r.try_get::<Option<Uuid>, _>("budget_alert_id").unwrap_or(None),
                "budget_id":         r.try_get::<Option<Uuid>, _>("budget_id").unwrap_or(None),
                "pool_id":           r.try_get::<Option<Uuid>, _>("pool_id").unwrap_or(None),
                "alert_type":        r.try_get::<String, _>("alert_type").unwrap_or_default(),
                "threshold":         r.try_get::<f64, _>("threshold").unwrap_or(0.0),
                "actual_value":      r.try_get::<f64, _>("actual_value").unwrap_or(0.0),
                "message":           r.try_get::<String, _>("message").unwrap_or_default(),
                "acknowledged_at":   r.try_get::<Option<chrono::DateTime<Utc>>, _>("acknowledged_at").unwrap_or(None),
                "created_at":        r.try_get::<Option<chrono::DateTime<Utc>>, _>("created_at").ok(),
            })
        })
        .collect();

    Ok(Json(
        json!({ "data": data, "meta": page_meta_json(total, &bounds) }),
    ))
}

/// POST /api/v1/orgs/{org_id}/alerts/evaluate
///
/// Evaluate all active budget alerts for the organization.
/// For each alert, compare actual pool spend to the budget limit + threshold.
/// Writes an `alert_events` row for every newly breached alert and stamps
/// `last_triggered_at` on the `budget_alerts` row.
///
/// Returns a summary of evaluated / triggered counts plus the new event details.
pub async fn evaluate_alerts(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    let result = evaluate_budget_episodes(&state.db, org_id).await?;
    Ok((StatusCode::OK, Json(json!({ "data": result }))))
}

pub(crate) async fn evaluate_budget_episodes(db: &sqlx::PgPool, org_id: Uuid) -> AppResult<Value> {
    Ok(sqlx::query_scalar(
        "SELECT evaluate_budget_episodes($1,(current_timestamp AT TIME ZONE 'UTC')::date)",
    )
    .bind(org_id)
    .fetch_one(db)
    .await?)
}
