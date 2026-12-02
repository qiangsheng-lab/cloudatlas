WITH items AS MATERIALIZED (
    SELECT l.*, billed_cost * ($5::jsonb->>l.currency)::numeric AS workspace_cost
    FROM aws_cur_line_items l WHERE organization_id=$1 AND cloud_account_id=$2 AND period_start=$3
), daily AS (
    SELECT resource_id,posting_date, sum(workspace_cost) AS cost,
           max(columns->>'lineItem/ResourceId') AS resource_name,
           left(string_agg(DISTINCT service,' / ' ORDER BY service),255) AS services,
           max(region) AS region,max(resource_type) AS resource_type,
           coalesce((array_agg(tags ORDER BY shard_key,row_number) FILTER (WHERE tags<>'{}'))[1],'{}') AS tags,
           jsonb_agg(jsonb_build_object('resource_id',resource_id,'service_name',service,
                     'billing_item',columns->>'lineItem/UsageType','line_type',line_type,'line_service',service,
                     'line_resource_type',resource_type,'original_amount',billed_cost,'original_currency',currency,
                     'workspace_cost',workspace_cost,'shard_key',shard_key,'row_number',row_number) ORDER BY shard_key,row_number) AS evidence
    FROM items GROUP BY resource_id,posting_date
)
INSERT INTO raw_expenses(organization_id,cloud_account_id,external_id,billing_period,cloud_resource_id,
    resource_name,resource_type,cloud_region,cost,currency,service_name,cloud_specific)
SELECT $1,$2,resource_id,posting_date,resource_id,resource_name,resource_type::resource_type,region,cost,$4,services,
       jsonb_build_object('tags',tags,'line_items',evidence,'line_count',jsonb_array_length(evidence))
FROM daily
ON CONFLICT(cloud_account_id,external_id,billing_period) DO UPDATE SET
    cloud_resource_id=excluded.cloud_resource_id,resource_name=excluded.resource_name,resource_type=excluded.resource_type,
    cloud_region=excluded.cloud_region,cost=excluded.cost,currency=excluded.currency,service_name=excluded.service_name,
    cloud_specific=excluded.cloud_specific,imported_at=now()
