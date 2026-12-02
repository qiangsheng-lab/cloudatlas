-- Alibaba's consumption ledger is by billing instance (often "region;storage-class").
-- Keep the provider's bucket breakdown separately. Never add its amounts to expenses.
ALTER TABLE raw_expenses
    ADD COLUMN oss_split_items jsonb,
    ADD COLUMN oss_bill_items jsonb;

-- SplitItemId is normally the bucket name. Some exports provide only SplitItemName.
-- If two DNS-valid names conflict, neither is evidence for that charge.
CREATE FUNCTION storage_oss_split_bucket(id text, name text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    WITH names AS (SELECT CASE WHEN id ~ '^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$' AND id NOT IN ('unsplit-item','unknown-item') THEN id END AS a,
                          CASE WHEN name ~ '^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$' AND name NOT IN ('unsplit-item','unknown-item') THEN name END AS b)
    SELECT CASE WHEN a IS NULL OR b IS NULL OR a=b THEN COALESCE(a,b) END FROM names
$$;

-- A single signed billing-item group may have multiple original rows. Only substitute
-- amounts covered by this group's consumption evidence. Other owners, pending days,
-- adjustments and account-only charges remain visible in the ledger remainder.
CREATE FUNCTION storage_oss_project_items(original jsonb, splits jsonb, unit text, ledger_total numeric)
RETURNS jsonb LANGUAGE sql IMMUTABLE STRICT AS $$
WITH original_rows AS MATERIALIZED (
    SELECT doc,ord,
           CASE WHEN doc->>'source'='ListConsumeSummary' AND doc->>'line_service'='oss'
                THEN NULLIF(doc->>'billing_item_code','') END AS code,
           doc->>'original_currency' AS ccy,
           CASE WHEN doc->>'require_amount' ~ '^-?[0-9]+([.][0-9]+)?$'
                THEN (doc->>'require_amount')::numeric END AS amount,
           CASE WHEN jsonb_typeof(doc->'workspace_cost')='number'
                THEN round((doc->>'workspace_cost')::numeric,6) END AS cost
    FROM jsonb_array_elements(original) WITH ORDINALITY v(doc,ord)
), originals AS (
    SELECT code,ccy,sign(amount) AS direction,sum(amount) AS amount,sum(cost) AS cost,min(ord) AS ord
    FROM original_rows WHERE code IS NOT NULL AND amount<>0 GROUP BY 1,2,3
), parts AS MATERIALIZED (
    SELECT s.item_code AS code,s.currency AS ccy,sign(s.amount) AS direction,
           storage_oss_split_bucket(s.bucket_id,s.bucket_name) AS bucket_name,sum(s.amount) AS amount,min(s.item_name) AS item
    FROM jsonb_to_recordset(splits) s(item_code text,currency text,amount numeric,bucket_id text,bucket_name text,item_name text)
    GROUP BY 1,2,3,4
), totals AS (
    SELECT code,ccy,direction,sum(amount) AS amount FROM parts WHERE direction<>0 GROUP BY 1,2,3
), eligible AS MATERIALIZED (
    SELECT o.*, t.amount AS covered, abs(o.amount-t.amount)<=0.000001 AS complete
    FROM originals o JOIN totals t USING(code,ccy,direction)
    WHERE abs(t.amount)<=abs(o.amount)+0.000001
), converted AS (
    SELECT p.*,g.ord,g.complete,g.cost AS group_cost,
           round(CASE WHEN g.ccy=unit THEN p.amount ELSE p.amount*g.cost/g.amount END,6) AS cost
    FROM parts p JOIN eligible g USING(code,ccy,direction)
), balanced AS (
    SELECT c.*,sum(cost) OVER grp AS converted_total,
           row_number() OVER (PARTITION BY code,ccy,direction ORDER BY abs(amount) DESC,bucket_name) AS position
    FROM converted c WINDOW grp AS (PARTITION BY code,ccy,direction)
), new_lines AS (
    SELECT ord,code,ccy,amount,bucket_name,item,'ListSplitSummary'::text AS source,
           cost+CASE WHEN complete AND position=1 THEN group_cost-converted_total ELSE 0 END AS cost
    FROM balanced
    UNION ALL
    SELECT g.ord,g.code,g.ccy,g.amount-g.covered,NULL,o.doc->>'billing_item','ListConsumeSummary',g.cost-b.converted_total
    FROM eligible g JOIN balanced b USING(code,ccy,direction) JOIN original_rows o ON o.ord=g.ord
    WHERE NOT g.complete AND b.position=1
    UNION ALL
    SELECT 0,p.code,p.ccy,0,p.bucket_name,p.item,'ListSplitSummary',0 FROM parts p WHERE p.direction=0
), combined AS (
    SELECT ord,doc,cost FROM original_rows o WHERE NOT EXISTS (
        SELECT FROM eligible g WHERE (g.code,g.ccy,g.direction)=(o.code,o.ccy,sign(o.amount)))
      AND NOT (o.amount IS NOT DISTINCT FROM 0::numeric AND o.code IS NOT NULL AND EXISTS(
        SELECT FROM parts p WHERE (p.code,p.ccy,p.direction)=(o.code,o.ccy,0)))
    UNION ALL
    SELECT ord,jsonb_build_object('source',source,
           'line_service','oss','line_resource_type','bucket','billing_item_code',code,'billing_item',item,
           'original_currency',ccy,'original_amount',amount,'billed_bucket_name',bucket_name),cost FROM new_lines
), numbered AS (
    SELECT *,row_number() OVER(ORDER BY abs(cost) DESC,ord,doc::text) AS position,sum(cost) OVER() AS total FROM combined
)
SELECT CASE WHEN (SELECT count(*)=count(cost) AND abs(sum(cost)-ledger_total)<=0.000001*count(*) FROM original_rows)
        AND EXISTS(SELECT FROM new_lines WHERE bucket_name IS NOT NULL)
    THEN (SELECT jsonb_agg(doc||jsonb_build_object('workspace_cost',cost+CASE WHEN position=1 THEN ledger_total-total ELSE 0 END)
                 ORDER BY ord,doc->>'billing_item_code',doc->>'billed_bucket_name',position) FROM numbered)
    END
$$;

CREATE FUNCTION storage_refresh_oss_bill_items() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.oss_bill_items := CASE WHEN jsonb_typeof(NEW.cloud_specific->'line_items')='array'
        THEN storage_oss_project_items(NEW.cloud_specific->'line_items',NEW.oss_split_items,trim(NEW.currency),NEW.cost) END;
    RETURN NEW;
END $$;
CREATE TRIGGER refresh_oss_bill_items BEFORE INSERT OR UPDATE OF cloud_specific,currency,cost,oss_split_items
    ON raw_expenses FOR EACH ROW WHEN (NEW.oss_split_items IS NOT NULL OR NEW.oss_bill_items IS NOT NULL)
    EXECUTE FUNCTION storage_refresh_oss_bill_items();

-- One fully paginated account/day is the unit of replacement, also for an empty day.
CREATE FUNCTION storage_apply_oss_split_day(org uuid,account uuid,bill_day date,owner_uid text,items jsonb)
RETURNS bigint LANGUAGE plpgsql AS $$
DECLARE changed bigint;
BEGIN
    IF owner_uid IS NULL OR owner_uid !~ '^[0-9]+$' OR NOT EXISTS (
        SELECT FROM cloud_accounts a WHERE (a.organization_id,a.id)=(org,account) AND a.provider='alibaba'
          AND a.deleted_at IS NULL AND COALESCE(NULLIF(a.config->>'ram_account_id',''),owner_uid)=owner_uid)
    THEN RAISE EXCEPTION 'Invalid storage billing source' USING ERRCODE='22023'; END IF;
    IF jsonb_typeof(items) IS DISTINCT FROM 'array' OR EXISTS (
        SELECT FROM jsonb_array_elements(items) row WHERE row->>'owner' IS DISTINCT FROM owner_uid
        OR row->>'day' IS DISTINCT FROM bill_day::text OR row->>'account_id' IS DISTINCT FROM account::text
        OR NULLIF(row->>'instance_id','') IS NULL OR NULLIF(row->>'item_code','') IS NULL
        OR COALESCE(row->>'amount','') !~ '^-?[0-9]+([.][0-9]+)?$' OR COALESCE(row->>'currency','') !~ '^[A-Z]{3}$')
    THEN RAISE EXCEPTION 'Invalid storage split bill day or owner' USING ERRCODE='22023'; END IF;
    PERFORM pg_advisory_xact_lock(hashtextextended('cloudatlas:asset-cost:'||account,0));
    WITH batches AS MATERIALIZED (
        SELECT row->>'instance_id' AS instance,
          jsonb_agg(row ORDER BY row->>'hash',row::text) AS parts FROM jsonb_array_elements(items) row
        GROUP BY 1
    ), changes AS (
        SELECT r.id,b.parts FROM raw_expenses r LEFT JOIN batches b ON b.instance=r.cloud_resource_id
        WHERE (r.organization_id,r.cloud_account_id,r.billing_period)=(org,account,bill_day)
          AND r.external_id=r.cloud_resource_id
          AND (r.oss_split_items IS NOT NULL OR (b.parts IS NOT NULL AND (r.resource_type='bucket' OR r.service_name='oss')))
          AND r.oss_split_items IS DISTINCT FROM b.parts
    )
    UPDATE raw_expenses r SET oss_split_items=c.parts FROM changes c WHERE r.id=c.id;
    GET DIAGNOSTICS changed=ROW_COUNT;
    RETURN changed;
END $$;

-- Native bucket identifiers are exact within one organization and cloud account.
CREATE OR REPLACE FUNCTION storage_native_bucket_id(provider text, identifier text) RETURNS text
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE WHEN provider='aws' AND identifier ~ '^(arn:(aws|aws-cn|aws-us-gov):s3:::|s3:)'
                THEN split_part(regexp_replace(identifier,'^(arn:(aws|aws-cn|aws-us-gov):s3:::|s3:(//)?)',''), '/',1)
                WHEN provider='alibaba' AND identifier LIKE 'oss://%' THEN split_part(substr(identifier,7),'/',1)
                ELSE identifier END
$$;

CREATE OR REPLACE VIEW storage_bill_lines AS
SELECT e.organization_id,e.cloud_account_id,a.name AS account_name,e.id AS expense_id,
       e.cloud_resource_id,e.date,e.currency,match.id AS bucket_id,
       COALESCE(l.cost,e.cost) AS cost,storage_charge_category(COALESCE(l.item,raw.usage_type,raw.operation)) AS category,
       COALESCE(l.service,e.service_name) AS service,raw.id AS raw_id,raw.imported_at,
       l.original_cost,l.original_currency,l.item,l.seq,
       l.billed_bucket_name,l.bill_source
FROM expenses e JOIN cloud_accounts a ON a.id=e.cloud_account_id AND a.organization_id=e.organization_id
LEFT JOIN raw_expenses raw ON raw.organization_id=e.organization_id AND raw.cloud_account_id=e.cloud_account_id
 AND raw.external_id=e.cloud_resource_id AND raw.billing_period=e.date AND raw.currency=e.currency AND raw.cost=e.cost
LEFT JOIN LATERAL (
 SELECT (CASE WHEN seq=n THEN e.cost - COALESCE(sum(amount) OVER (ORDER BY seq ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING),0)
         ELSE amount END) AS cost, COALESCE(doc->>'line_service',doc->>'product_code',doc->>'service_name') AS service,
         COALESCE(doc->>'line_resource_type',doc->>'resource_type') AS resource_type,
         COALESCE(doc->>'original_amount',doc->>'pretax_amount',doc->>'cost_usd') AS original_cost,
         COALESCE(doc->>'original_currency',doc->>'currency') AS original_currency,
         COALESCE(doc->>'billing_item',doc->>'usage_type',doc->>'operation') AS item,seq,doc->>'billed_bucket_name' AS billed_bucket_name,doc->>'source' AS bill_source
 FROM (SELECT parts.*,count(*) OVER () AS n,count(amount) OVER () AS usable,sum(amount) OVER () AS net
       FROM (SELECT doc,seq,CASE
           WHEN jsonb_typeof(doc->'workspace_cost')='number' THEN round((doc->>'workspace_cost')::numeric,6)
           WHEN doc->>'currency'=trim(e.currency) AND jsonb_typeof(COALESCE(doc->'pretax_amount',doc->'cost_usd'))='number'
             THEN round(COALESCE(doc->>'pretax_amount',doc->>'cost_usd')::numeric,6)
         END AS amount
         FROM jsonb_array_elements(COALESCE(raw.oss_bill_items, CASE WHEN jsonb_typeof(raw.cloud_specific->'line_items')='array' THEN raw.cloud_specific->'line_items' ELSE '[]' END)) WITH ORDINALITY lines(doc,seq)) parts) v
 WHERE usable=n AND abs(net-e.cost)<=0.000001*n
) l ON true
LEFT JOIN (
 SELECT organization_id, cloud_account_id, native_name, min(id::text)::uuid AS id
 FROM storage_bucket_assets GROUP BY organization_id,cloud_account_id,native_name HAVING count(*)=1
) match ON (match.organization_id,match.cloud_account_id)=(e.organization_id,e.cloud_account_id)
 AND match.native_name=storage_native_bucket_id(a.provider::text,CASE WHEN l.bill_source='ListSplitSummary' THEN l.billed_bucket_name ELSE e.cloud_resource_id END)
WHERE COALESCE(l.resource_type,e.resource_type::text)='bucket'
   OR lower(trim(COALESCE(l.service,e.service_name,''))) IN ('oss','s3','amazon s3','aws s3','aliyun oss','alibaba cloud oss','amazon simple storage service','object storage','对象存储','对象存储 oss')
   OR (match.id IS NOT NULL AND COALESCE(l.resource_type,e.resource_type::text) IN ('storage','other'));

CREATE OR REPLACE VIEW storage_attributed_lines AS
SELECT f.organization_id,f.cloud_account_id,f.account_name,f.expense_id,f.cloud_resource_id,f.date,f.currency,f.bucket_id,f.cost,f.category,f.service,f.raw_id,f.imported_at,f.original_cost,f.original_currency,f.item,f.seq,CASE WHEN f.bucket_id IS NULL THEN 'unmatched' WHEN own.n=0 THEN 'unclaimed'
       WHEN own.n=1 OR rule.weights IS NOT NULL AND rule.weights ?& own.ids AND
         (SELECT count(*) FROM jsonb_object_keys(rule.weights))=own.n THEN 'allocated' ELSE 'shared' END AS allocation,
 CASE WHEN own.n=1 THEN jsonb_build_object(own.ids[1],10000)
      WHEN rule.weights ?& own.ids AND (SELECT count(*) FROM jsonb_object_keys(rule.weights))=own.n THEN rule.weights END AS weights, f.billed_bucket_name,f.bill_source
FROM storage_bill_lines f
CROSS JOIN LATERAL (SELECT count(DISTINCT o.service_id) AS n,array_agg(DISTINCT o.service_id::text) AS ids
                    FROM storage_bucket_owners o WHERE o.bucket_id=f.bucket_id) own
LEFT JOIN LATERAL (SELECT r.weights FROM storage_allocation_rules r WHERE r.bucket_id=f.bucket_id AND r.effective_from<=f.date
                   ORDER BY r.effective_from DESC LIMIT 1) rule ON own.n>1;

-- Catalog hints are separate from explicit deployment ownership and chargeback.
CREATE FUNCTION storage_catalog_name_token(value text) RETURNS text LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT trim(both '-' FROM regexp_replace(lower(regexp_replace(value,'[（(【\[].*$','')),'[^a-z0-9]+','-','g'))
$$;

CREATE VIEW storage_bucket_name_teams AS
WITH labels AS (
    SELECT p.workspace_id,p.team_id,p.code,p.name AS catalog_name,'product'::text AS catalog_kind FROM workspace_products p
    UNION ALL
    SELECT a.workspace_id,p.team_id,a.code,a.name,'application' FROM workspace_applications a
    JOIN workspace_products p ON (p.workspace_id,p.id)=(a.workspace_id,a.product_id)
    UNION ALL
    SELECT s.workspace_id,s.team_id,s.code,s.name,'service' FROM workspace_catalog_services s WHERE s.team_id IS NOT NULL
), tokens AS (
    SELECT DISTINCT l.workspace_id,l.team_id,l.catalog_kind,l.catalog_name,t.token FROM labels l
    CROSS JOIN LATERAL (SELECT storage_catalog_name_token(l.code) AS code) n
    CROSS JOIN LATERAL (VALUES(n.code),(replace(n.code,'-',''))) t(token)
    WHERE length(t.token)>=3 AND t.token NOT IN ('file','files','image','images','backup','test','tester','public',
       'prod','dev','ops','service','web','job','api','admin','app','main','old','data','storage','log','logs',
       'pre','private','pvt','sit','uat','cnfs','oss','database')
), hits AS (
    SELECT b.id AS bucket_id,b.organization_id,b.cloud_account_id,t.team_id,t.token,t.catalog_kind,t.catalog_name,
           row_number() OVER (PARTITION BY b.id,t.team_id ORDER BY length(t.token) DESC,
             CASE t.catalog_kind WHEN 'product' THEN 0 WHEN 'application' THEN 1 ELSE 2 END,t.token,t.catalog_name) AS priority
    FROM storage_bucket_assets b JOIN workspace_organizations w ON w.organization_id=b.organization_id
    JOIN tokens t ON t.workspace_id=w.workspace_id
      AND strpos('-'||regexp_replace(lower(b.native_name),'[^a-z0-9]+','-','g')||'-','-'||t.token||'-')>0
)
SELECT h.bucket_id,h.organization_id,h.cloud_account_id,h.team_id,t.name AS team_name,h.token,h.catalog_kind,h.catalog_name
FROM hits h JOIN workspace_teams t ON t.id=h.team_id WHERE h.priority=1;
