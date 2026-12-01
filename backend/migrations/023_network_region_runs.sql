-- A successful empty inventory is an observation. Keep it separately from per-LB details.
CREATE TABLE ci_network_region_runs (
    organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES cloud_accounts ON DELETE CASCADE,
    region text NOT NULL,
    run_id uuid NOT NULL,
    generation bigint NOT NULL,
    complete boolean NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT now(),
    checked_lbs integer NOT NULL CHECK (checked_lbs >= 0),
    complete_lbs integer NOT NULL CHECK (complete_lbs BETWEEN 0 AND checked_lbs),
    PRIMARY KEY (organization_id,account_id,region,run_id)
);
CREATE INDEX ci_network_region_latest ON ci_network_region_runs(organization_id,account_id,region,generation DESC);
CREATE INDEX ci_network_region_latest_complete ON ci_network_region_runs(organization_id,account_id,region,generation DESC) WHERE complete;
