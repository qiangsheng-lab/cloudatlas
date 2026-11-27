-- Shared business attributes are independent of environment-local CI model attributes.
CREATE TABLE workspace_business_enum_schemas (
    workspace_id uuid PRIMARY KEY REFERENCES business_workspaces ON DELETE CASCADE,
    version bigint NOT NULL CHECK (version > 0),
    fields jsonb NOT NULL CHECK (jsonb_typeof(fields) = 'array')
);
ALTER TABLE workspace_services ADD COLUMN enum_values jsonb NOT NULL DEFAULT '{}'
    CHECK (jsonb_typeof(enum_values) = 'object');

CREATE OR REPLACE VIEW business_service_fields AS
    SELECT s.*,w.service_class,w.enum_values
    FROM workspace_catalog_services s JOIN workspace_services w USING(workspace_id,id);
CREATE OR REPLACE VIEW cmdb_scoped.business_service_fields WITH (security_barrier=true) AS
    SELECT s.*,w.service_class,w.enum_values
    FROM cmdb_scoped.workspace_catalog_services s JOIN public.workspace_services w USING(workspace_id,id);

-- Missing service attributes never satisfy a field. Alternatives within a field are ORed;
-- the department, service class and all selected fields must match.
CREATE FUNCTION business_service_matches(rule jsonb, team uuid, class text, attrs jsonb)
    RETURNS boolean LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT rule IS NOT NULL
      AND (rule->>'team_id' IS NULL OR rule->>'team_id' = team::text)
      AND (rule->>'service_class' IS NULL OR rule->>'service_class' = class)
      AND NOT EXISTS (
          SELECT FROM jsonb_each(coalesce(nullif(rule->'enum_values','null'::jsonb), '{}'::jsonb)) p(field, choices)
          WHERE (p.choices ? (attrs->>p.field)) IS NOT TRUE
      )
$$;

CREATE OR REPLACE VIEW cmdb_effective_set_members AS
    SELECT m.* FROM cmdb_business_set_members m JOIN cmdb_business_sets b ON b.id=m.set_id WHERE b.rule IS NULL
    UNION ALL
    SELECT b.id,'service',s.id FROM cmdb_business_sets b
    JOIN workspace_environments e ON e.organization_id=b.organization_id
    JOIN business_service_fields s ON s.workspace_id=e.workspace_id
    WHERE b.rule IS NOT NULL AND business_service_matches(b.rule,s.team_id,s.service_class,s.enum_values);
