-- Retain payments in expenses for invoice reconciliation. The service cost
-- projection moves subscription payments and refunds to their service period.
CREATE VIEW service_cost_subscription_receipts AS
SELECT r.organization_id, r.cloud_account_id, r.cloud_resource_id,
       r.billing_period AS date, trim(r.currency) AS currency,
       CASE
           WHEN jsonb_typeof(item->'workspace_cost') = 'number'
               THEN (item->>'workspace_cost')::numeric
           WHEN item->>'original_currency' = trim(r.currency)
                AND jsonb_typeof(item->'original_amount') = 'number'
               THEN (item->>'original_amount')::numeric
       END AS cost
FROM raw_expenses r
CROSS JOIN LATERAL jsonb_array_elements(
    CASE WHEN jsonb_typeof(r.cloud_specific->'line_items') = 'array'
         THEN r.cloud_specific->'line_items' ELSE '[]'::jsonb END
) AS entries(item)
WHERE r.cloud_resource_id IS NOT NULL
  AND item->>'source' = 'ListConsumeSummary'
  AND (item->>'charge_type' IN ('订阅费用', 'Subscription')
       OR item->>'line_item_type' IN ('订阅预付费用', '订阅退订费用'));

CREATE VIEW service_cost_direct_lines AS
SELECT e.id AS expense_id, e.organization_id, e.cloud_account_id,
       e.cloud_resource_id, e.date, trim(e.currency) AS currency,
       e.cost - coalesce(r.cost, 0) AS cost
FROM expenses e
LEFT JOIN LATERAL (
    SELECT round(sum(s.cost), 6) AS cost, count(*) AS receipts,
           count(*) FILTER (WHERE s.cost IS NULL) AS unknown
    FROM service_cost_subscription_receipts s
    WHERE (s.organization_id, s.cloud_account_id, s.cloud_resource_id, s.date, s.currency) =
          (e.organization_id, e.cloud_account_id, e.cloud_resource_id, e.date, trim(e.currency))
) r ON true
WHERE r.receipts = 0 OR (r.unknown = 0 AND e.cost <> r.cost);
