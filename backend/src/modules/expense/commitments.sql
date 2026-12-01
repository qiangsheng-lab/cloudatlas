-- Each connection is one billing source. Combine additive provider quantities before
-- dividing; never combine billing currencies, fee units, or incomplete source periods.
WITH accounts AS (
    SELECT id, organization_id, name, provider::text FROM cloud_accounts WHERE id = ANY($1)
), reports AS MATERIALIZED (
    SELECT r.* FROM aws_cur_reports r JOIN accounts a
      ON (r.cloud_account_id, r.organization_id) = (a.id, a.organization_id)
    WHERE r.period_end > $2::date AND r.period_start <= $3::date
), attempts AS (
    SELECT a.cloud_account_id, bool_or(a.status='incomplete') AS incomplete,
           jsonb_agg(jsonb_build_object('period_start',a.period_start,'status',a.status,'started_at',a.started_at)
               ORDER BY a.period_start) AS outstanding
    FROM aws_cur_import_attempts a JOIN accounts s ON (a.organization_id,a.cloud_account_id)=(s.organization_id,s.id)
    WHERE a.period_start<= $3::date AND a.period_start+interval '1 month'>$2::date
        AND a.status IN ('running','incomplete')
    GROUP BY a.cloud_account_id
), freshness AS (
    SELECT cloud_account_id, max(imported_at) AS imported_at, max(covered_through) AS covered_through,
           jsonb_agg(jsonb_build_object('period_start',period_start,'period_end_exclusive',period_end,
               'assembly_id',assembly_id,'covered_through',covered_through) ORDER BY period_start) AS assemblies,
           sum(greatest(0,least(covered_through,period_end-1,$3::date)-greatest(period_start,$2::date)+1))
               FILTER (WHERE covered_through IS NOT NULL) AS confirmed_days
    FROM reports GROUP BY cloud_account_id
), charges AS (
    SELECT l.cloud_account_id,l.currency,l.line_type,l.usage_start,l.usage_end,l.columns,
           l.columns->>'lineItem/ProductCode' AS product,
           l.columns->>'lineItem/UsageType' AS usage_type,
           l.columns->>'lineItem/Operation' AS operation
    FROM reports r JOIN aws_cur_line_items l USING (organization_id,cloud_account_id,period_start)
    WHERE NOT $4 AND l.usage_start < (($3::date+1)::timestamp AT TIME ZONE 'UTC') AND
          (l.usage_end > ($2::date::timestamp AT TIME ZONE 'UTC') OR
           l.usage_end IS NULL)
), classified AS (
    SELECT *,
        line_type IN ('Usage','DiscountedUsage','SavingsPlanCoveredUsage') AND product='AmazonEC2'
            AND usage_type ~ '(^|-)BoxUsage:' AND operation='RunInstances' AS compute,
        line_type IN ('Usage','DiscountedUsage','SavingsPlanCoveredUsage') AND (product IS NULL OR
            (product='AmazonEC2' AND (usage_type IS NULL OR (usage_type ~ '(^|-)BoxUsage:' AND operation IS NULL)))) AS unknown_compute,
        line_type='RIFee' AND product='AmazonEC2' AS ri_fee,
        line_type='SavingsPlanRecurringFee' AS sp_fee,
        usage_start >= ($2::date::timestamp AT TIME ZONE 'UTC') AND usage_end IS NOT NULL AND
            usage_end > usage_start AND usage_end <= (($3::date+1)::timestamp AT TIME ZONE 'UTC') AS in_window,
        CASE WHEN (columns->>'pricing/publicOnDemandCost') ~ '^[0-9]{1,24}([.][0-9]{1,24})?$'
            AND coalesce(columns->>'pricing/currency',currency)=currency
            THEN (columns->>'pricing/publicOnDemandCost')::numeric END AS list_cost,
        CASE WHEN (columns->>'savingsPlan/TotalCommitmentToDate') ~ '^[0-9]{1,24}([.][0-9]{1,24})?$'
            THEN (columns->>'savingsPlan/TotalCommitmentToDate')::numeric END AS sp_purchased,
        CASE WHEN (columns->>'savingsPlan/UsedCommitment') ~ '^[0-9]{1,24}([.][0-9]{1,24})?$'
            THEN (columns->>'savingsPlan/UsedCommitment')::numeric END AS sp_used,
        CASE WHEN (columns->>'reservation/TotalReservedUnits') ~ '^[0-9]{1,24}([.][0-9]{1,24})?$'
            THEN (columns->>'reservation/TotalReservedUnits')::numeric END AS ri_hours,
        CASE WHEN (columns->>'reservation/UnusedQuantity') ~ '^[0-9]{1,24}([.][0-9]{1,24})?$'
            THEN (columns->>'reservation/UnusedQuantity')::numeric END AS ri_unused_hours,
        CASE WHEN (columns->>'reservation/UnusedAmortizedUpfrontFeeForBillingPeriod') ~ '^[0-9]{1,24}([.][0-9]{1,24})?$'
            AND (columns->>'reservation/UnusedRecurringFee') ~ '^[0-9]{1,24}([.][0-9]{1,24})?$'
            THEN (columns->>'reservation/UnusedAmortizedUpfrontFeeForBillingPeriod')::numeric +
                 (columns->>'reservation/UnusedRecurringFee')::numeric END AS ri_unused_cost
    FROM charges
), sums AS (
    SELECT cloud_account_id,currency,
        sum(list_cost) FILTER(WHERE compute) AS eligible,
        coalesce(sum(list_cost) FILTER(WHERE compute AND line_type='DiscountedUsage'),0) AS ri_covered,
        coalesce(sum(list_cost) FILTER(WHERE compute AND line_type='SavingsPlanCoveredUsage'),0) AS sp_covered,
        bool_or(unknown_compute OR (compute AND (NOT in_window OR list_cost IS NULL))) AS invalid_compute,
        sum(sp_purchased) FILTER(WHERE sp_fee) AS sp_total,
        sum(sp_used) FILTER(WHERE sp_fee) AS sp_actual,
        bool_or(NOT in_window OR sp_purchased IS NULL OR sp_used IS NULL OR sp_used>sp_purchased)
            FILTER(WHERE sp_fee) AS invalid_sp,
        sum(ri_hours) FILTER(WHERE ri_fee) AS ri_total,
        sum(ri_hours-ri_unused_hours) FILTER(WHERE ri_fee) AS ri_actual,
        bool_or(NOT in_window OR ri_hours IS NULL OR ri_unused_hours IS NULL OR ri_unused_hours>ri_hours)
            FILTER(WHERE ri_fee) AS invalid_ri,
        CASE WHEN bool_and(ri_unused_cost IS NOT NULL AND in_window) FILTER(WHERE ri_fee)
             THEN sum(ri_unused_cost) FILTER(WHERE ri_fee) END AS ri_unused_cost,
        bool_or(line_type='RIFee' AND product IS NULL) AS unknown_ri
    FROM classified GROUP BY cloud_account_id,currency
), scoped AS (
    SELECT a.id,a.name,a.provider,f.covered_through,f.imported_at,f.assemblies,t.outstanding,s.*,
        CASE WHEN $4 THEN 'unsupported_filters'
             WHEN a.provider <> 'aws' THEN 'unsupported_provider'
             WHEN t.incomplete THEN 'refresh_incomplete'
             WHEN t.outstanding IS NOT NULL THEN 'refresh_running'
             WHEN f.imported_at IS NULL THEN 'no_report'
             WHEN coalesce(f.confirmed_days,0) < ($3::date-$2::date+1) THEN 'incomplete_period'
             ELSE 'available' END AS scope_status
    FROM accounts a LEFT JOIN freshness f ON f.cloud_account_id=a.id
    LEFT JOIN attempts t ON t.cloud_account_id=a.id
    LEFT JOIN sums s ON s.cloud_account_id=a.id
), measured AS (
    SELECT *,
        CASE WHEN scope_status<>'available' THEN scope_status WHEN invalid_compute THEN 'missing_fields'
             WHEN coalesce(eligible,0)=0 THEN 'no_eligible_spend' ELSE 'available' END AS coverage_status,
        CASE WHEN scope_status<>'available' THEN scope_status WHEN invalid_sp THEN 'missing_fields'
             WHEN coalesce(sp_total,0)=0 THEN 'no_fee_evidence' ELSE 'available' END AS sp_status,
        CASE WHEN scope_status<>'available' THEN scope_status
             WHEN extract(day FROM $2::date)<>1 OR extract(day FROM ($3::date+1))<>1 THEN 'whole_months_required'
             WHEN invalid_ri OR unknown_ri THEN 'missing_fields'
             WHEN coalesce(ri_total,0)=0 THEN 'no_fee_evidence' ELSE 'available' END AS ri_status
    FROM scoped
)
SELECT coalesce(jsonb_agg(jsonb_build_object(
    'account_id',id,'account_name',name,'provider',provider,'currency',currency,
    'imported_at',imported_at,'covered_through',covered_through,'assemblies',coalesce(assemblies,'[]'),'scope_status',scope_status,'outstanding_refreshes',coalesce(outstanding,'[]'),
    'coverage',jsonb_build_object('status',coverage_status,'scope','ec2_linux_shared_box_usage','unit','public_on_demand_cost',
        'eligible',CASE WHEN coverage_status='available' THEN trim_scale(eligible) END,
        'ri_covered',CASE WHEN coverage_status='available' THEN trim_scale(ri_covered) END,
        'sp_covered',CASE WHEN coverage_status='available' THEN trim_scale(sp_covered) END,
        'percent',CASE WHEN coverage_status='available' THEN round(100*(ri_covered+sp_covered)/eligible,2) END),
    'savings_plans',jsonb_build_object('status',sp_status,'scope','all_savings_plan_recurring_fees','unit','commitment_cost',
        'purchased',CASE WHEN sp_status='available' THEN trim_scale(sp_total) END,
        'used',CASE WHEN sp_status='available' THEN trim_scale(sp_actual) END,
        'percent',CASE WHEN sp_status='available' THEN round(100*sp_actual/sp_total,2) END,
        'unused_cost',CASE WHEN sp_status='available' THEN trim_scale(sp_total-sp_actual) END),
    'reservations',jsonb_build_object('status',ri_status,'scope','ec2_monthly_ri_fees','unit','instance_hours',
        'purchased',CASE WHEN ri_status='available' THEN trim_scale(ri_total) END,
        'used',CASE WHEN ri_status='available' THEN trim_scale(ri_actual) END,
        'percent',CASE WHEN ri_status='available' THEN round(100*ri_actual/ri_total,2) END,
        'unused_cost',CASE WHEN scope_status='available' AND NOT coalesce(unknown_ri,false) AND
          extract(day FROM $2::date)=1 AND extract(day FROM ($3::date+1))=1 THEN trim_scale(ri_unused_cost) END)
) ORDER BY name,id,currency),'[]'::jsonb) FROM measured
