WITH period AS MATERIALIZED (
    SELECT * FROM expenses WHERE organization_id=$1 AND date BETWEEN $2 AND $3
), spend AS MATERIALIZED (
    SELECT * FROM period WHERE currency=$4
), assets AS (
    SELECT DISTINCT cloud_account_id,cloud_resource_id FROM spend
), services_per_asset AS MATERIALIZED (
    SELECT DISTINCT a.cloud_account_id,a.cloud_resource_id,s.id AS service_id
    FROM assets a JOIN ci_finops_resource_ids c
      ON c.organization_id=$1 AND (c.cloud_account_id,c.cloud_resource_id)=(a.cloud_account_id,a.cloud_resource_id)
    JOIN service_cis sc ON sc.ci_id=c.ci_id
    JOIN services s ON s.organization_id=$1 AND s.id=sc.service_id AND s.deleted_at IS NULL
), applied_rules AS MATERIALIZED (
    SELECT e.id AS expense_id,r.id AS rule_id,r.revision,r.cost_center_id
    FROM spend e JOIN services_per_asset a USING (cloud_account_id,cloud_resource_id)
    CROSS JOIN LATERAL showback_rule_at($1,a.service_id,e.date) r
), owners AS (
    SELECT expense_id,count(DISTINCT cost_center_id) AS owner_count,
        (array_agg(cost_center_id) FILTER (WHERE cost_center_id IS NOT NULL))[1] AS center
    FROM applied_rules GROUP BY expense_id
), adjustments AS MATERIALIZED (
    SELECT * FROM showback_adjustments WHERE organization_id=$1 AND posting_date BETWEEN $2 AND $3 AND currency=$4
), ledger AS MATERIALIZED (
    SELECT e.cloud_account_id,e.cloud_resource_id,e.cost,e.pool_id,
        CASE WHEN o.owner_count=1 THEN o.center END AS cost_center_id,coalesce(o.owner_count>1,false) AS ambiguous
    FROM spend e LEFT JOIN owners o ON o.expense_id=e.id
    UNION ALL
    SELECT NULL,NULL,amount,NULL,cost_center_id,false FROM adjustments
), pool_rows AS (
    SELECT p.id AS pool_id,p.name AS pool_name,p.description AS pool_description,coalesce(sum(l.cost),0) AS cost,
        count(DISTINCT (l.cloud_account_id,l.cloud_resource_id)) FILTER (WHERE l.cloud_resource_id IS NOT NULL) AS resource_count
    FROM pools p LEFT JOIN ledger l ON l.pool_id=p.id WHERE p.organization_id=$1 AND p.deleted_at IS NULL GROUP BY p.id
), center_rows AS (
    SELECT c.id AS cost_center_id,c.name AS cost_center_name,c.code AS cost_center_code,coalesce(sum(l.cost),0) AS cost,
        count(DISTINCT (l.cloud_account_id,l.cloud_resource_id)) FILTER (WHERE l.cloud_resource_id IS NOT NULL) AS resource_count
    FROM cost_centers c LEFT JOIN ledger l ON c.id=l.cost_center_id WHERE c.organization_id=$1 GROUP BY c.id
), totals AS (
    SELECT coalesce(sum(cost),0) AS total,
        coalesce(sum(cost) FILTER(WHERE cost_center_id IS NULL),0) AS center_gap,
        coalesce(sum(cost) FILTER(WHERE NOT EXISTS(SELECT 1 FROM pool_rows p WHERE p.pool_id=l.pool_id)),0) AS pool_gap,
        coalesce(sum(cost) FILTER(WHERE ambiguous),0) AS ambiguous_cost,
        count(DISTINCT (cloud_account_id,cloud_resource_id)) FILTER(WHERE ambiguous) AS ambiguous_resources
    FROM ledger l
)
SELECT jsonb_build_object(
    'period_days',$3::date-$2::date+1,'start_date',$2::date,'end_date',$3::date,'currency',$4::text,'total_cost',t.total,
    'unallocated_cost',t.pool_gap,'unallocated_pct',coalesce(t.pool_gap*100/nullif(t.total,0),0),'cost_center_unallocated_cost',t.center_gap,
    'ambiguous_cost',t.ambiguous_cost,'ambiguous_resources',t.ambiguous_resources,
    'excluded_currency_rows',(SELECT count(*) FROM period WHERE currency<>$4) +
        (SELECT count(*) FROM showback_adjustments WHERE organization_id=$1 AND posting_date BETWEEN $2 AND $3 AND currency<>$4),
    'by_pool',coalesce((SELECT jsonb_agg(to_jsonb(p)||jsonb_build_object('allocation_pct',coalesce(p.cost*100/nullif(t.total,0),0))
        ORDER BY p.cost DESC,p.pool_name,p.pool_id) FROM pool_rows p),'[]'),
    'by_cost_center',coalesce((SELECT jsonb_agg(to_jsonb(c)||jsonb_build_object('allocation_pct',coalesce(c.cost*100/nullif(t.total,0),0))
        ORDER BY c.cost DESC,c.cost_center_name,c.cost_center_id) FROM center_rows c),'[]'),
    'rule_version','service-cost-center/v1','assignment_revisions',coalesce((SELECT jsonb_agg(to_jsonb(a)||jsonb_build_object('service_name',s.name,'cost_center_name',c.name) ORDER BY a.revision)
       FROM showback_assignments a JOIN services s ON s.id=a.service_id LEFT JOIN cost_centers c ON c.id=a.cost_center_id WHERE a.id IN (SELECT rule_id FROM applied_rules)),'[]'),
    'adjustment_total',coalesce((SELECT sum(amount) FROM adjustments),0),
    'adjustments',coalesce((SELECT jsonb_agg((to_jsonb(a)-'organization_id')||jsonb_build_object('related_month',to_char(related_month,'YYYY-MM'))
       ORDER BY posting_date,created_at,id) FROM adjustments a),'[]')
) FROM totals t
