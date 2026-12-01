, amounts AS (
 SELECT tag.key tag_key,tag.value tag_value,sum(e.cost) cost FROM ledger e
 CROSS JOIN LATERAL jsonb_each_text(e.tags) tag GROUP BY 1,2
), ranked AS (
 SELECT *,sum(cost) OVER (PARTITION BY tag_key) total,row_number() OVER(PARTITION BY tag_key ORDER BY cost DESC,tag_value) rank FROM amounts
), keys AS (
 SELECT tag_key,max(total) total_cost,jsonb_agg(jsonb_build_object('tag_value',tag_value,'cost',cost,'pct',coalesce(round(cost*100/nullif(total,0),1),0)) ORDER BY rank) AS values
 FROM ranked WHERE rank<=20 GROUP BY tag_key ORDER BY total_cost DESC,tag_key LIMIT 30
)
SELECT coalesce(jsonb_agg(to_jsonb(k) ORDER BY total_cost DESC,tag_key),'[]') FROM keys k
