environment AS (
    SELECT workspace_id FROM workspace_environments WHERE organization_id = $1
), active_deployments AS NOT MATERIALIZED (
    SELECT id, name, COALESCE(NULLIF(display_name, ''), name) AS display_name
    FROM services WHERE organization_id = $1 AND deleted_at IS NULL
), subjects AS NOT MATERIALIZED (
    SELECT n.id,n.name,NULL::varchar AS code FROM cmdb_catalog_nodes n JOIN environment USING(workspace_id) WHERE $2='node'
    UNION ALL
    SELECT id, name, NULL::varchar AS code FROM cmdb_business_sets WHERE organization_id=$1 AND $2='set'
    UNION ALL
    SELECT s.id, s.name, s.code FROM workspace_services s JOIN environment USING (workspace_id) WHERE $2 = 'service'
    UNION ALL
    SELECT a.id, a.name, a.code FROM workspace_applications a JOIN environment USING (workspace_id) WHERE $2 = 'application'
    UNION ALL
    SELECT p.id, p.name, p.code FROM workspace_products p JOIN environment USING (workspace_id) WHERE $2 = 'product'
    UNION ALL
    SELECT t.id, t.name, NULL FROM workspace_teams t JOIN environment USING (workspace_id) WHERE $2 = 'team'
    UNION ALL
    SELECT d.id, d.display_name, d.name FROM active_deployments d
    WHERE $2 = 'deployment' OR ($2 = 'service' AND NOT EXISTS (SELECT 1 FROM environment))
), local_deployments AS (
    SELECT DISTINCT d.id, CASE $2
        WHEN 'node' THEN ns.node_id
        WHEN 'set' THEN members.set_id
        WHEN 'deployment' THEN d.id
        WHEN 'service' THEN CASE WHEN e.workspace_id IS NULL THEN d.id ELSE s.id END
        WHEN 'application' THEN s.application_id
        WHEN 'product' THEN a.product_id
        WHEN 'team' THEN s.team_id END AS subject_id
    FROM active_deployments d LEFT JOIN environment e ON true
    LEFT JOIN workspace_service_deployments m ON m.deployment_id = d.id
        AND m.organization_id = $1 AND m.workspace_id = e.workspace_id
    LEFT JOIN workspace_catalog_services s ON (s.workspace_id, s.id) = (m.workspace_id, m.catalog_service_id)
    LEFT JOIN workspace_applications a ON (a.workspace_id, a.id) = (s.workspace_id, s.application_id)
    LEFT JOIN cmdb_catalog_node_services ns ON $2='node' AND ns.workspace_id=e.workspace_id AND ns.service_id=s.id
    LEFT JOIN (SELECT m.* FROM cmdb_effective_set_members m JOIN cmdb_business_sets bs ON bs.id=m.set_id AND bs.organization_id=$1) members
      ON $2='set' AND ((members.dimension='application' AND members.subject_id=s.application_id)
         OR (members.dimension='service' AND members.subject_id=CASE WHEN e.workspace_id IS NULL THEN d.id ELSE s.id END)
         OR (members.dimension='product' AND members.subject_id=a.product_id))
)
