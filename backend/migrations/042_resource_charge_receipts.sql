-- Look up only receipts that can identify a requested bucket before expanding its bill.
-- Most older OSS consumption rows have only a regional meter. Scanning every expense
-- in the account for each inventory page costs seconds and adds no bucket evidence.
CREATE INDEX idx_raw_resource_bucket_receipts ON raw_expenses(cloud_account_id,billing_period,external_id)
 WHERE oss_bill_items IS NOT NULL OR cloud_specific @? '$.line_items[*] ? (@.source == "ListSplitSummary")';
CREATE INDEX idx_expenses_bucket_uri ON expenses(cloud_account_id,date)
 WHERE cloud_resource_id LIKE 'oss://%' OR cloud_resource_id LIKE 's3:%' OR cloud_resource_id LIKE 'arn:%:s3:::%';

CREATE OR REPLACE FUNCTION resource_charge_days(assets uuid[], first_day date, last_day date)
RETURNS TABLE(resource_id uuid,bill_date date,currency text,cost numeric) LANGUAGE sql STABLE AS $$
 WITH picked AS MATERIALIZED (
    SELECT r.id,r.organization_id,r.cloud_account_id,r.cloud_resource_id,r.resource_type,a.provider,a.config->>'ram_account_id' AS owner_uid
    FROM resources r JOIN cloud_accounts a ON (a.organization_id,a.id)=(r.organization_id,r.cloud_account_id) WHERE r.id=ANY(assets)
 ), buckets AS MATERIALIZED (
    SELECT p.*, storage_native_bucket_id(p.provider::text,p.cloud_resource_id) AS native_name FROM picked p WHERE p.resource_type='bucket'
 ), receipts AS MATERIALIZED (
    SELECT e.id FROM buckets b JOIN expenses e ON (e.organization_id,e.cloud_account_id,e.cloud_resource_id)=(b.organization_id,b.cloud_account_id,b.native_name)
      WHERE e.date BETWEEN first_day AND last_day
    UNION
    SELECT e.id FROM expenses e JOIN buckets b ON (e.organization_id,e.cloud_account_id)=(b.organization_id,b.cloud_account_id)
      AND storage_native_bucket_id(b.provider::text,e.cloud_resource_id)=b.native_name
      WHERE e.date BETWEEN first_day AND last_day AND (e.cloud_resource_id LIKE 'oss://%' OR e.cloud_resource_id LIKE 's3:%' OR e.cloud_resource_id LIKE 'arn:%:s3:::%')
    UNION
    SELECT e.id FROM raw_expenses raw JOIN expenses e ON (e.organization_id,e.cloud_account_id,e.cloud_resource_id,e.date)=(raw.organization_id,raw.cloud_account_id,raw.external_id,raw.billing_period)
      WHERE raw.cloud_account_id IN (SELECT cloud_account_id FROM buckets) AND raw.billing_period BETWEEN first_day AND last_day
        AND (raw.oss_bill_items IS NOT NULL OR raw.cloud_specific @? '$.line_items[*] ? (@.source == "ListSplitSummary")')
 )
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
 SELECT f.bucket_id,f.date,trim(f.currency),sum(f.cost)
 FROM receipts e CROSS JOIN LATERAL (
    SELECT f.bucket_id,f.date,f.currency,f.cost FROM storage_bill_lines f WHERE f.expense_id=e.id OFFSET 0
 ) f JOIN buckets b ON b.id=f.bucket_id
 GROUP BY f.bucket_id,f.date,f.currency
$$;
