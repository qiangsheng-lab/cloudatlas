WITH picked AS MATERIALIZED (
    SELECT id,resource_type FROM resources WHERE id=ANY($1)
), days AS MATERIALIZED (
    SELECT d.* FROM resource_charge_days($1,CASE WHEN $3 THEN '-infinity'::date ELSE CURRENT_DATE-29 END,CURRENT_DATE) d WHERE d.currency=$2
), costs AS (
    SELECT resource_id,sum(cost) AS total,sum(cost) FILTER(WHERE bill_date>=CURRENT_DATE-29) AS recent,
           max(bill_date) AS latest,count(*) FILTER(WHERE bill_date>=CURRENT_DATE-29) AS bill_days,
           CASE WHEN $4 THEN jsonb_agg(jsonb_build_object('date',bill_date,'cost',cost) ORDER BY bill_date)
               FILTER(WHERE bill_date>=CURRENT_DATE-29) END AS history
    FROM days GROUP BY resource_id
)
SELECT p.id, resource_attribution_teams(p.id) || jsonb_build_object('attributed_cost',
    jsonb_build_object('currency',$2::text,'total',CASE WHEN $3 THEN c.total END,'recent',c.recent,'latest',c.latest,
        'bill_days',COALESCE(c.bill_days,0),'method',CASE WHEN p.resource_type='bucket' THEN 'bucket' ELSE 'native_id' END,
        'history',COALESCE(c.history,'[]'::jsonb)))
FROM picked p LEFT JOIN costs c ON c.resource_id=p.id
