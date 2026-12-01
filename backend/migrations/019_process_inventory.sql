-- Current expectations are a draft. Published snapshots are immutable, including older snapshots without processes.
ALTER TABLE service_templates ADD COLUMN process_definitions jsonb NOT NULL DEFAULT '[]' CHECK(jsonb_typeof(process_definitions)='array'),
  ADD COLUMN process_draft_version bigint NOT NULL DEFAULT 0;
CREATE TABLE cmdb_process_observers (
 organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE, ci_id uuid NOT NULL REFERENCES cis ON DELETE CASCADE,
 public_key bytea NOT NULL CHECK(octet_length(public_key)=32), revision bigint NOT NULL DEFAULT 1,
 enrolled_by uuid REFERENCES users ON DELETE SET NULL, enrolled_at timestamptz NOT NULL DEFAULT now(),
 PRIMARY KEY(organization_id,ci_id)
);
CREATE TABLE cmdb_process_observations (
 organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE, ci_id uuid NOT NULL REFERENCES cis ON DELETE CASCADE,
 report_id uuid NOT NULL, observed_at timestamptz NOT NULL, received_at timestamptz NOT NULL DEFAULT now(),
 key_fingerprint text NOT NULL, digest text NOT NULL, recorded_by uuid REFERENCES users ON DELETE SET NULL,
 complete boolean NOT NULL, listeners jsonb NOT NULL CHECK(jsonb_typeof(listeners)='array'), PRIMARY KEY(organization_id,ci_id,report_id)
);
CREATE INDEX idx_cmdb_process_observation_latest ON cmdb_process_observations(organization_id,ci_id,observed_at DESC,received_at DESC,report_id);
