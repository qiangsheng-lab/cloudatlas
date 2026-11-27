-- A policy belongs to the environment that evaluates its assets; custom roles remain intact.
CREATE TABLE cmdb_ownership_policies (
    organization_id uuid NOT NULL REFERENCES organizations(id),
    ci_type_id uuid NOT NULL REFERENCES ci_types(id),
    mode text NOT NULL CHECK (mode IN ('direct','inherit','exempt')),
    roles text[] NOT NULL DEFAULT '{}',
    ancestor_kinds text[] NOT NULL DEFAULT '{}',
    PRIMARY KEY(organization_id,ci_type_id),
    CHECK ((mode = 'inherit' AND cardinality(ancestor_kinds) BETWEEN 1 AND 4) OR (mode <> 'inherit' AND cardinality(ancestor_kinds) = 0))
);
-- Persist the exact preview and per-item results so interrupted submissions can resume safely.
CREATE TABLE cmdb_ownership_operations (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations(id),
    user_id uuid NOT NULL REFERENCES users(id),
    request jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX idx_cmdb_ownership_expiry ON cmdb_ownership_operations(created_at);
CREATE TABLE cmdb_ownership_operation_items (
    operation_id uuid NOT NULL REFERENCES cmdb_ownership_operations(id) ON DELETE CASCADE,
    ci_id uuid NOT NULL,
    before_bindings jsonb NOT NULL,
    result jsonb,
    PRIMARY KEY(operation_id,ci_id)
);
