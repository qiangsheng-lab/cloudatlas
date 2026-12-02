-- Business ownership is shared across resource types; native billing identifiers
-- remain scoped to the inventory resource's account.
CREATE VIEW resource_catalog_tokens AS
WITH labels AS (
    SELECT p.workspace_id,p.team_id,p.code,p.name AS catalog_name,'product'::text AS catalog_kind FROM workspace_products p
    UNION ALL
    SELECT a.workspace_id,p.team_id,a.code,a.name,'application' FROM workspace_applications a
    JOIN workspace_products p ON (p.workspace_id,p.id)=(a.workspace_id,a.product_id)
    UNION ALL
    SELECT s.workspace_id,s.team_id,s.code,s.name,'service' FROM workspace_catalog_services s WHERE s.team_id IS NOT NULL
)
SELECT DISTINCT l.workspace_id,l.team_id,l.catalog_kind,l.catalog_name,t.token
FROM labels l CROSS JOIN LATERAL (SELECT storage_catalog_name_token(l.code) AS code) n
CROSS JOIN LATERAL (SELECT regexp_match(l.catalog_name,'^(?:.*\[)?([一-龥]{2,32})(?:\]|/[^/]+)?$') AS chinese,
                           regexp_match(l.catalog_name,'(?:公司|企业)?官网[（(](中文|英文)[）)]') AS site_language) aliases
CROSS JOIN LATERAL (VALUES(n.code),(replace(n.code,'-','')),(aliases.chinese[1]),(aliases.site_language[1]||'官网')) t(token)
WHERE (length(t.token)>=3 OR (length(t.token)=2 AND l.catalog_kind IN ('product','application')))
 AND t.token NOT IN ('file','files','image','images','backup','test','tester','public',
    'prod','dev','ops','service','web','job','api','admin','app','main','old','data','storage','log','logs',
    'pre','private','pvt','sit','uat','cnfs','oss','database','redis','rds','mongodb','mysql','ecs','hk','jp','cn','us','uk','eu','de','hz','db',
    '中文','英文','系统','平台','服务','生产','测试','预发','数据库','对象存储')
UNION ALL
-- Corporate resource names can also carry the registered development department, e.g. DEV6.
SELECT t.workspace_id,t.id,'team',t.name,'dev'||CASE WHEN part.number[1] ~ '^[0-9]+$' THEN part.number[1]
    ELSE array_position(ARRAY['一','二','三','四','五','六','七','八','九','十'],part.number[1])::text END
FROM workspace_teams t CROSS JOIN LATERAL (SELECT regexp_match(t.name,'^IT[[:space:]]*开发[[:space:]]*(一|二|三|四|五|六|七|八|九|十|[1-9][0-9]?)[[:space:]]*部','i') AS number) part
WHERE part.number IS NOT NULL;

CREATE VIEW resource_name_teams AS
WITH hits AS (
    SELECT r.id AS resource_id,r.organization_id,r.cloud_account_id,t.team_id,t.token,t.catalog_kind,t.catalog_name,
        row_number() OVER (PARTITION BY r.id,t.team_id ORDER BY length(t.token) DESC,
           CASE t.catalog_kind WHEN 'product' THEN 0 WHEN 'application' THEN 1 ELSE 2 END,t.token,t.catalog_name) AS priority
    FROM resources r JOIN cloud_accounts a ON (a.organization_id,a.id)=(r.organization_id,r.cloud_account_id)
    JOIN workspace_organizations w ON w.organization_id=r.organization_id
    JOIN resource_catalog_tokens t ON t.workspace_id=w.workspace_id AND strpos(
      '-'||regexp_replace(lower(CASE WHEN r.resource_type='bucket' THEN storage_native_bucket_id(a.provider::text,r.cloud_resource_id)
           ELSE COALESCE(NULLIF(btrim(r.name),''),r.cloud_resource_id) END),'[^a-z0-9一-龥]+','-','g')||'-','-'||t.token||'-')>0
)
SELECT h.resource_id,h.organization_id,h.cloud_account_id,h.team_id,t.name AS team_name,h.token,h.catalog_kind,h.catalog_name
FROM hits h JOIN workspace_teams t ON t.id=h.team_id WHERE h.priority=1;

CREATE VIEW resource_service_owners AS
SELECT r.organization_id,r.id AS resource_id,COALESCE(cs.id,d.id) AS service_id,
       COALESCE(cs.name,d.display_name,d.name) AS service_name,cs.system_name,t.id AS team_id,t.name AS team_name,
       d.id AS deployment_id,COALESCE(d.display_name,d.name) AS deployment_name,COALESCE(m.is_default,false) AS is_default
FROM resources r JOIN cis c ON (c.id,c.organization_id,c.cloud_account_id,c.cloud_resource_id)=(r.ci_id,r.organization_id,r.cloud_account_id,r.cloud_resource_id) AND c.deleted_at IS NULL
JOIN service_cis sc ON sc.ci_id=c.id JOIN services d ON (d.id,d.organization_id)=(sc.service_id,r.organization_id) AND d.deleted_at IS NULL
LEFT JOIN workspace_organizations w ON w.organization_id=r.organization_id
LEFT JOIN workspace_service_deployments m ON (m.deployment_id,m.organization_id,m.workspace_id)=(d.id,r.organization_id,w.workspace_id)
LEFT JOIN workspace_catalog_services cs ON (cs.id,cs.workspace_id)=(m.catalog_service_id,w.workspace_id)
LEFT JOIN workspace_teams t ON (t.id,t.workspace_id)=(cs.team_id,cs.workspace_id)
WHERE w.workspace_id IS NULL OR cs.id IS NOT NULL;

CREATE OR REPLACE VIEW storage_bucket_name_teams AS
SELECT m.resource_id AS bucket_id,m.organization_id,m.cloud_account_id,m.team_id,m.team_name,m.token,m.catalog_kind,m.catalog_name
FROM storage_bucket_assets b JOIN resource_name_teams m ON m.resource_id=b.id;

CREATE OR REPLACE VIEW storage_bucket_owners AS
SELECT o.organization_id,o.resource_id AS bucket_id,o.service_id,o.service_name,o.system_name,o.team_id,o.team_name,
       o.deployment_id,o.deployment_name,o.is_default
FROM storage_bucket_assets b JOIN resource_service_owners o ON o.resource_id=b.id;

CREATE FUNCTION resource_attribution_teams(asset uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
 WITH owners AS (SELECT * FROM resource_service_owners WHERE resource_id=asset),
 matches AS (SELECT * FROM resource_name_teams WHERE resource_id=asset AND NOT EXISTS(SELECT FROM owners))
 SELECT jsonb_build_object('owners',COALESCE((SELECT jsonb_agg(to_jsonb(o)-'resource_id'-'organization_id'
     ORDER BY o.service_name,o.deployment_id) FROM owners o),'[]'),
     'name_teams',COALESCE((SELECT jsonb_agg(to_jsonb(m)-'resource_id'-'organization_id'-'cloud_account_id'
     ORDER BY m.team_name,m.team_id) FROM matches m),'[]'))
$$;

-- Direct charges use the stable instance identifier, including historical subscription
-- payments. OSS account-level charges can only enter through the reconciled bucket ledger.
CREATE FUNCTION resource_charge_days(assets uuid[], first_day date, last_day date)
RETURNS TABLE(resource_id uuid,bill_date date,currency text,cost numeric) LANGUAGE sql STABLE AS $$
 WITH picked AS MATERIALIZED (
    SELECT r.id,r.organization_id,r.cloud_account_id,r.cloud_resource_id,r.resource_type,a.provider,a.config->>'ram_account_id' AS owner_uid
    FROM resources r JOIN cloud_accounts a ON (a.organization_id,a.id)=(r.organization_id,r.cloud_account_id) WHERE r.id=ANY(assets)
 ), buckets AS MATERIALIZED (SELECT * FROM picked WHERE resource_type='bucket')
 SELECT r.id,e.date,trim(e.currency),e.cost FROM picked r JOIN expenses e
   ON (e.organization_id,e.cloud_account_id,e.cloud_resource_id)=(r.organization_id,r.cloud_account_id,r.cloud_resource_id)
 WHERE r.resource_type<>'bucket' AND e.date BETWEEN first_day AND last_day
   AND (r.resource_type<>'rds_instance' OR r.provider<>'alibaba' OR (lower(trim(e.service_name))='rds' AND NOT EXISTS (
       SELECT FROM raw_expenses receipt CROSS JOIN LATERAL jsonb_array_elements(
           CASE WHEN jsonb_typeof(receipt.cloud_specific->'line_items')='array' THEN receipt.cloud_specific->'line_items' ELSE '[]' END) item
        WHERE (receipt.cloud_account_id,receipt.organization_id,receipt.external_id,receipt.billing_period)=
              (e.cloud_account_id,e.organization_id,e.cloud_resource_id,e.date)
          AND item->>'resource_owner_account_id'<>r.owner_uid)))
 UNION ALL
 SELECT f.bucket_id,f.date,trim(f.currency),sum(f.cost) FROM storage_bill_lines f
 WHERE f.cloud_account_id IN (SELECT cloud_account_id FROM buckets) AND f.bucket_id IN (SELECT id FROM buckets)
   AND f.date BETWEEN first_day AND last_day GROUP BY f.bucket_id,f.date,f.currency
$$;

-- Accountless legacy findings are only resolved if both inventory and billing evidence
-- exclude other sources for that native ID. Never bind a regional meter to a resource.
CREATE VIEW recommendation_subjects AS
SELECT n.id AS recommendation_id,COALESCE(n.cloud_account_id,asset.cloud_account_id,receipt.account_id) AS account_id,asset.id AS resource_id
FROM recommendations n LEFT JOIN LATERAL (
    SELECT r.id,r.cloud_account_id FROM resources r WHERE r.organization_id=n.organization_id
      AND r.cloud_resource_id=n.cloud_resource_id AND (n.ci_id IS NULL OR n.ci_id=r.ci_id)
      AND (n.cloud_account_id=r.cloud_account_id OR (n.cloud_account_id IS NULL AND NOT EXISTS(
        SELECT FROM resources another WHERE another.organization_id=r.organization_id
          AND another.cloud_resource_id=r.cloud_resource_id AND another.cloud_account_id<>r.cloud_account_id)
        AND NOT EXISTS(SELECT FROM expenses other WHERE other.organization_id=r.organization_id
          AND other.cloud_resource_id=r.cloud_resource_id AND other.cloud_account_id<>r.cloud_account_id)))
      AND CASE WHEN n.rec_type IN ('abandoned_s3_bucket','s3_intelligent_tiering','s3_public_bucket') THEN r.resource_type='bucket'
               WHEN n.rec_type='rightsizing_rds' THEN r.resource_type='rds_instance' ELSE true END
) asset ON true
LEFT JOIN LATERAL (
    SELECT min(e.cloud_account_id::text)::uuid AS account_id FROM expenses e
    WHERE n.cloud_account_id IS NULL AND n.ci_id IS NULL AND asset.id IS NULL
      AND (e.organization_id,e.cloud_resource_id)=(n.organization_id,n.cloud_resource_id)
      AND NOT EXISTS(SELECT FROM resources r WHERE (r.organization_id,r.cloud_resource_id)=(n.organization_id,n.cloud_resource_id))
    HAVING count(DISTINCT e.cloud_account_id)=1
) receipt ON true;

-- These engines used to group by the payer's billing instance without an account
-- or inventory join. Refresh the generated findings atomically; retain operator decisions.
CREATE FUNCTION refresh_resource_cost_findings(target_org uuid) RETURNS bigint LANGUAGE plpgsql AS $$
DECLARE affected bigint;
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended('cloudatlas:cost-findings:'||target_org,0));
    WITH assets AS MATERIALIZED (
        SELECT r.id,r.organization_id,r.cloud_account_id,r.cloud_resource_id,r.resource_type,COALESCE(NULLIF(r.name,''),r.cloud_resource_id) AS name,
               COALESCE(o.settings->>'currency','USD') AS currency
        FROM resources r JOIN organizations o ON o.id=r.organization_id
        JOIN cloud_accounts a ON (a.organization_id,a.id)=(r.organization_id,r.cloud_account_id) AND a.deleted_at IS NULL
        WHERE r.organization_id=target_org AND r.active AND r.resource_type IN ('bucket','rds_instance')
    ), costs AS (
        SELECT a.id,sum(d.cost) AS month_cost,count(*) AS days,
               sum(d.cost) FILTER (WHERE d.bill_date BETWEEN CURRENT_DATE-7 AND CURRENT_DATE-1) AS week_cost,
               count(*) FILTER (WHERE d.bill_date BETWEEN CURRENT_DATE-7 AND CURRENT_DATE-1) AS week_days
        FROM resource_charge_days(ARRAY(SELECT id FROM assets),CURRENT_DATE-29,CURRENT_DATE) d
        JOIN assets a ON a.id=d.resource_id AND a.currency=d.currency GROUP BY a.id
    ), candidates AS MATERIALIZED (
        SELECT a.*,c.month_cost,CASE WHEN k.kind='abandoned_s3_bucket' THEN c.week_days ELSE c.days END AS bill_days,
            k.kind::recommendation_type AS kind,k.title,k.description,k.fraction
        FROM assets a JOIN costs c USING(id) CROSS JOIN LATERAL (VALUES
            ('abandoned_s3_bucket','Low-spend object storage bucket','Review requests and retention before changing this bucket.',1.0,
             a.resource_type='bucket' AND c.week_days=7 AND c.week_cost>0 AND c.week_cost/7<0.10),
            ('s3_intelligent_tiering','Review object storage tiering','Review access and storage classes for this bucket.',0.25,
             a.resource_type='bucket' AND c.days>=14 AND c.month_cost/c.days>5),
            ('rightsizing_rds','Review RDS sizing','Review CPU and memory usage alongside the observed bill.',0.25,
             a.resource_type='rds_instance' AND c.days>=14 AND c.month_cost>50)
        ) k(kind,title,description,fraction,eligible) WHERE k.eligible AND c.month_cost>0
    ), retired AS (
        UPDATE recommendations n SET status='obsolete',updated_at=now(),
            details=COALESCE(n.details,'{}')||'{"obsolete_reason":"no_current_scoped_cost_evidence"}'::jsonb
        WHERE n.organization_id=target_org AND n.status='active'
          AND n.rec_type IN ('rightsizing_rds','abandoned_s3_bucket','s3_intelligent_tiering')
          AND NOT EXISTS(SELECT FROM candidates c WHERE (c.kind,c.cloud_account_id,c.cloud_resource_id)=(n.rec_type,n.cloud_account_id,n.cloud_resource_id))
        RETURNING id
    )
    INSERT INTO recommendations(organization_id,cloud_account_id,cloud_resource_id,rec_type,status,title,description,
        current_monthly_cost,potential_savings,savings_percent,details)
    SELECT target_org,c.cloud_account_id,c.cloud_resource_id,c.kind,'active',c.title||': '||c.name,c.description,
        c.month_cost,c.month_cost*c.fraction,100*c.fraction,
        jsonb_build_object('resource_name',c.name,'resource_type',c.resource_type,'resource_uuid',c.id,'bill_days',c.bill_days,
            'billing_evidence',CASE WHEN c.resource_type='bucket' THEN 'bucket' ELSE 'native_id' END,'currency',c.currency)
    FROM candidates c WHERE NOT EXISTS (
        SELECT FROM recommendations n WHERE n.organization_id=target_org AND (n.rec_type,n.cloud_resource_id)=(c.kind,c.cloud_resource_id)
          AND (n.status IN ('dismissed','applied') OR (n.status='active' AND n.ci_id IS NOT NULL))
          AND (n.cloud_account_id=c.cloud_account_id OR (n.cloud_account_id IS NULL AND EXISTS(
              SELECT FROM recommendation_subjects s WHERE s.recommendation_id=n.id AND s.resource_id=c.id))))
    ON CONFLICT (organization_id,rec_type,(COALESCE(cloud_resource_id,'')),(COALESCE(cloud_account_id::text,'')),(COALESCE(ci_id::text,'')))
      WHERE status='active'
      DO UPDATE SET title=EXCLUDED.title,description=EXCLUDED.description,current_monthly_cost=EXCLUDED.current_monthly_cost,
          potential_savings=EXCLUDED.potential_savings,savings_percent=EXCLUDED.savings_percent,
          details=COALESCE(recommendations.details,'{}')||EXCLUDED.details,updated_at=now();
    GET DIAGNOSTICS affected=ROW_COUNT;
    RETURN affected;
END $$;

-- Correct the normalized type only. The original provider receipt and the amount are retained.
CREATE FUNCTION aliyun_distinct_database_type(product text) RETURNS resource_type LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE product WHEN 'kvstore' THEN 'redis_instance' WHEN 'redis' THEN 'redis_instance'
              WHEN 'mongodb' THEN 'mongodb_instance' WHEN 'dds' THEN 'mongodb_instance'
              WHEN 'oceanbase' THEN 'other' WHEN 'selectdb' THEN 'other' WHEN 'polardb' THEN 'other' END::resource_type
$$;
UPDATE raw_expenses e SET resource_type=aliyun_distinct_database_type(e.service_name)
FROM cloud_accounts a WHERE (e.organization_id,e.cloud_account_id)=(a.organization_id,a.id) AND a.provider='alibaba'
    AND e.resource_type='rds_instance' AND aliyun_distinct_database_type(e.service_name) IS NOT NULL;
UPDATE expenses e SET resource_type=aliyun_distinct_database_type(e.service_name)
FROM cloud_accounts a WHERE (e.organization_id,e.cloud_account_id)=(a.organization_id,a.id) AND a.provider='alibaba'
    AND e.resource_type='rds_instance' AND aliyun_distinct_database_type(e.service_name) IS NOT NULL;
