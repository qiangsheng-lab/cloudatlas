-- Only complete, published CUR assemblies appear here. A failed import leaves the
-- previous report, original line items and daily expense projection intact.
CREATE TABLE aws_cur_reports (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    cloud_account_id uuid NOT NULL REFERENCES cloud_accounts ON DELETE CASCADE,
    period_start date NOT NULL,
    period_end date NOT NULL,
    assembly_id text NOT NULL,
    manifest_key text NOT NULL,
    manifest_etag text NOT NULL,
    manifest_modified_at timestamptz NOT NULL,
    imported_at timestamptz NOT NULL DEFAULT now(),
    shard_count integer NOT NULL CHECK (shard_count > 0),
    line_count bigint NOT NULL DEFAULT 0,
    covered_through date,
    manifest jsonb NOT NULL,
    PRIMARY KEY (cloud_account_id,period_start),
    UNIQUE(organization_id,cloud_account_id,period_start),
    CHECK (extract(day FROM period_start)=1 AND period_end=(period_start + interval '1 month')::date)
);
CREATE TABLE aws_cur_line_items (
    organization_id uuid NOT NULL,
    cloud_account_id uuid NOT NULL,
    period_start date NOT NULL,
    shard_key text NOT NULL,
    row_number integer NOT NULL,
    usage_start timestamptz NOT NULL,
    usage_end timestamptz,
    usage_date date NOT NULL,
    posting_date date NOT NULL,
    line_type text NOT NULL,
    currency text NOT NULL CHECK(currency ~ '^[A-Z]{3}$'),
    billed_cost numeric NOT NULL,
    resource_id text NOT NULL,
    resource_type text NOT NULL,
    service text NOT NULL,
    region text,
    tags jsonb NOT NULL,
    columns jsonb NOT NULL,
    PRIMARY KEY (cloud_account_id,period_start,shard_key,row_number),
    FOREIGN KEY (organization_id,cloud_account_id,period_start)
        REFERENCES aws_cur_reports(organization_id,cloud_account_id,period_start) ON DELETE CASCADE
);
CREATE INDEX idx_cur_lines_posting ON aws_cur_line_items(cloud_account_id,posting_date,resource_id);
CREATE VIEW aws_cur_invoice_totals AS
SELECT organization_id, cloud_account_id, period_start, columns->>'bill/InvoiceId' AS invoice_id,
       columns->>'bill/PayerAccountId' AS payer_account_id, currency,
       sum(billed_cost) AS billed_cost,
       coalesce(sum(billed_cost) FILTER (WHERE line_type IN ('Usage','DiscountedUsage','SavingsPlanCoveredUsage')),0) AS usage_cost,
       count(*) AS line_count
FROM aws_cur_line_items GROUP BY 1,2,3,4,5,6;

-- Last requested refresh for this billing month. Keep this independently of the
-- published snapshot so that even a missing first manifest has visible status.
CREATE TABLE aws_cur_import_attempts (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    cloud_account_id uuid NOT NULL REFERENCES cloud_accounts ON DELETE CASCADE,
    period_start date NOT NULL CHECK(extract(day FROM period_start)=1),
    job_id uuid NOT NULL,
    status text NOT NULL CHECK(status IN ('running','incomplete','published')),
    started_at timestamptz NOT NULL,
    finished_at timestamptz,
    error_message text,
    PRIMARY KEY (cloud_account_id,period_start)
);
