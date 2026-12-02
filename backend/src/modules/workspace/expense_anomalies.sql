, scored AS (
 SELECT date,cloud_account_id,cloud_resource_id,resource_name,resource_type,cost,
 avg(cost) OVER series mean_cost,stddev(cost) OVER series deviation
 FROM ledger WINDOW series AS (PARTITION BY cloud_account_id,cloud_resource_id)
), anomalies AS (
 SELECT date,cloud_account_id,cloud_resource_id,resource_name,resource_type,cost,mean_cost,
    abs(cost-mean_cost)/nullif(deviation,0) z_score,coalesce((cost-mean_cost)*100/nullif(mean_cost,0),0) deviation_pct
 FROM scored WHERE date >= $10::date AND abs(cost-mean_cost)>2.5*deviation
 ORDER BY z_score DESC,date DESC,cloud_account_id,cloud_resource_id LIMIT 50
)
SELECT coalesce(jsonb_agg(to_jsonb(a) ORDER BY z_score DESC,date DESC,cloud_account_id,cloud_resource_id),'[]') FROM anomalies a
