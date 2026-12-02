WITH sources AS (SELECT id,organization_id,name,deleted_at FROM cloud_accounts WHERE id=ANY($1::uuid[])), buckets AS MATERIALIZED (
 SELECT b.id,b.organization_id,b.ci_id,b.cloud_account_id,b.account_name,b.provider,b.region,b.name,
        b.cloud_resource_id,b.tags,b.last_seen
 FROM storage_bucket_assets b JOIN sources a ON (a.organization_id,a.id)=(b.organization_id,b.cloud_account_id)
 WHERE ($5::uuid IS NULL OR b.cloud_account_id=$5)
), name_teams AS (
 -- A restriction on the window partition key limits catalog matching to visible buckets.
 -- A join to resource_name_teams after ranking would compare every resource to the catalog.
 SELECT m.bucket_id,jsonb_agg(to_jsonb(m)-'bucket_id'-'organization_id'-'cloud_account_id' ORDER BY m.team_name,m.team_id) AS matches
 FROM storage_bucket_name_teams m WHERE m.bucket_id=ANY(ARRAY(SELECT id FROM buckets))
 GROUP BY m.bucket_id
), selected AS (
 SELECT b.*,COALESCE(own.owners,'[]') AS owners,own.services,
        CASE WHEN own.services=0 THEN COALESCE(n.matches,'[]') ELSE '[]' END AS name_teams
 FROM buckets b
 LEFT JOIN name_teams n ON n.bucket_id=b.id
 CROSS JOIN LATERAL (SELECT jsonb_agg(to_jsonb(o)-'bucket_id'-'organization_id' ORDER BY o.service_name,o.deployment_id) AS owners,
                            count(DISTINCT service_id) AS services FROM storage_bucket_owners o WHERE o.bucket_id=b.id) own

), period_buckets AS MATERIALIZED (
 SELECT f.cloud_account_id,f.bucket_id,f.currency,f.allocation,sum(f.cost) AS cost,count(*) AS lines
 FROM storage_attributed_lines f JOIN sources a ON (f.organization_id,f.cloud_account_id)=(a.organization_id,a.id)
 WHERE f.date BETWEEN $2 AND $3 AND ($5 IS NULL OR f.cloud_account_id=$5)
 GROUP BY f.cloud_account_id,f.bucket_id,f.currency,f.allocation
), ledger AS (
 SELECT bucket_id,cloud_account_id,sum(cost) AS cost FROM period_buckets WHERE currency=$4 GROUP BY bucket_id,cloud_account_id
), bucket_rows AS (
 SELECT s.id,s.organization_id,s.ci_id,s.cloud_account_id,s.account_name,s.provider,s.region,s.name,s.cloud_resource_id,s.tags,s.last_seen,
        s.owners,s.services,s.name_teams,l.cost FROM selected s LEFT JOIN ledger l ON l.bucket_id=s.id
), filtered AS (
 SELECT b.* FROM bucket_rows b WHERE ($6::text='' OR strpos(lower(concat_ws(' ',b.name,b.cloud_resource_id,b.region,b.account_name)),lower($6))>0
 OR EXISTS(SELECT 1 FROM jsonb_array_elements(b.owners) x WHERE strpos(lower(concat_ws(' ',x->>'service_name',x->>'team_name',x->>'system_name')),lower($6))>0)
 OR EXISTS(SELECT 1 FROM jsonb_array_elements(b.name_teams) x WHERE strpos(lower(concat_ws(' ',x->>'team_name',x->>'catalog_name')),lower($6))>0))
 AND CASE $7::text WHEN 'unclaimed' THEN b.services=0 WHEN 'shared' THEN b.services>1 WHEN 'owned' THEN b.services=1 ELSE true END
 AND ($8::boolean=false OR b.cost IS NOT NULL)
 AND ($11::uuid IS NULL OR EXISTS(SELECT 1 FROM storage_bucket_owners o WHERE o.bucket_id=b.id AND (o.service_id=$11 OR o.deployment_id=$11)))
), entries AS (
 SELECT * FROM filtered ORDER BY cost DESC NULLS LAST,name,id LIMIT $9 OFFSET $10
), allocation AS (
 SELECT cloud_account_id,allocation AS kind,sum(cost) AS cost FROM period_buckets WHERE currency=$4 GROUP BY cloud_account_id,allocation
)
SELECT jsonb_build_object('buckets',COALESCE((SELECT jsonb_agg(to_jsonb(e) ORDER BY cost DESC NULLS LAST,name,id) FROM entries e),'[]'),
 'filtered_count',(SELECT count(*) FROM filtered),
 'bucket_count',(SELECT count(*) FROM selected),'unclaimed_count',(SELECT count(*) FROM selected WHERE services=0),
 'team_count',(SELECT count(*) FROM selected WHERE jsonb_array_length(name_teams)=1 OR EXISTS(SELECT FROM jsonb_array_elements(owners) o WHERE o->>'team_id' IS NOT NULL)),
 'billed_count',(SELECT count(*) FROM ledger WHERE bucket_id IS NOT NULL),
 'period_cost',(SELECT sum(cost) FROM allocation),
 'allocated_cost',(SELECT CASE WHEN count(*)>0 THEN COALESCE(sum(cost) FILTER(WHERE kind='allocated'),0) END FROM allocation),
 'unallocated_cost',(SELECT CASE WHEN count(*)>0 THEN COALESCE(sum(cost) FILTER(WHERE kind<>'allocated'),0) END FROM allocation),
 'excluded_currency_rows',(SELECT COALESCE(sum(lines),0) FROM period_buckets WHERE currency<>$4),
 'accounts',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',a.id,'name',a.name) ORDER BY a.name) FROM sources a WHERE
 (a.deleted_at IS NULL OR EXISTS(SELECT FROM period_buckets f WHERE f.cloud_account_id=a.id))),'[]'),
 'allocation',COALESCE((SELECT jsonb_agg(to_jsonb(item) ORDER BY item.account_name,item.kind) FROM
 (SELECT a.cloud_account_id,ca.name AS account_name,a.kind,sum(a.cost) AS cost FROM allocation a JOIN cloud_accounts ca ON ca.id=a.cloud_account_id GROUP BY a.cloud_account_id,ca.name,a.kind) item),'[]'))
