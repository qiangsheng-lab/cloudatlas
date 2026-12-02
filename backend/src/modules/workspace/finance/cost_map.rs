use super::{Ledger, LEDGER};
use crate::error::{AppError, AppResult};
use crate::modules::expense::{
    handlers::dim_sql_expr,
    regions::{region_report, RegionSpend, CDN_AREAS},
};
use serde_json::{json, Value};
use sqlx::PgConnection;

pub(super) async fn regions(ledger: &Ledger<'_>, db: &mut PgConnection) -> AppResult<Value> {
    let statement = format!(
        r#"{LEDGER}, charges AS (
            SELECT COALESCE(btrim(e.cloud_region), '') AS region, ca.provider::text AS cloud_type,
                   COALESCE(ca.provider::text = 'alibaba' AND upper(btrim(e.cloud_region)) = ANY($10)
                       AND lower(btrim(e.service_name)) IN ('cdn', 'dcdn'), false) AS cdn_area,
                   e.cloud_account_id, e.cloud_resource_id, e.cost
            FROM ledger e
            JOIN cloud_accounts ca ON (ca.organization_id, ca.id) = (e.organization_id, e.cloud_account_id)
        ), spend AS (
            SELECT region, cloud_type, cdn_area,
                   COUNT(DISTINCT (cloud_account_id, cloud_resource_id)) AS resource_count,
                   SUM(cost)::float8 AS total_cost
            FROM charges
            GROUP BY region, cloud_type, cdn_area
        )
        SELECT COALESCE(jsonb_agg(to_jsonb(s) ORDER BY total_cost DESC, cloud_type, region, cdn_area), '[]')
        FROM spend s"#
    );
    let area_codes: Vec<_> = CDN_AREAS.iter().map(|area| area.0).collect();
    let rows: Vec<RegionSpend> = serde_json::from_value(
        ledger
            .query(&statement)
            .bind(area_codes)
            .fetch_one(db)
            .await?,
    )
    .map_err(|error| AppError::Internal(error.into()))?;
    let mut response = region_report(&rows, ledger.start, ledger.end);
    response["currency"] = json!(ledger.scope.currency);
    Ok(response)
}

fn dimension(name: &str) -> AppResult<&'static str> {
    dim_sql_expr(name).ok_or_else(|| AppError::Validation(format!("Unknown dimension: {name}")))
}

pub(super) async fn treemap(ledger: &Ledger<'_>, db: &mut PgConnection) -> AppResult<Value> {
    let filters = ledger.filter;
    let primary = filters.primary_dim.as_deref().unwrap_or("service");
    let secondary = filters
        .secondary_dim
        .as_deref()
        .filter(|name| !name.is_empty());
    let primary_expr = dimension(primary)?;
    let secondary_expr = secondary
        .map(dimension)
        .transpose()?
        .unwrap_or("NULL::text");
    let filter_expr = filters
        .filter_dim
        .as_deref()
        .filter(|name| !name.is_empty())
        .map(dimension)
        .transpose()?;
    let filter_val = filter_expr.and(filters.filter_val.as_deref());
    let filter_expr = filter_expr.unwrap_or("NULL::text");
    let (select_secondary, grouping) = if secondary.is_some() {
        (
            "secondary_key",
            "(primary_key, secondary_key), (primary_key), ()",
        )
    } else {
        ("NULL::text AS secondary_key", "(primary_key), ()")
    };
    let statement = format!(
        r#"{LEDGER}, dimensions AS (
            SELECT {primary_expr} AS primary_key, {secondary_expr} AS secondary_key,
                   e.cloud_account_id, e.cloud_resource_id, e.cost
            FROM ledger e
            JOIN cloud_accounts ca ON (ca.organization_id, ca.id) = (e.organization_id, e.cloud_account_id)
            LEFT JOIN pools p ON (p.organization_id, p.id) = (e.organization_id, e.pool_id)
            WHERE $10::text IS NULL OR {filter_expr} = $10
        ), spend AS (
            SELECT primary_key, {select_secondary}, COALESCE(SUM(cost), 0) AS cost,
                   COUNT(DISTINCT (cloud_account_id, cloud_resource_id)) AS resource_count
            FROM dimensions
            GROUP BY GROUPING SETS ({grouping})
        ), parents AS (
            SELECT * FROM spend WHERE primary_key IS NOT NULL AND secondary_key IS NULL
            ORDER BY cost DESC, primary_key LIMIT 200
        ), children AS (
            SELECT primary_key, jsonb_agg(jsonb_build_object(
                'key', secondary_key, 'label', secondary_key, 'cost', round(cost, 2),
                'pct', CASE WHEN parent_cost > 0 THEN round(cost * 100 / parent_cost, 1) ELSE 0 END,
                'resource_count', resource_count
            ) ORDER BY cost DESC, secondary_key) AS nodes
            FROM (
                SELECT c.*, p.cost AS parent_cost,
                       row_number() OVER (PARTITION BY c.primary_key ORDER BY c.cost DESC, c.secondary_key) AS rank
                FROM spend c JOIN parents p USING (primary_key)
                WHERE c.secondary_key IS NOT NULL
            ) ranked
            WHERE rank <= 200
            GROUP BY primary_key
        ), total AS (
            SELECT cost FROM spend WHERE primary_key IS NULL
        )
        SELECT jsonb_build_object(
            'total_cost', round(t.cost, 2),
            'nodes', (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                'key', p.primary_key, 'label', p.primary_key, 'cost', round(p.cost, 2),
                'pct', CASE WHEN t.cost > 0 THEN round(p.cost * 100 / t.cost, 1) ELSE 0 END,
                'resource_count', p.resource_count
            ) || CASE WHEN c.nodes IS NULL THEN '{{}}'::jsonb ELSE jsonb_build_object('children', c.nodes) END
            ORDER BY p.cost DESC, p.primary_key), '[]') FROM parents p LEFT JOIN children c USING (primary_key))
        )
        FROM total t"#
    );
    let mut response = ledger
        .query(&statement)
        .bind(filter_val)
        .fetch_one(db)
        .await?;
    response["dims"] = json!({"primary": primary, "secondary": secondary});
    response["currency"] = json!(ledger.scope.currency);
    Ok(response)
}

pub(super) async fn unit_economics(ledger: &Ledger<'_>, db: &mut PgConnection) -> AppResult<Value> {
    let statement = format!(
        r#"{LEDGER}, spend AS (
            SELECT resource_type::text AS resource_type, SUM(cost) AS total,
                   COUNT(DISTINCT (cloud_account_id, cloud_resource_id)) AS resource_count
            FROM ledger GROUP BY 1
        ), report AS (
            SELECT *, SUM(total) OVER () AS grand_total FROM spend
        )
        SELECT jsonb_build_object(
            'data', COALESCE(jsonb_agg(jsonb_build_object(
                'resource_type', resource_type, 'resource_count', resource_count,
                'total_cost', round(total, 2), 'avg_daily_cost', round(total / $10::bigint, 2),
                'avg_cost_per_resource', round(total / NULLIF(resource_count, 0), 2),
                'pct_of_total', CASE WHEN grand_total > 0 THEN round(total * 100 / grand_total, 1) ELSE 0 END
            ) ORDER BY total DESC, resource_type), '[]'),
            'total_cost', COALESCE(round(MAX(grand_total), 2), 0),
            'period_days', $10::bigint,
            'currency', $2::text
        )
        FROM report"#
    );
    let period_days = (ledger.end - ledger.start).num_days() + 1;
    Ok(ledger
        .query(&statement)
        .bind(period_days)
        .fetch_one(db)
        .await?)
}
