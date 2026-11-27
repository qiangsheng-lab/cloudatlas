WITH sources AS MATERIALIZED (
    SELECT a.id,a.name,a.provider,a.is_active,a.organization_id,
           COALESCE(o.settings->>'currency','USD') AS currency,a.id=ANY($2::uuid[]) AS financial
    FROM cloud_accounts a JOIN organizations o ON o.id=a.organization_id
    WHERE a.id=ANY($1::uuid[]) AND a.deleted_at IS NULL
), visible_cis AS MATERIALIZED (
    SELECT c.id,c.organization_id,c.cloud_account_id FROM cis c
    JOIN sources s ON (s.id,s.organization_id)=(c.cloud_account_id,c.organization_id)
    WHERE c.deleted_at IS NULL AND ($3::uuid IS NULL OR c.id IN (
        SELECT ci_id FROM workspace_inventory_assets($3,$4,NULL,NULL,NULL)
    ))
), linked AS MATERIALIZED (
    SELECT DISTINCT l.cloud_account_id,l.cloud_resource_id FROM ci_finops_resource_ids l
    JOIN visible_cis c ON (c.id,c.organization_id,c.cloud_account_id)=(l.ci_id,l.organization_id,l.cloud_account_id)
), inventory AS (
    SELECT s.id,COUNT(*) AS resources,COUNT(l.cloud_resource_id) AS linked_resources
    FROM sources s JOIN resources r ON (r.organization_id,r.cloud_account_id)=(s.organization_id,s.id)
    LEFT JOIN linked l ON (l.cloud_account_id,l.cloud_resource_id)=(s.id,r.cloud_resource_id)
    WHERE r.active GROUP BY s.id
), raw AS (
    SELECT s.id,COUNT(*) AS raw_rows,MAX(r.imported_at) AS last_import_at FROM sources s
    JOIN raw_expenses r ON (r.organization_id,r.cloud_account_id)=(s.organization_id,s.id)
    WHERE r.billing_period BETWEEN CURRENT_DATE-29 AND CURRENT_DATE GROUP BY s.id
), costs AS (
    SELECT s.id,COUNT(*) AS expense_rows,MAX(e.date) AS latest_expense_date,
           COUNT(*) FILTER (WHERE e.currency<>s.currency) AS currency_mismatch_rows,
           COUNT(*) FILTER (WHERE l.cloud_resource_id IS NULL) AS unmatched_rows,
           SUM(e.cost) FILTER (WHERE e.currency=s.currency) AS total_cost,
           SUM(e.cost) FILTER (WHERE e.currency=s.currency AND l.cloud_resource_id IS NULL) AS unmatched_cost,
           SUM(e.cost) FILTER (WHERE e.currency=s.currency AND p.id IS NULL) AS unallocated_cost
    FROM sources s JOIN expenses e ON (e.organization_id,e.cloud_account_id)=(s.organization_id,s.id)
    LEFT JOIN linked l ON (l.cloud_account_id,l.cloud_resource_id)=(s.id,e.cloud_resource_id)
    LEFT JOIN pools p ON (p.id,p.organization_id)=(e.pool_id,s.organization_id) AND p.deleted_at IS NULL
    WHERE e.date BETWEEN CURRENT_DATE-29 AND CURRENT_DATE GROUP BY s.id
), recent_jobs AS (
    SELECT DISTINCT ON (s.id,j.job_kind) s.id AS cloud_account_id,j.job_kind,j.id,j.status::text,j.phase,j.created_at,j.completed_at,
           CASE WHEN $3::uuid IS NULL THEN j.error_message END AS error_message
    FROM sources s JOIN sync_jobs j ON (j.organization_id,j.cloud_account_id)=(s.organization_id,s.id)
    WHERE j.job_kind IN ('discovery','billing_import') ORDER BY s.id,j.job_kind,j.created_at DESC,j.id DESC
)
SELECT jsonb_build_object(
    'id',s.id,'name',s.name,'provider',s.provider,'is_active',s.is_active,'currency',s.currency,
    'resources',COALESCE(i.resources,0),'linked_resources',COALESCE(i.linked_resources,0),
    'cis',(SELECT count(*) FROM visible_cis c WHERE c.cloud_account_id=s.id),
    'raw_rows',COALESCE(r.raw_rows,0),'last_import_at',r.last_import_at,
    'expense_rows',COALESCE(e.expense_rows,0),'latest_expense_date',e.latest_expense_date,
    'currency_mismatch_rows',CASE WHEN s.financial THEN COALESCE(e.currency_mismatch_rows,0) END,
    'unmatched_rows',CASE WHEN s.financial THEN COALESCE(e.unmatched_rows,0) END,
    'total_cost',CASE WHEN s.financial THEN COALESCE(e.total_cost,0) END,
    'unmatched_cost',CASE WHEN s.financial THEN COALESCE(e.unmatched_cost,0) END,
    'unallocated_cost',CASE WHEN s.financial THEN COALESCE(e.unallocated_cost,0) END,
    'discovery_job',(SELECT to_jsonb(j)-'cloud_account_id' FROM recent_jobs j WHERE j.cloud_account_id=s.id AND j.job_kind='discovery'),
    'billing_job',(SELECT to_jsonb(j)-'cloud_account_id' FROM recent_jobs j WHERE j.cloud_account_id=s.id AND j.job_kind='billing_import')
)
FROM sources s LEFT JOIN inventory i USING(id) LEFT JOIN raw r USING(id) LEFT JOIN costs e USING(id) ORDER BY s.name,s.id
