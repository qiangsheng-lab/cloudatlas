-- The logical catalog is shared by all environments of a business workspace.
-- Existing services keep their stored ownership and system until linked to an application.
CREATE TABLE workspace_products (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    workspace_id UUID NOT NULL REFERENCES business_workspaces(id),
    code VARCHAR(160) NOT NULL CHECK (btrim(code) <> ''),
    name VARCHAR(160) NOT NULL CHECK (btrim(name) <> ''),
    team_id UUID NOT NULL,
    UNIQUE (workspace_id, id),
    UNIQUE (workspace_id, code),
    FOREIGN KEY (workspace_id, team_id) REFERENCES workspace_teams(workspace_id, id)
);
CREATE TABLE workspace_applications (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    workspace_id UUID NOT NULL REFERENCES business_workspaces(id),
    code VARCHAR(160) NOT NULL CHECK (btrim(code) <> ''),
    name VARCHAR(160) NOT NULL CHECK (btrim(name) <> ''),
    product_id UUID NOT NULL,
    UNIQUE (workspace_id, id),
    UNIQUE (workspace_id, code),
    FOREIGN KEY (workspace_id, product_id) REFERENCES workspace_products(workspace_id, id)
);
ALTER TABLE workspace_services
    ADD COLUMN code VARCHAR(160) CHECK (btrim(code) <> ''),
    ADD COLUMN application_id UUID,
    ADD UNIQUE (workspace_id, code),
    ADD FOREIGN KEY (workspace_id, application_id) REFERENCES workspace_applications(workspace_id, id);

-- Both catalog reads and environment-local storage ownership resolve hierarchy edits immediately.
CREATE VIEW workspace_catalog_services AS
SELECT s.workspace_id, s.id, s.name, s.code, s.application_id,
       COALESCE(p.team_id, s.team_id) AS team_id,
       COALESCE(a.name, s.system_name)::varchar(160) AS system_name
FROM workspace_services s
LEFT JOIN workspace_applications a ON (a.workspace_id, a.id) = (s.workspace_id, s.application_id)
LEFT JOIN workspace_products p ON (p.workspace_id, p.id) = (a.workspace_id, a.product_id);

CREATE OR REPLACE VIEW storage_bucket_owners AS
SELECT b.organization_id,b.id AS bucket_id,COALESCE(cs.id,d.id) AS service_id,
       COALESCE(cs.name,d.display_name,d.name) AS service_name,cs.system_name,t.id AS team_id,t.name AS team_name,
       d.id AS deployment_id, COALESCE(d.display_name,d.name) AS deployment_name, COALESCE(m.is_default,false) AS is_default
FROM storage_bucket_assets b JOIN service_cis sc ON sc.ci_id=b.ci_id
JOIN services d ON d.id=sc.service_id AND d.organization_id=b.organization_id AND d.deleted_at IS NULL
LEFT JOIN workspace_environments e ON e.organization_id=b.organization_id
LEFT JOIN workspace_service_deployments m ON m.deployment_id=d.id AND m.organization_id=b.organization_id AND m.workspace_id=e.workspace_id
LEFT JOIN workspace_catalog_services cs ON cs.id=m.catalog_service_id AND cs.workspace_id=e.workspace_id
LEFT JOIN workspace_teams t ON t.id=cs.team_id AND t.workspace_id=cs.workspace_id
WHERE e.workspace_id IS NULL OR cs.id IS NOT NULL;
