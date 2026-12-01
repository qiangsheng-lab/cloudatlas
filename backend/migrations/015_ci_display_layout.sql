-- An environment may organize even the shared built-in model without changing its definition.
CREATE TABLE ci_type_field_layouts (
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    ci_type_id uuid NOT NULL REFERENCES ci_types(id) ON DELETE CASCADE,
    revision bigint NOT NULL DEFAULT 0,
    groups jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(groups)='array'),
    PRIMARY KEY(organization_id,ci_type_id)
);

CREATE TABLE ci_type_column_layouts (
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    ci_type_id uuid NOT NULL REFERENCES ci_types(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    revision bigint NOT NULL DEFAULT 0,
    columns text[] NOT NULL DEFAULT ARRAY['provider','region','lifecycle','tags'],
    PRIMARY KEY(organization_id,ci_type_id,user_id)
);
