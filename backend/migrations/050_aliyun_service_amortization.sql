-- Recognized subscription costs are kept apart from the cash expense ledger.
CREATE TABLE aliyun_subscription_monthly_costs (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  cloud_account_id uuid NOT NULL REFERENCES cloud_accounts(id) ON DELETE CASCADE,
  cloud_resource_id text NOT NULL CHECK (cloud_resource_id <> ''),
  currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
  month date NOT NULL CHECK (extract(day from month) = 1),
  consume_month date NOT NULL CHECK (extract(day from consume_month) = 1),
  cost numeric NOT NULL,
  cash_amount numeric NOT NULL,
  updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (cloud_account_id,cloud_resource_id,currency,month,consume_month)
);

CREATE INDEX idx_aliyun_subscription_monthly_costs_scope
  ON aliyun_subscription_monthly_costs (organization_id,cloud_account_id,month);

CREATE TABLE aliyun_subscription_orders (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  cloud_account_id uuid NOT NULL REFERENCES cloud_accounts(id) ON DELETE CASCADE,
  cloud_resource_id text NOT NULL CHECK (cloud_resource_id <> ''),
  currency text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
  payment_date date NOT NULL,
  service_start timestamptz NOT NULL,
  service_end timestamptz NOT NULL,
  cost numeric NOT NULL CHECK (cost > 0),
  order_id text NOT NULL CHECK (order_id <> ''),
  sub_order_id text NOT NULL CHECK (sub_order_id <> ''),
  updated_at timestamptz NOT NULL DEFAULT now(),
  CHECK (service_end > service_start),
  UNIQUE (cloud_account_id,order_id,sub_order_id)
);

CREATE INDEX idx_aliyun_subscription_orders_scope
  ON aliyun_subscription_orders (organization_id,cloud_account_id,cloud_resource_id,currency);

-- An order only replaces a cash charge while the same-account receipt still
-- proves its full amount. Changes and refunds require the official cost report.
CREATE VIEW service_cost_confirmed_subscription_orders AS
SELECT o.*
FROM aliyun_subscription_orders o
JOIN cloud_accounts a ON (a.organization_id,a.id)=(o.organization_id,o.cloud_account_id)
WHERE a.provider = 'alibaba'
  AND a.deleted_at IS NULL
  AND o.cost = (
      SELECT sum((item->>'original_amount')::numeric)
      FROM raw_expenses raw
      CROSS JOIN LATERAL jsonb_array_elements(
        CASE WHEN jsonb_typeof(raw.cloud_specific->'line_items')='array'
          THEN raw.cloud_specific->'line_items' ELSE '[]'::jsonb END
      ) AS li(item)
      WHERE (raw.organization_id,raw.cloud_account_id,raw.billing_period,trim(raw.currency),raw.cloud_resource_id)
              =(o.organization_id,o.cloud_account_id,o.payment_date,o.currency,o.cloud_resource_id)
        AND item->>'source'='ListConsumeSummary'
        AND item->>'line_item_type'='订阅预付费用'
        AND item->>'original_currency'=o.currency
        AND item->>'original_amount' ~ '^[+-]?[0-9]+([.][0-9]+)?$'
  )
  AND NOT EXISTS (
      SELECT FROM raw_expenses raw
      WHERE (raw.organization_id,raw.cloud_account_id,trim(raw.currency),raw.cloud_resource_id)
              =(o.organization_id,o.cloud_account_id,o.currency,o.cloud_resource_id)
        AND raw.billing_period BETWEEN o.payment_date AND (o.service_end AT TIME ZONE 'Asia/Shanghai')::date
        AND raw.cloud_specific @? '$.line_items[*] ? (@.line_item_type == "订阅退订费用")'
  )
  AND NOT EXISTS (
      SELECT FROM aliyun_subscription_orders other
      WHERE (other.organization_id,other.cloud_account_id,other.cloud_resource_id,other.currency)
              =(o.organization_id,o.cloud_account_id,o.cloud_resource_id,o.currency)
        AND other.id <> o.id
        AND (other.payment_date=o.payment_date
             OR tstzrange(other.service_start,other.service_end,'[)') && tstzrange(o.service_start,o.service_end,'[)'))
  );

-- Monthly provider amounts are weighted by calendar day for sliding date ranges.
-- Order fallback uses the actual service interval down to the second.
CREATE VIEW service_cost_amortized_lines AS
SELECT m.id::text || ':' || days.day::date AS id,m.organization_id,m.cloud_account_id,m.cloud_resource_id,
       days.day::date AS date,m.currency,
       m.cost / ((m.month + interval '1 month')::date - m.month) AS cost,
       'aliyun_monthly_amortization'::text AS source
FROM aliyun_subscription_monthly_costs m
CROSS JOIN LATERAL generate_series(
  m.month::timestamp,
  least(m.month + interval '1 month - 1 day', (now() AT TIME ZONE 'Asia/Shanghai')::date::timestamp),
  interval '1 day'
) AS days(day)
UNION ALL
SELECT o.id::text || ':' || days.day::date AS id,o.organization_id,o.cloud_account_id,o.cloud_resource_id,
       days.day::date AS date,o.currency,
       o.cost * extract(epoch FROM
         least(o.service_end,(days.day + interval '1 day') AT TIME ZONE 'Asia/Shanghai')
         - greatest(o.service_start,days.day AT TIME ZONE 'Asia/Shanghai')
       ) / extract(epoch FROM o.service_end - o.service_start) AS cost,
       'aliyun_order_service_period'::text AS source
FROM service_cost_confirmed_subscription_orders o
CROSS JOIN LATERAL generate_series(
  date_trunc('day',o.service_start AT TIME ZONE 'Asia/Shanghai'),
  least(date_trunc('day',o.service_end AT TIME ZONE 'Asia/Shanghai'), (now() AT TIME ZONE 'Asia/Shanghai')::date::timestamp),
  interval '1 day'
) AS days(day)
WHERE days.day AT TIME ZONE 'Asia/Shanghai' < o.service_end
  AND NOT EXISTS (
    SELECT FROM aliyun_subscription_monthly_costs m
    WHERE (m.organization_id,m.cloud_account_id,m.cloud_resource_id,m.currency)
        =(o.organization_id,o.cloud_account_id,o.cloud_resource_id,o.currency)
      AND m.month=date_trunc('month',days.day)::date
  );
