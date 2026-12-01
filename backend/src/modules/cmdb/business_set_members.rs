use super::{business_views::SetRule, scoped_read};
use crate::{
    error::{AppError, AppResult},
    middleware::rbac::{require_permission, Permission},
    modules::auth::service::Claims,
    state::AppState,
    utils::pagination::{page_meta_json, PageQuery},
};
use axum::{
    extract::{Extension, Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/business-sets/preview",request_body=SetRule,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Live membership preview before saving")))]
pub async fn preview(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(rule): Json<SetRule>,
) -> AppResult<Json<Value>> {
    require_permission(&s.db, c.user_id()?, org, Permission::ManageCmdb).await?;
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let ws = super::business_enums::rule_workspace(&mut tx, org).await?;
    super::business_enums::validate_rule(&mut tx, ws, &rule).await?;
    let result:Value=sqlx::query_scalar("WITH matched AS (
      SELECT f.id,f.name,f.enum_values FROM business_service_fields f WHERE f.workspace_id=$1
       AND business_service_matches($2,f.team_id,f.service_class,f.enum_values)
      ) SELECT jsonb_build_object('total',(SELECT count(*) FROM matched),'data',
       (SELECT coalesce(jsonb_agg(to_jsonb(x)),'[]') FROM (SELECT * FROM matched ORDER BY lower(name),id LIMIT 100) x))")
      .bind(ws).bind(json!(rule)).fetch_one(&mut *tx).await?;
    Ok(Json(result))
}
#[derive(Deserialize)]
pub struct Filter {
    pub search: Option<String>,
    pub format: Option<String>,
    #[serde(flatten)]
    pub pages: PageQuery,
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/cmdb/business-sets/{id}/members",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Authorized current business members or CSV"),(status=404,description="Unavailable business set")))]
pub async fn members(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<Filter>,
) -> AppResult<Response> {
    let mut tx = scoped_read::begin(&s.db, org, c.user_id()?).await?;
    sqlx::query("SELECT id FROM cmdb_business_sets WHERE organization_id=$1 AND id=$2")
        .bind(org)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Business set".into()))?;
    let csv = q.format.as_deref() == Some("csv");
    if q.format.is_some() && !csv {
        return Err(AppError::Validation("Unsupported format".into()));
    }
    let bounds = q.pages.resolve(30, 200);
    let report: Value = sqlx::query_scalar(
        "WITH matched AS (
            SELECT s.id,coalesce(nullif(s.display_name,''),s.name) AS name,f.service_class,f.enum_values
            FROM visible_business_services s
            LEFT JOIN workspace_environments e ON e.organization_id=s.organization_id
            LEFT JOIN business_service_fields f ON (f.workspace_id,f.id)=(e.workspace_id,s.id)
            LEFT JOIN workspace_applications a ON (a.workspace_id,a.id)=(f.workspace_id,f.application_id)
            WHERE s.organization_id=$1
            AND (position(lower($3) IN lower(s.name))>0 OR position(lower($3) IN lower(s.display_name))>0)
            AND EXISTS(SELECT FROM cmdb_effective_set_members m WHERE m.set_id=$2 AND
                ((m.dimension='service' AND m.subject_id=s.id)
                 OR (m.dimension='application' AND m.subject_id=f.application_id)
                 OR (m.dimension='product' AND m.subject_id=a.product_id)))
        ) SELECT jsonb_build_object('total',(SELECT count(*) FROM matched),
            'data',(SELECT coalesce(jsonb_agg(CASE WHEN x.enum_values IS NULL THEN to_jsonb(x)-'enum_values' ELSE to_jsonb(x) END ORDER BY lower(x.name),x.id),'[]')
                FROM (SELECT * FROM matched ORDER BY lower(name),id LIMIT $4 OFFSET $5) x))",
    )
    .bind(org)
    .bind(id)
    .bind(q.search.as_deref().unwrap_or("").trim())
    .bind(if csv { 20001 } else { bounds.limit })
    .bind(if csv { 0 } else { bounds.offset })
    .fetch_one(&mut *tx)
    .await?;
    let total = report["total"].as_i64().unwrap_or_default();
    if !csv {
        return Ok(
            Json(json!({"data":report["data"],"meta":page_meta_json(total,&bounds)}))
                .into_response(),
        );
    }
    if total > 20000 {
        return Err(AppError::Validation(
            "Narrow the search to 20,000 services".into(),
        ));
    }
    let mut w = csv::Writer::from_writer(Vec::new());
    let err = |e: csv::Error| AppError::Internal(e.into());
    let workspace: Option<Uuid> = sqlx::query_scalar(
        "SELECT workspace_id FROM workspace_environments WHERE organization_id=$1",
    )
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?;
    let fields = match workspace {
        Some(ws) => super::business_enums::schema(&mut tx, ws).await?.fields,
        None => vec![],
    };
    let mut columns = vec!["id".into(), "name".into(), "service_class".into()];
    columns.extend(fields.iter().map(|f| format!("enum.{}", f.key)));
    w.write_record(&columns).map_err(err)?;
    if let Some(rows) = report["data"].as_array() {
        for row in rows {
            let name = row["name"].as_str().unwrap_or_default();
            let safe = if name.trim_start().starts_with(['=', '+', '-', '@']) {
                format!("'{name}")
            } else {
                name.to_owned()
            };
            let mut record = vec![
                row["id"].as_str().unwrap_or_default(),
                &safe,
                row["service_class"].as_str().unwrap_or_default(),
            ];
            record.extend(
                fields
                    .iter()
                    .map(|f| row["enum_values"][&f.key].as_str().unwrap_or_default()),
            );
            w.write_record(record).map_err(err)?;
        }
    }
    let body = w.into_inner().map_err(|e| AppError::Internal(e.into()))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=business-members.csv",
            ),
        ],
        body,
    )
        .into_response())
}
