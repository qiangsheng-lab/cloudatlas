, cost_period AS (
    SELECT CURRENT_DATE - 30 AS first_day, CURRENT_DATE AS last_day,
           $4::text AS currency
), cost_keys AS MATERIALIZED (
    SELECT DISTINCT c.id AS ci_id, c.cloud_resource_id AS native_id,
           i.cloud_account_id, i.cloud_resource_id
    FROM members c
    JOIN ci_finops_resource_ids i ON i.ci_id = c.id AND i.organization_id = $1
), billed_candidates AS MATERIALIZED (
    SELECT e.id, k.ci_id, e.cost, e.currency,
           (k.cloud_account_id IS NOT NULL) AS account_match,
           (k.cloud_resource_id IS DISTINCT FROM k.native_id) AS provider_match
    FROM cost_keys k
    JOIN expenses e ON e.organization_id = $1 AND e.cloud_resource_id = k.cloud_resource_id
         AND (k.cloud_account_id IS NULL OR e.cloud_account_id = k.cloud_account_id)
    CROSS JOIN cost_period p
    WHERE e.date BETWEEN p.first_day AND p.last_day
), billed_lines AS MATERIALIZED (
    SELECT DISTINCT ON (id) id, ci_id, cost, currency
    FROM billed_candidates
    ORDER BY id, account_match DESC, provider_match DESC, ci_id
), direct_costs AS (
    SELECT b.ci_id, sum(d.cost) AS amount
    FROM billed_lines b
    CROSS JOIN LATERAL (
        SELECT d.cost FROM public.service_cost_direct_lines d
        WHERE d.organization_id = $1 AND d.expense_id = b.id
        OFFSET 0
    ) d
    WHERE b.currency = $4
    GROUP BY b.ci_id
), amortized_candidates AS MATERIALIZED (
    SELECT a.id, k.ci_id, a.cost,
           (k.cloud_account_id IS NOT NULL) AS account_match,
           (k.cloud_resource_id IS DISTINCT FROM k.native_id) AS provider_match
    FROM cost_keys k JOIN public.service_cost_amortized_lines a
         ON a.organization_id = $1 AND a.cloud_resource_id = k.cloud_resource_id
         AND (k.cloud_account_id IS NULL OR a.cloud_account_id = k.cloud_account_id)
    CROSS JOIN cost_period p
    WHERE a.date BETWEEN p.first_day AND p.last_day AND a.currency = p.currency
), amortized_lines AS (
    SELECT DISTINCT ON (id) ci_id, cost
    FROM amortized_candidates
    ORDER BY id, account_match DESC, provider_match DESC, ci_id
), prepaid_evidence AS (
    SELECT k.ci_id
    FROM cost_keys k CROSS JOIN cost_period p
    WHERE EXISTS (
        SELECT FROM public.service_cost_subscription_receipts r
        WHERE r.organization_id = $1 AND r.cloud_resource_id = k.cloud_resource_id
          AND (k.cloud_account_id IS NULL OR r.cloud_account_id = k.cloud_account_id)
          AND r.currency = p.currency AND r.date <= p.last_day
          AND (r.cost > 0 OR r.cost IS NULL)
    )
    AND NOT EXISTS (SELECT FROM amortized_candidates a WHERE a.ci_id = k.ci_id)
    GROUP BY k.ci_id
), amortized_costs AS (
    SELECT ci_id, sum(cost) AS amount FROM amortized_lines GROUP BY ci_id
), allocation_slice AS MATERIALIZED (
    SELECT a.ci_id, a.cost
    FROM public.service_cost_k8s_lines a
    WHERE a.organization_id = $1 AND a.currency = $4
      AND a.date BETWEEN CURRENT_DATE - 30 AND CURRENT_DATE
      AND a.ci_id = ANY(ARRAY(SELECT c.id FROM members c))
), allocated_costs AS (
    SELECT a.ci_id, sum(a.cost) AS amount
    FROM allocation_slice a
    GROUP BY a.ci_id
), billed_costs AS (
    SELECT ci_id, sum(cost) AS amount, count(*) AS expense_rows
    FROM billed_lines WHERE currency = $4 GROUP BY ci_id
), costs_by_ci AS MATERIALIZED (
    SELECT c.id AS ci_id, c.name AS ci_name, c.cloud_resource_id,
           b.amount AS billed_amount, coalesce(b.expense_rows, 0) AS expense_rows,
           d.amount AS direct, a.amount AS amortized_prepaid, k.amount AS allocated_k8s,
           CASE WHEN num_nonnulls(d.amount, a.amount, k.amount) > 0
                THEN coalesce(d.amount, 0) + coalesce(a.amount, 0) + coalesce(k.amount, 0)
           END AS service_cost,
           (p.ci_id IS NOT NULL) AS prepaid_unresolved,
           (coalesce(t.name = 'k8s_workload' AND account.provider = 'alibaba', false)
            AND k.amount IS NULL AND d.amount IS NULL) AS unallocated_cluster_workload
    FROM members c
    LEFT JOIN public.ci_types t ON t.id = c.ci_type_id
    LEFT JOIN public.cloud_accounts account
           ON (account.organization_id, account.id) = ($1, c.cloud_account_id)
    LEFT JOIN billed_costs b ON b.ci_id = c.id
    LEFT JOIN direct_costs d ON d.ci_id = c.id
    LEFT JOIN prepaid_evidence p ON p.ci_id = c.id
    LEFT JOIN amortized_costs a ON a.ci_id = c.id
    LEFT JOIN allocated_costs k ON k.ci_id = c.id
), cost_summary AS (
    SELECT jsonb_build_object(
        'basis', 'service_cost', 'currency', p.currency,
        'from', p.first_day, 'through', p.last_day,
        'service_cost', sum(c.service_cost), 'billed_amount', sum(c.billed_amount),
        'breakdown', jsonb_build_object(
            'direct', sum(c.direct), 'amortized_prepaid', sum(c.amortized_prepaid),
            'allocated_k8s', sum(c.allocated_k8s)
        ),
        'coverage', jsonb_build_object(
            'prepaid_unresolved', count(*) FILTER (WHERE c.prepaid_unresolved),
            'unallocated_cluster_workloads', count(*) FILTER (WHERE c.unallocated_cluster_workload)
        )
    ) AS data
    FROM cost_period p LEFT JOIN costs_by_ci c ON true
    GROUP BY p.currency, p.first_day, p.last_day
)
