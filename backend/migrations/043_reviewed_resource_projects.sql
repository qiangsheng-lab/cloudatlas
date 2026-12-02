-- A named business may be entered before a team claims it.
ALTER TABLE workspace_products ALTER COLUMN team_id DROP NOT NULL;
CREATE OR REPLACE VIEW cmdb_catalog_edges AS
 SELECT workspace_id,team_id AS anchor_id,id AS child_id,'team_product'::text AS boundary
 FROM workspace_products WHERE team_id IS NOT NULL
 UNION ALL SELECT workspace_id,product_id,id,'product_application' FROM workspace_applications
 UNION ALL SELECT workspace_id,application_id,id,'application_service' FROM workspace_services WHERE application_id IS NOT NULL;

-- A DBA can identify several project databases on the same cloud instance. A
-- reviewed database team can differ from the global owner of its application.
ALTER TABLE resources ADD CONSTRAINT resources_account_row_key UNIQUE (cloud_account_id,id);
CREATE TABLE resource_project_usages (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    workspace_id uuid NOT NULL,
    cloud_account_id uuid NOT NULL,
    resource_id uuid NOT NULL,
    product_id uuid,
    application_id uuid,
    database_name text CHECK (btrim(database_name)<>''),
    team_id uuid,
    description text NOT NULL CHECK (btrim(description)<>''),
    evidence jsonb NOT NULL CHECK (jsonb_typeof(evidence)='object' AND evidence<>'{}'),
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (num_nonnulls(product_id,application_id)=1),
    UNIQUE NULLS NOT DISTINCT (resource_id,product_id,application_id,database_name),
    FOREIGN KEY (workspace_id,cloud_account_id) REFERENCES cloud_accounts(workspace_id,id) ON DELETE CASCADE,
    FOREIGN KEY (cloud_account_id,resource_id) REFERENCES resources(cloud_account_id,id) ON DELETE CASCADE,
    FOREIGN KEY (workspace_id,product_id) REFERENCES workspace_products(workspace_id,id),
    FOREIGN KEY (workspace_id,application_id) REFERENCES workspace_applications(workspace_id,id),
    FOREIGN KEY (workspace_id,team_id) REFERENCES workspace_teams(workspace_id,id)
);
CREATE INDEX idx_resource_project_business ON resource_project_usages(workspace_id,product_id) WHERE product_id IS NOT NULL;
CREATE INDEX idx_resource_project_application ON resource_project_usages(workspace_id,application_id) WHERE application_id IS NOT NULL;

CREATE VIEW resource_project_details AS
SELECT u.id,u.workspace_id,u.cloud_account_id,u.resource_id,p.id AS product_id,p.name AS product_name,
       a.id AS application_id,a.name AS application_name,u.database_name,t.id AS team_id,t.name AS team_name,
       CASE WHEN u.team_id IS NOT NULL THEN 'review' WHEN t.id IS NOT NULL THEN 'catalog' ELSE 'pending' END AS team_source
FROM resource_project_usages u
LEFT JOIN workspace_applications a ON (a.workspace_id,a.id)=(u.workspace_id,u.application_id)
JOIN workspace_products p ON (p.workspace_id,p.id)=(u.workspace_id,coalesce(a.product_id,u.product_id))
LEFT JOIN workspace_teams t ON (t.workspace_id,t.id)=(u.workspace_id,coalesce(u.team_id,p.team_id));

CREATE OR REPLACE FUNCTION resource_attribution_teams(asset uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
 WITH owners AS (SELECT * FROM resource_service_owners WHERE resource_id=asset),
 projects AS (
     SELECT product_id,product_name,application_id,application_name,team_id,team_name,team_source,
            COALESCE(jsonb_agg(DISTINCT database_name ORDER BY database_name) FILTER (WHERE database_name IS NOT NULL),'[]') AS database_names
     FROM resource_project_details WHERE resource_id=asset
     GROUP BY product_id,product_name,application_id,application_name,team_id,team_name,team_source
 ), matches AS (
     SELECT * FROM resource_name_teams WHERE resource_id=asset AND NOT EXISTS(SELECT FROM owners) AND NOT EXISTS(SELECT FROM projects)
 )
 SELECT jsonb_build_object('owners',COALESCE((SELECT jsonb_agg(to_jsonb(o)-'resource_id'-'organization_id'
     ORDER BY o.service_name,o.deployment_id) FROM owners o),'[]'),
     'project_uses',COALESCE((SELECT jsonb_agg(to_jsonb(p) ORDER BY product_name,application_name,team_name,team_source) FROM projects p),'[]'),
     'name_teams',COALESCE((SELECT jsonb_agg(to_jsonb(m)-'resource_id'-'organization_id'-'cloud_account_id'
     ORDER BY m.team_name,m.team_id) FROM matches m),'[]'))
$$;
