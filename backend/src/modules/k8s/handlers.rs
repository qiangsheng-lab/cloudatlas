use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgExecutor, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    modules::auth::service::Claims,
    state::AppState,
};

async fn ensure_org_member<'a>(
    db: impl PgExecutor<'a>,
    org_id: Uuid,
    user_id: Uuid,
) -> AppResult<()> {
    sqlx::query("SELECT id FROM organization_members WHERE organization_id = $1 AND user_id = $2")
        .bind(org_id)
        .bind(user_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::Forbidden("Not a member of this organization".into()))?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum ReportScope {
    Organization,
    Workspace,
}

impl ReportScope {
    async fn open(
        self,
        state: &AppState,
        id: Uuid,
        user: Uuid,
        cluster: Option<Uuid>,
    ) -> AppResult<(Transaction<'static, Postgres>, Vec<Uuid>)> {
        match self {
            Self::Organization => {
                let mut tx = state.db.begin().await?;
                sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                    .execute(&mut *tx)
                    .await?;
                ensure_org_member(&mut *tx, id, user).await?;
                let ids =
                    sqlx::query_scalar("SELECT id FROM k8s_clusters WHERE organization_id=$1")
                        .bind(id)
                        .fetch_all(&mut *tx)
                        .await?;
                Ok((tx, ids))
            }
            Self::Workspace => {
                let (tx, ids) =
                    crate::modules::workspace::finance::rightsizing_clusters(state, id, user)
                        .await?;
                if cluster.is_some_and(|cluster| !ids.contains(&cluster)) {
                    return Err(AppError::NotFound("Kubernetes cluster".into()));
                }
                Ok((tx, ids))
            }
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum CurrencyFallback {
    MissingExchangeRate,
    MixedCurrencies,
}

struct ReportCurrency {
    currency: String,
    fallback: Option<CurrencyFallback>,
    organizations: Vec<Uuid>,
    rates: Vec<Option<f64>>,
    // Populated only in organization currency mode. Legacy amounts already share a report currency.
    organization_currencies: Vec<Option<String>>,
}

impl Default for ReportCurrency {
    fn default() -> Self {
        Self {
            currency: "USD".into(),
            fallback: None,
            organizations: Vec::new(),
            rates: Vec::new(),
            organization_currencies: Vec::new(),
        }
    }
}

#[derive(sqlx::FromRow)]
struct OrganizationRate {
    organization_id: Uuid,
    currency: String,
    has_estimates: bool,
    rate: Option<f64>,
}

impl OrganizationRate {
    fn valid_rate(&self) -> Option<f64> {
        if self.currency == "USD" {
            Some(1.0)
        } else {
            self.rate.filter(|rate| rate.is_finite() && *rate > 0.0)
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CurrencyMode {
    /// Present each estimate in the organization currency, with null amounts if conversion is unavailable.
    Organization,
}

impl ReportCurrency {
    async fn load(
        db: &mut PgConnection,
        access: ReportScope,
        id: Uuid,
        clusters: &[Uuid],
        selected: Option<Uuid>,
        mode: Option<CurrencyMode>,
        reporting_currency: bool,
    ) -> AppResult<Self> {
        if mode.is_none() && !reporting_currency {
            return Ok(Self::default());
        }
        let organization = matches!(access, ReportScope::Organization).then_some(id);
        let rows: Vec<OrganizationRate> = sqlx::query_as(
            r#"WITH scoped_clusters AS (
                   SELECT id, organization_id FROM k8s_clusters
                   WHERE id = ANY($1) AND ($2::uuid IS NULL OR id = $2)
               ), sources AS (
                   SELECT organization_id FROM scoped_clusters
                   UNION SELECT $3::uuid WHERE $3 IS NOT NULL
               ), estimated AS (
                   SELECT DISTINCT c.organization_id
                   FROM scoped_clusters c
                   WHERE EXISTS (
                       SELECT 1 FROM k8s_workload_metrics w
                       WHERE (w.cluster_id,w.organization_id)=(c.id,c.organization_id)
                         AND (w.monthly_cost IS NOT NULL OR w.potential_savings IS NOT NULL)
                   )
               ), settings AS (
                   SELECT o.id AS organization_id,
                          COALESCE(NULLIF(UPPER(TRIM(o.settings->>'currency')), ''), 'USD') AS currency
                   FROM sources s JOIN organizations o ON o.id = s.organization_id
               )
               SELECT s.organization_id, s.currency, (e.organization_id IS NOT NULL) AS has_estimates,
                      r.rate::float8 AS rate
               FROM settings s
               LEFT JOIN estimated e ON e.organization_id = s.organization_id
               LEFT JOIN exchange_rates r ON r.organization_id = s.organization_id
                   AND r.from_currency = 'USD' AND r.to_currency = s.currency"#,
        )
        .bind(clusters)
        .bind(selected)
        .bind(organization)
        .fetch_all(db)
        .await?;
        Ok(match mode {
            Some(CurrencyMode::Organization) => Self {
                organizations: rows.iter().map(|row| row.organization_id).collect(),
                rates: rows.iter().map(OrganizationRate::valid_rate).collect(),
                organization_currencies: rows.into_iter().map(|row| Some(row.currency)).collect(),
                ..Self::default()
            },
            None => Self::resolve(&rows),
        })
    }

    fn resolve(rows: &[OrganizationRate]) -> Self {
        let has_estimates = rows.iter().any(|row| row.has_estimates);
        let sources = rows
            .iter()
            .filter(|row| !has_estimates || row.has_estimates);
        let currency = sources
            .clone()
            .next()
            .map_or("USD", |row| row.currency.as_str());
        let mut result = Self::default();
        if sources.clone().any(|row| row.currency != currency) {
            result.fallback = Some(CurrencyFallback::MixedCurrencies);
            return result;
        }
        // A report with no monetary estimates, or whose preferred currency is USD,
        // doesn't require an exchange rate.
        if !has_estimates || currency == "USD" {
            result.currency = currency.into();
            return result;
        }
        let rates = sources
            .map(|row| {
                row.valid_rate()
                    .map(|rate| (row.organization_id, Some(rate)))
            })
            .collect::<Option<Vec<_>>>();
        if let Some(rates) = rates {
            result.currency = currency.into();
            (result.organizations, result.rates) = rates.into_iter().unzip();
            result
                .organization_currencies
                .resize(result.organizations.len(), None);
        } else {
            result.fallback = Some(CurrencyFallback::MissingExchangeRate);
        }
        result
    }
}

#[derive(Deserialize, Default)]
pub struct WorkloadListParams {
    pub cluster_id: Option<Uuid>,
    pub namespace: Option<String>,
    /// Minimum savings in the source USD units, retained for existing callers.
    pub min_savings: Option<f64>,
    #[serde(default)]
    pub reporting_currency: bool,
    currency_mode: Option<CurrencyMode>,
    #[serde(flatten)]
    pub page: crate::utils::pagination::PageQuery,
}

#[derive(Deserialize, Default)]
pub struct RightsizingScope {
    pub cluster_id: Option<Uuid>,
    pub namespace: Option<String>,
    #[serde(default)]
    pub reporting_currency: bool,
    currency_mode: Option<CurrencyMode>,
}

#[derive(Deserialize)]
pub struct UpsertClusterRequest {
    pub name: String,
    pub region: Option<String>,
    pub provider: Option<String>,
    pub cloud_account_id: Option<Uuid>,
    pub node_count: Option<i32>,
    pub total_vcpu: Option<f64>,
    pub total_memory_gb: Option<f64>,
    pub monthly_cost: Option<f64>,
}

#[derive(Deserialize)]
pub struct UpsertWorkloadRequest {
    pub cluster_id: Uuid,
    pub namespace: String,
    pub workload_name: String,
    pub workload_type: Option<String>,
    pub container_name: Option<String>,
    pub cpu_request_m: Option<i32>,
    pub mem_request_mi: Option<i32>,
    pub cpu_limit_m: Option<i32>,
    pub mem_limit_mi: Option<i32>,
    pub cpu_p95_m: Option<f64>,
    pub mem_p95_mi: Option<f64>,
    pub cpu_rec_m: Option<i32>,
    pub mem_rec_mi: Option<i32>,
    pub monthly_cost: Option<f64>,
    pub potential_savings: Option<f64>,
    pub observation_days: Option<i32>,
}

// ─── Clusters ─────────────────────────────────────────────────────────────────

/// GET /api/v1/orgs/{org_id}/k8s/clusters
pub(crate) async fn list_clusters(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Extension(access): Extension<ReportScope>,
    Path(id): Path<Uuid>,
    axum::extract::Query(page): axum::extract::Query<crate::utils::pagination::PageQuery>,
) -> AppResult<Json<Value>> {
    let (mut tx, clusters) = access.open(&state, id, claims.user_id()?, None).await?;

    let bounds = page.resolve(50, 200);

    let rows = sqlx::query(
        r#"SELECT c.id, c.name, c.region, c.provider, c.node_count, a.name AS account_name,
                  c.meta #>> '{pod_metrics,status}' AS pod_metrics_status,
                  c.meta #>> '{pod_metrics,checked_at}' AS pod_metrics_checked_at,
                  c.total_vcpu::float8, c.total_memory_gb::float8, c.monthly_cost::float8, c.last_synced_at,
                  COUNT(w.id)                       AS workload_count,
                  COALESCE(SUM(w.potential_savings), 0)::float8 AS total_savings,
                  COALESCE(array_agg(DISTINCT w.namespace::text ORDER BY w.namespace::text)
                      FILTER (WHERE w.namespace IS NOT NULL), ARRAY[]::text[]) AS namespaces
           FROM k8s_clusters c
           LEFT JOIN cloud_accounts a ON (a.id,a.organization_id)=(c.cloud_account_id,c.organization_id)
           LEFT JOIN k8s_workload_metrics w ON w.cluster_id = c.id AND w.organization_id = c.organization_id
           WHERE c.id = ANY($1)
           GROUP BY c.id, a.name
           ORDER BY total_savings DESC NULLS LAST, c.id DESC
           LIMIT $2 OFFSET $3"#,
    )
    .bind(&clusters)
    .bind(bounds.limit)
    .bind(bounds.offset)
    .fetch_all(&mut *tx)
    .await?;

    let total = clusters.len() as i64;

    let data = rows.iter().map(|r| Ok(json!({
        "id":             r.try_get::<Uuid, _>("id").ok(),
        "name":           r.try_get::<String, _>("name").unwrap_or_default(),
        "account_name":   r.try_get::<Option<String>, _>("account_name")?,
        "pod_metrics_status": r.try_get::<Option<String>, _>("pod_metrics_status")?,
        "pod_metrics_checked_at": r.try_get::<Option<String>, _>("pod_metrics_checked_at")?,
        "region":         r.try_get::<Option<String>, _>("region").unwrap_or(None),
        "provider":       r.try_get::<Option<String>, _>("provider").unwrap_or(None),
        "node_count":     r.try_get::<Option<i32>, _>("node_count").unwrap_or(None),
        "total_vcpu":     r.try_get::<Option<f64>, _>("total_vcpu").unwrap_or(None),
        "total_memory_gb":r.try_get::<Option<f64>, _>("total_memory_gb").unwrap_or(None),
        "monthly_cost":   r.try_get::<Option<f64>, _>("monthly_cost").unwrap_or(None),
        "workload_count": r.try_get::<i64, _>("workload_count").unwrap_or(0),
        "total_savings":  r.try_get::<f64, _>("total_savings").unwrap_or(0.0),
        "namespaces":     r.try_get::<Vec<String>, _>("namespaces")?,
        "last_synced_at": r.try_get::<Option<chrono::DateTime<Utc>>, _>("last_synced_at").unwrap_or(None),
    }))).collect::<Result<Vec<_>, sqlx::Error>>()?;

    Ok(Json(
        json!({ "data": data, "meta": crate::utils::pagination::page_meta_json(total, &bounds) }),
    ))
}

/// POST /api/v1/orgs/{org_id}/k8s/clusters
pub async fn upsert_cluster(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Json(body): Json<UpsertClusterRequest>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    if body.name.trim().is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }

    let row = sqlx::query(
        r#"INSERT INTO k8s_clusters
               (organization_id, cloud_account_id, name, region, provider,
                node_count, total_vcpu, total_memory_gb, monthly_cost, last_synced_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NOW())
           ON CONFLICT (organization_id, name)
           DO UPDATE SET
               region           = EXCLUDED.region,
               provider         = EXCLUDED.provider,
               node_count       = EXCLUDED.node_count,
               total_vcpu       = EXCLUDED.total_vcpu,
               total_memory_gb  = EXCLUDED.total_memory_gb,
               monthly_cost     = EXCLUDED.monthly_cost,
               last_synced_at   = NOW(),
               updated_at       = NOW()
           RETURNING id, name, created_at"#,
    )
    .bind(org_id)
    .bind(body.cloud_account_id)
    .bind(body.name.trim())
    .bind(body.region.as_deref())
    .bind(body.provider.as_deref())
    .bind(body.node_count)
    .bind(body.total_vcpu)
    .bind(body.total_memory_gb)
    .bind(body.monthly_cost)
    .fetch_one(&state.db)
    .await?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "id":   row.try_get::<Uuid, _>("id").ok(),
                "name": row.try_get::<String, _>("name").unwrap_or_default(),
            }
        })),
    ))
}

// ─── Workloads ────────────────────────────────────────────────────────────────

/// GET /api/v1/orgs/{org_id}/k8s/workloads
pub(crate) async fn list_workloads(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Extension(access): Extension<ReportScope>,
    Path(id): Path<Uuid>,
    Query(params): Query<WorkloadListParams>,
) -> AppResult<Json<Value>> {
    let (mut tx, clusters) = access
        .open(&state, id, claims.user_id()?, params.cluster_id)
        .await?;
    let currency = ReportCurrency::load(
        &mut tx,
        access,
        id,
        &clusters,
        params.cluster_id,
        params.currency_mode,
        params.reporting_currency,
    )
    .await?;

    let bounds = params.page.resolve(50, 200);

    let rows = sqlx::query(
        r#"SELECT w.id, w.cluster_id, c.name AS cluster_name, w.namespace, w.workload_name,
                  w.workload_type, w.container_name,
                  w.cpu_request_m, w.mem_request_mi, w.cpu_limit_m, w.mem_limit_mi,
                  w.cpu_p95_m::float8, w.mem_p95_mi::float8, w.cpu_rec_m, w.mem_rec_mi,
                  fx.currency,
                  fx.currency IS NOT NULL AND fx.rate IS NULL
                    AND (w.monthly_cost IS NOT NULL OR w.potential_savings IS NOT NULL) AS currency_unavailable,
                  w.monthly_cost::float8 * price.rate AS monthly_cost,
                  w.potential_savings::float8 * price.rate AS potential_savings,
                  w.observation_days, w.evaluated_at
           FROM k8s_workload_metrics w
           JOIN k8s_clusters c ON (c.id,c.organization_id)=(w.cluster_id,w.organization_id)
           LEFT JOIN UNNEST($7::uuid[], $8::float8[], $9::text[]) AS fx(organization_id, rate, currency)
             ON fx.organization_id = c.organization_id
           CROSS JOIN LATERAL (SELECT CASE WHEN fx.currency IS NULL THEN COALESCE(fx.rate, 1) ELSE fx.rate END AS rate) price
           WHERE c.id = ANY($1)
             AND ($2::uuid IS NULL OR w.cluster_id = $2)
             AND ($3::text IS NULL OR w.namespace = $3)
             AND ($4::float8 IS NULL OR w.potential_savings >= $4)
           ORDER BY fx.currency, potential_savings DESC NULLS LAST, w.id DESC
           LIMIT $5 OFFSET $6"#,
    )
    .bind(&clusters)
    .bind(params.cluster_id)
    .bind(params.namespace.as_deref())
    .bind(params.min_savings)
    .bind(bounds.limit)
    .bind(bounds.offset)
    .bind(&currency.organizations)
    .bind(&currency.rates)
    .bind(&currency.organization_currencies)
    .fetch_all(&mut *tx)
    .await?;

    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)
           FROM k8s_workload_metrics w
           JOIN k8s_clusters c ON (c.id,c.organization_id)=(w.cluster_id,w.organization_id)
           WHERE c.id = ANY($1)
             AND ($2::uuid IS NULL OR w.cluster_id = $2)
             AND ($3::text IS NULL OR w.namespace = $3)
             AND ($4::float8 IS NULL OR w.potential_savings >= $4)"#,
    )
    .bind(&clusters)
    .bind(params.cluster_id)
    .bind(params.namespace.as_deref())
    .bind(params.min_savings)
    .fetch_one(&mut *tx)
    .await?;

    let mut data: Vec<Value> = rows.iter().map(|r| json!({
        "id":               r.try_get::<Uuid, _>("id").ok(),
        "cluster_id":       r.try_get::<Uuid, _>("cluster_id").ok(),
        "cluster_name":     r.try_get::<String, _>("cluster_name").unwrap_or_default(),
        "namespace":        r.try_get::<String, _>("namespace").unwrap_or_default(),
        "workload_name":    r.try_get::<String, _>("workload_name").unwrap_or_default(),
        "workload_type":    r.try_get::<String, _>("workload_type").unwrap_or_default(),
        "container_name":   r.try_get::<Option<String>, _>("container_name").unwrap_or(None),
        "cpu_request_m":    r.try_get::<Option<i32>, _>("cpu_request_m").unwrap_or(None),
        "mem_request_mi":   r.try_get::<Option<i32>, _>("mem_request_mi").unwrap_or(None),
        "cpu_limit_m":      r.try_get::<Option<i32>, _>("cpu_limit_m").unwrap_or(None),
        "mem_limit_mi":     r.try_get::<Option<i32>, _>("mem_limit_mi").unwrap_or(None),
        "cpu_p95_m":        r.try_get::<Option<f64>, _>("cpu_p95_m").unwrap_or(None),
        "mem_p95_mi":       r.try_get::<Option<f64>, _>("mem_p95_mi").unwrap_or(None),
        "cpu_rec_m":        r.try_get::<Option<i32>, _>("cpu_rec_m").unwrap_or(None),
        "mem_rec_mi":       r.try_get::<Option<i32>, _>("mem_rec_mi").unwrap_or(None),
        "monthly_cost":     r.try_get::<Option<f64>, _>("monthly_cost").unwrap_or(None),
        "potential_savings":r.try_get::<Option<f64>, _>("potential_savings").unwrap_or(None),
        "observation_days": r.try_get::<i32, _>("observation_days").unwrap_or(14),
        "evaluated_at":     r.try_get::<chrono::DateTime<Utc>, _>("evaluated_at").ok(),
    })).collect();

    let mut meta = crate::utils::pagination::page_meta_json(total, &bounds);
    if params.currency_mode.is_some() {
        for (item, row) in data.iter_mut().zip(&rows) {
            item["currency"] = json!(row.try_get::<String, _>("currency")?);
            item["currency_unavailable"] = json!(row.try_get::<bool, _>("currency_unavailable")?);
        }
    } else {
        meta["currency"] = json!(currency.currency);
        meta["currency_fallback"] = json!(currency.fallback);
    }
    Ok(Json(json!({ "data": data, "meta": meta })))
}

/// POST /api/v1/orgs/{org_id}/k8s/workloads
pub async fn upsert_workload(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(org_id): Path<Uuid>,
    Json(body): Json<UpsertWorkloadRequest>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = claims.user_id()?;
    ensure_org_member(&state.db, org_id, user_id).await?;

    if body.workload_name.trim().is_empty() || body.namespace.trim().is_empty() {
        return Err(AppError::Validation(
            "workload_name and namespace are required".into(),
        ));
    }

    let wt = body.workload_type.as_deref().unwrap_or("Deployment");

    let row = sqlx::query(
        r#"INSERT INTO k8s_workload_metrics
               (organization_id, cluster_id, namespace, workload_name, workload_type, container_name,
                cpu_request_m, mem_request_mi, cpu_limit_m, mem_limit_mi,
                cpu_p95_m, mem_p95_mi, cpu_rec_m, mem_rec_mi,
                monthly_cost, potential_savings, observation_days, evaluated_at)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,NOW())
           ON CONFLICT (organization_id, cluster_id, namespace, workload_name, (COALESCE(container_name, '')))
           DO UPDATE SET
               cpu_request_m    = EXCLUDED.cpu_request_m,
               mem_request_mi   = EXCLUDED.mem_request_mi,
               cpu_p95_m        = EXCLUDED.cpu_p95_m,
               mem_p95_mi       = EXCLUDED.mem_p95_mi,
               cpu_rec_m        = EXCLUDED.cpu_rec_m,
               mem_rec_mi       = EXCLUDED.mem_rec_mi,
               monthly_cost     = EXCLUDED.monthly_cost,
               potential_savings = EXCLUDED.potential_savings,
               observation_days = EXCLUDED.observation_days,
               evaluated_at     = NOW()
           RETURNING id"#,
    )
    .bind(org_id).bind(body.cluster_id)
    .bind(body.namespace.trim()).bind(body.workload_name.trim()).bind(wt)
    .bind(body.container_name.as_deref())
    .bind(body.cpu_request_m).bind(body.mem_request_mi)
    .bind(body.cpu_limit_m).bind(body.mem_limit_mi)
    .bind(body.cpu_p95_m).bind(body.mem_p95_mi)
    .bind(body.cpu_rec_m).bind(body.mem_rec_mi)
    .bind(body.monthly_cost).bind(body.potential_savings)
    .bind(body.observation_days.unwrap_or(14))
    .fetch_one(&state.db)
    .await?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "id": row.try_get::<Uuid, _>("id").ok() }
        })),
    ))
}

/// GET /api/v1/orgs/{org_id}/k8s/summary
pub(crate) async fn rightsizing_summary(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Extension(access): Extension<ReportScope>,
    Path(id): Path<Uuid>,
    Query(scope): Query<RightsizingScope>,
) -> AppResult<Json<Value>> {
    let (mut tx, clusters) = access
        .open(&state, id, claims.user_id()?, scope.cluster_id)
        .await?;
    let currency = ReportCurrency::load(
        &mut tx,
        access,
        id,
        &clusters,
        scope.cluster_id,
        scope.currency_mode,
        scope.reporting_currency,
    )
    .await?;

    let totals = sqlx::query(
        r#"WITH per_cluster AS (
               SELECT c.id AS cluster_id, fx.currency, COUNT(DISTINCT w.namespace) AS namespace_count,
                      COUNT(w.id) AS workload_count, COUNT(w.potential_savings) AS evaluated_count,
                      SUM(w.potential_savings::float8 * price.rate) AS savings,
                      SUM(w.monthly_cost::float8 * price.rate) AS cost,
                      COUNT(*) FILTER (WHERE fx.currency IS NOT NULL AND fx.rate IS NULL
                          AND (w.monthly_cost IS NOT NULL OR w.potential_savings IS NOT NULL)) AS missing_rate_count
               FROM k8s_clusters c LEFT JOIN k8s_workload_metrics w
                 ON (w.cluster_id,w.organization_id)=(c.id,c.organization_id)
               LEFT JOIN UNNEST($4::uuid[], $5::float8[], $6::text[]) AS fx(organization_id, rate, currency)
                 ON fx.organization_id = c.organization_id
               CROSS JOIN LATERAL (SELECT CASE WHEN fx.currency IS NULL THEN COALESCE(fx.rate, 1) ELSE fx.rate END AS rate) price
               WHERE c.id = ANY($1)
                 AND ($2::uuid IS NULL OR c.id = $2)
                 AND ($3::text IS NULL OR w.namespace = $3)
               GROUP BY c.id, fx.currency
           ), per_currency AS (
               SELECT currency, SUM(savings) AS total_savings, SUM(cost) AS total_cost,
                      SUM(missing_rate_count)::bigint AS missing_rate_count
               FROM per_cluster WHERE currency IS NOT NULL GROUP BY currency
           )
           SELECT COUNT(*) AS cluster_count, COALESCE(SUM(namespace_count), 0)::bigint AS namespace_count,
                  COALESCE(SUM(workload_count), 0)::bigint AS workload_count,
                  COALESCE(SUM(evaluated_count), 0)::bigint AS evaluated_count,
                  COALESCE(SUM(savings) FILTER (WHERE currency IS NULL), 0)::float8 AS total_savings,
                  COALESCE(SUM(cost) FILTER (WHERE currency IS NULL), 0)::float8 AS total_cost,
                  COALESCE((SELECT jsonb_agg(to_jsonb(fx) ORDER BY fx.currency) FROM per_currency fx), '[]'::jsonb) AS currency_totals,
                  COALESCE(jsonb_object_agg(cluster_id, jsonb_build_object(
                      'workload_count', workload_count, 'evaluated_workload_count', evaluated_count,
                      'total_savings', CASE WHEN currency IS NULL THEN COALESCE(savings, 0) ELSE savings END)
                      || CASE WHEN currency IS NULL THEN '{}'::jsonb ELSE jsonb_build_object(
                          'currency', currency, 'total_cost', cost, 'missing_rate_count', missing_rate_count) END
                      ), '{}'::jsonb) AS cluster_totals
           FROM per_cluster"#,
    )
    .bind(&clusters)
    .bind(scope.cluster_id)
    .bind(scope.namespace.as_deref())
    .bind(&currency.organizations)
    .bind(&currency.rates)
    .bind(&currency.organization_currencies)
    .fetch_one(&mut *tx)
    .await?;

    let by_namespace = sqlx::query(
        r#"WITH per_namespace AS (
               SELECT w.namespace, w.cluster_id, fx.currency, COUNT(*) AS workload_count,
                      COALESCE(SUM(w.potential_savings::float8 * price.rate), 0) AS namespace_savings
               FROM k8s_workload_metrics w
               JOIN k8s_clusters c ON (c.id,c.organization_id)=(w.cluster_id,w.organization_id)
               LEFT JOIN UNNEST($4::uuid[], $5::float8[], $6::text[]) AS fx(organization_id, rate, currency)
                 ON fx.organization_id = c.organization_id
               CROSS JOIN LATERAL (SELECT CASE WHEN fx.currency IS NULL THEN COALESCE(fx.rate, 1) ELSE fx.rate END AS rate) price
               WHERE c.id = ANY($1)
                 AND ($2::uuid IS NULL OR c.id = $2)
                 AND ($3::text IS NULL OR w.namespace = $3)
               GROUP BY w.namespace, w.cluster_id, fx.currency
               HAVING fx.currency IS NULL OR SUM(w.potential_savings::float8 * price.rate) > 0
           ), ranked AS (
               SELECT *, ROW_NUMBER() OVER (PARTITION BY currency ORDER BY namespace_savings DESC, namespace, cluster_id) AS rank
               FROM per_namespace
           )
           SELECT namespace, cluster_id, currency, workload_count, namespace_savings
           FROM ranked WHERE rank <= 10 ORDER BY currency, rank"#,
    )
    .bind(&clusters)
    .bind(scope.cluster_id)
    .bind(scope.namespace.as_deref())
    .bind(&currency.organizations)
    .bind(&currency.rates)
    .bind(&currency.organization_currencies)
    .fetch_all(&mut *tx)
    .await?;

    let ns_data: Vec<Value> = by_namespace
        .iter()
        .map(|r| {
            let mut item = json!({
                "namespace":       r.try_get::<String, _>("namespace").unwrap_or_default(),
                "cluster_id":      r.try_get::<Uuid, _>("cluster_id").ok(),
                "workload_count":  r.try_get::<i64, _>("workload_count").unwrap_or(0),
                "potential_savings": r.try_get::<f64, _>("namespace_savings").unwrap_or(0.0),
            });
            if scope.currency_mode.is_some() {
                item["currency"] = json!(r.try_get::<String, _>("currency")?);
            }
            Ok(item)
        })
        .collect::<Result<_, sqlx::Error>>()?;

    let mut data = json!({
        "cluster_count":   totals.try_get::<i64, _>("cluster_count").unwrap_or(0),
        "namespace_count": totals.try_get::<i64, _>("namespace_count").unwrap_or(0),
        "workload_count":  totals.try_get::<i64, _>("workload_count").unwrap_or(0),
        "evaluated_workload_count": totals.try_get::<i64, _>("evaluated_count")?,
        "cluster_totals":  totals.try_get::<Value, _>("cluster_totals")?,
        "top_namespaces":  ns_data,
    });
    if scope.currency_mode.is_some() {
        data["currency_totals"] = totals.try_get::<Value, _>("currency_totals")?;
    } else {
        data["currency"] = json!(currency.currency);
        data["currency_fallback"] = json!(currency.fallback);
        data["total_savings"] = json!(totals.try_get::<f64, _>("total_savings")?);
        data["total_cost"] = json!(totals.try_get::<f64, _>("total_cost")?);
    }
    Ok(Json(data))
}
