-- Group the catalog by account before joining billing lines. Joining individual buckets
-- by account alone allows the planner to expand every daily bill once per bucket.
CREATE VIEW storage_bucket_lookup AS
SELECT organization_id,cloud_account_id,jsonb_object_agg(native_name,id) AS by_name
FROM (SELECT organization_id,cloud_account_id,native_name,min(id::text) AS id
      FROM storage_bucket_assets WHERE native_name IS NOT NULL
      GROUP BY organization_id,cloud_account_id,native_name HAVING count(*)=1) names
GROUP BY organization_id,cloud_account_id;

CREATE FUNCTION storage_is_bucket_service(service text) RETURNS boolean LANGUAGE sql IMMUTABLE STRICT AS $$
 SELECT lower(trim(service)) IN ('oss','s3','amazon s3','aws s3','aliyun oss','alibaba cloud oss','amazon simple storage service','object storage','对象存储','对象存储 oss')
$$;

-- Older or mixed-product receipts can carry bucket charges inside an otherwise unrelated
-- expense. Index this evidence so the reader only expands relevant item arrays.
CREATE FUNCTION storage_contains_bucket_charge(items jsonb) RETURNS boolean LANGUAGE sql IMMUTABLE STRICT AS $$
 SELECT EXISTS (SELECT FROM jsonb_array_elements(CASE WHEN jsonb_typeof(items)='array' THEN items ELSE '[]' END) doc
   WHERE COALESCE(doc->>'line_resource_type',doc->>'resource_type')='bucket' OR doc->>'source'='ListSplitSummary'
      OR storage_is_bucket_service(COALESCE(doc->>'line_service',doc->>'product_code',doc->>'service_name')))
$$;
CREATE INDEX idx_raw_storage_bucket_charges ON raw_expenses(id)
 WHERE storage_contains_bucket_charge(cloud_specific->'line_items');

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
LEFT JOIN storage_bucket_lookup buckets ON (buckets.organization_id,buckets.cloud_account_id)=(e.organization_id,e.cloud_account_id)
CROSS JOIN LATERAL (SELECT (buckets.by_name ->> storage_native_bucket_id(a.provider::text,
       CASE WHEN l.bill_source='ListSplitSummary' THEN l.billed_bucket_name ELSE e.cloud_resource_id END))::uuid AS id) match
WHERE (e.resource_type='bucket' OR storage_is_bucket_service(e.service_name)
    OR buckets.by_name ? storage_native_bucket_id(a.provider::text,e.cloud_resource_id)
    OR raw.id IN (SELECT id FROM raw_expenses WHERE storage_contains_bucket_charge(cloud_specific->'line_items'))
    OR raw.oss_bill_items IS NOT NULL)
  AND (COALESCE(l.resource_type,e.resource_type::text)='bucket'
   OR storage_is_bucket_service(COALESCE(l.service,e.service_name))
   OR (match.id IS NOT NULL AND COALESCE(l.resource_type,e.resource_type::text) IN ('storage','other')));
