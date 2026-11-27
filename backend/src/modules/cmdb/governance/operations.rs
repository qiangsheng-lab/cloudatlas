use super::*;

const SUBJECTS: &str = include_str!("../perspective_subjects.sql");
const SCOPE:&str=", visible_scope AS (SELECT 1 WHERE $2='root' OR EXISTS (SELECT 1 FROM subjects WHERE id=$3)),
    deployments AS (SELECT id FROM local_deployments WHERE $2='root' OR subject_id=$3),
    members AS (SELECT DISTINCT c.id,c.cloud_resource_id FROM deployments d JOIN service_cis b ON b.service_id=d.id
                JOIN cis c ON c.id=b.ci_id AND c.organization_id=$1 AND c.deleted_at IS NULL)";
#[derive(Deserialize)]
pub struct ScopeQuery {
    by: Option<String>,
    subject: Option<Uuid>,
    #[serde(flatten)]
    page: PageQuery,
}
impl ScopeQuery {
    fn dimension(&self) -> AppResult<&str> {
        let by = self.by.as_deref().unwrap_or("root");
        if ![
            "root",
            "service",
            "application",
            "product",
            "team",
            "deployment",
            "set",
            "node",
        ]
        .contains(&by)
            || (by == "root") != self.subject.is_none()
        {
            return Err(AppError::Validation("Invalid business scope".into()));
        }
        Ok(by)
    }
}
#[utoipa::path(get,path="/api/v1/orgs/{org_id}/catalog/costs",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Directly bound CI billing coverage and deduplicated 30-day cost")))]
pub async fn costs(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<ScopeQuery>,
) -> AppResult<Json<Value>> {
    ensure_org_member(&s.db, org, c.user_id()?).await?;
    let by = q.dimension()?;
    let mut tx = super::super::scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let currency: String = sqlx::query_scalar(
        "SELECT coalesce(settings->>'currency','USD') FROM organizations WHERE id=$1",
    )
    .bind(org)
    .fetch_one(&mut *tx)
    .await?;
    let sql=format!("WITH {SUBJECTS}{SCOPE}, candidates AS (
      SELECT e.id,e.cost,e.currency,c.id AS ci_id FROM members c JOIN ci_finops_resource_ids i ON i.ci_id=c.id AND i.organization_id=$1
      JOIN expenses e ON e.organization_id=$1 AND e.cloud_resource_id=i.cloud_resource_id AND (i.cloud_account_id IS NULL OR e.cloud_account_id=i.cloud_account_id)
      WHERE e.date >= CURRENT_DATE - INTERVAL '30 days'), bills AS (SELECT DISTINCT id,cost,currency FROM candidates)
      SELECT jsonb_build_object('currency',$4::text,'from',(CURRENT_DATE-30),'through',CURRENT_DATE,'amount',(SELECT sum(cost)::float8 FROM bills WHERE currency=$4),
      'direct_cis',(SELECT count(*) FROM members),'matched_cis',(SELECT count(DISTINCT ci_id) FROM candidates WHERE currency=$4),
      'matched_bills',(SELECT count(*) FROM bills WHERE currency=$4),'other_currency_bills',(SELECT count(*) FROM bills WHERE currency<>$4))
      FROM visible_scope");
    let data: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(by)
        .bind(q.subject)
        .bind(currency)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Business scope".into()))?;
    Ok(Json(json!({"data":data})))
}

#[utoipa::path(get,path="/api/v1/orgs/{org_id}/catalog/activity",tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Current asset history and directly scoped service changes")))]
pub async fn activity(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Query(q): Query<ScopeQuery>,
) -> AppResult<Json<Value>> {
    ensure_org_member(&s.db, org, c.user_id()?).await?;
    let by = q.dimension()?;
    let mut tx = super::super::scoped_read::begin(&s.db, org, c.user_id()?).await?;
    let b = q.page.resolve(20, 100);
    let sql=format!("WITH {SUBJECTS}{SCOPE}, events AS (
      SELECT 'event:'||e.id AS id,e.event_type AS action,coalesce(c.display_name,c.name,'') AS name,to_timestamp(e.created_at) AS at,
       coalesce(e.payload->>'operation_id',e.payload->'extra'->>'operation_id') AS op
      FROM ci_events e JOIN cis c ON c.id=e.ci_id AND c.organization_id=$1 WHERE e.organization_id=$1 AND ($2='root' OR e.ci_id IN (SELECT id FROM members))
      UNION ALL
      SELECT 'audit:'||a.id,a.operation,coalesce(nullif(c.display_name,''),c.name,(SELECT name FROM services WHERE id::text=a.resource_id AND organization_id=$1),''),a.created_at,a.field_changes->>'operation_id'
      FROM ci_audit_logs a LEFT JOIN cis c ON c.id=a.ci_id AND c.organization_id=$1
      WHERE a.organization_id=$1 AND (current_schema() <> 'cmdb_scoped' OR c.id IS NOT NULL OR (a.resource_type='service' AND a.resource_id IN (SELECT id::text FROM deployments))) AND (($2='root' AND a.ci_id IS NOT NULL) OR a.ci_id IN (SELECT id FROM members)
       OR (a.resource_type='service' AND a.resource_id IN (SELECT id::text FROM deployments))
       OR (a.operation='ownership' AND EXISTS (SELECT 1 FROM jsonb_array_elements(a.field_changes->'catalog') snap
         WHERE ($2='deployment' AND snap->>'deployment_id'=$3::uuid::text) OR ($2='service' AND snap->>'service_id'=$3::uuid::text)
           OR ($2='product' AND snap->>'product_id'=$3::uuid::text) OR ($2='application' AND snap->>'application_id'=$3::uuid::text)
           OR ($2='team' AND snap->>'team_id'=$3::uuid::text) OR ($2='set' AND snap->>'deployment_id' IN (SELECT id::text FROM deployments)))))),
      grouped AS (SELECT coalesce('operation:'||op,id) AS id,max(at) AS at,(array_agg(action ORDER BY at DESC,id))[1] AS action,
       (array_agg(name ORDER BY at DESC,id))[1] AS name,count(*) AS records FROM events GROUP BY coalesce('operation:'||op,id)),
      page AS (SELECT * FROM grouped ORDER BY at DESC,id LIMIT $4 OFFSET $5)
      SELECT (SELECT count(*) FROM grouped),coalesce((SELECT jsonb_agg(to_jsonb(p) ORDER BY at DESC,id) FROM page p),'[]') FROM visible_scope");
    let (total, rows): (i64, Value) = sqlx::query_as(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(by)
        .bind(q.subject)
        .bind(b.limit)
        .bind(b.offset)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Business scope".into()))?;
    Ok(Json(json!({"data":rows,"meta":page_meta_json(total,&b)})))
}
