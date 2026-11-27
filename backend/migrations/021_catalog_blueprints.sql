-- Optional business hierarchy is an overlay on canonical, stable catalog identities.
CREATE TABLE cmdb_catalog_hierarchies (
 workspace_id uuid PRIMARY KEY REFERENCES business_workspaces ON DELETE CASCADE,
 version bigint NOT NULL, layout jsonb NOT NULL, updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE VIEW cmdb_catalog_nodes AS
 SELECT h.workspace_id,n.* FROM cmdb_catalog_hierarchies h
 CROSS JOIN LATERAL jsonb_to_recordset(h.layout->'nodes') AS n(id uuid,level_id uuid,anchor_id uuid,parent_id uuid,name text)
 JOIN LATERAL jsonb_to_recordset(h.layout->'levels') l(id uuid,boundary text) ON l.id=n.level_id
 JOIN (SELECT workspace_id,id,'team_product'::text boundary FROM workspace_teams
       UNION ALL SELECT workspace_id,id,'product_application' FROM workspace_products
       UNION ALL SELECT workspace_id,id,'application_service' FROM workspace_applications) a
   ON (a.workspace_id,a.id,a.boundary)=(h.workspace_id,n.anchor_id,l.boundary);
CREATE VIEW cmdb_catalog_edges AS
 SELECT workspace_id,team_id AS anchor_id,id AS child_id,'team_product'::text AS boundary FROM workspace_products
 UNION ALL SELECT workspace_id,product_id,id,'product_application' FROM workspace_applications
 UNION ALL SELECT workspace_id,application_id,id,'application_service' FROM workspace_services WHERE application_id IS NOT NULL;
CREATE VIEW cmdb_catalog_placements AS
 SELECT h.workspace_id,p.node_id,p.child_id,l.boundary,n.anchor_id FROM cmdb_catalog_hierarchies h
 CROSS JOIN LATERAL jsonb_to_recordset(h.layout->'placements') p(node_id uuid,child_id uuid)
 JOIN cmdb_catalog_nodes n ON n.workspace_id=h.workspace_id AND n.id=p.node_id
 JOIN LATERAL jsonb_to_recordset(h.layout->'levels') l(id uuid,boundary text) ON l.id=n.level_id
 JOIN cmdb_catalog_edges e ON (e.workspace_id,e.boundary,e.anchor_id,e.child_id)=(h.workspace_id,l.boundary,n.anchor_id,p.child_id);
CREATE VIEW cmdb_catalog_node_services AS
 WITH RECURSIVE placements(workspace_id,node_id,boundary,child_id) AS (
 SELECT workspace_id,node_id,boundary,child_id FROM cmdb_catalog_placements
 UNION ALL SELECT p.workspace_id,n.parent_id,p.boundary,p.child_id FROM placements p
 JOIN cmdb_catalog_nodes n ON (n.workspace_id,n.id)=(p.workspace_id,p.node_id) WHERE n.parent_id IS NOT NULL)
 SELECT DISTINCT p.workspace_id,p.node_id,s.id AS service_id FROM placements p
 JOIN workspace_services s ON s.workspace_id=p.workspace_id
 LEFT JOIN workspace_applications a ON (a.workspace_id,a.id)=(s.workspace_id,s.application_id)
 WHERE (p.boundary='team_product' AND a.product_id=p.child_id)
 OR (p.boundary='product_application' AND s.application_id=p.child_id)
 OR (p.boundary='application_service' AND s.id=p.child_id);
CREATE VIEW cmdb_scoped.cmdb_catalog_node_services WITH(security_barrier=true) AS
 SELECT m.* FROM public.cmdb_catalog_node_services m JOIN cmdb_scoped.workspace_services s ON (s.workspace_id,s.id)=(m.workspace_id,m.service_id);
CREATE VIEW cmdb_scoped.cmdb_catalog_nodes WITH(security_barrier=true) AS
 SELECT n.* FROM public.cmdb_catalog_nodes n WHERE EXISTS(SELECT FROM cmdb_scoped.cmdb_catalog_node_services m WHERE (m.workspace_id,m.node_id)=(n.workspace_id,n.id));
CREATE VIEW cmdb_scoped.cmdb_catalog_placements WITH(security_barrier=true) AS
 SELECT p.* FROM public.cmdb_catalog_placements p JOIN cmdb_scoped.cmdb_catalog_nodes n ON (n.workspace_id,n.id)=(p.workspace_id,p.node_id)
 WHERE (p.boundary='team_product' AND EXISTS(SELECT FROM cmdb_scoped.workspace_products x WHERE x.id=p.child_id))
 OR (p.boundary='product_application' AND EXISTS(SELECT FROM cmdb_scoped.workspace_applications x WHERE x.id=p.child_id))
 OR (p.boundary='application_service' AND EXISTS(SELECT FROM cmdb_scoped.workspace_services x WHERE x.id=p.child_id));
CREATE TABLE cmdb_cluster_templates (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
 name varchar(160) NOT NULL, created_at timestamptz NOT NULL DEFAULT now(), UNIQUE(organization_id,id), UNIQUE(organization_id,name)
);
CREATE TABLE cmdb_cluster_template_revisions (
 id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL, template_id uuid NOT NULL,
 revision integer NOT NULL, modules jsonb NOT NULL, published_by uuid REFERENCES users ON DELETE SET NULL,published_at timestamptz NOT NULL DEFAULT now(),
 FOREIGN KEY(organization_id,template_id) REFERENCES cmdb_cluster_templates(organization_id,id) ON DELETE CASCADE,
 UNIQUE(template_id,revision),UNIQUE(organization_id,id)
);
CREATE TABLE cmdb_cluster_instances (
 id uuid PRIMARY KEY, organization_id uuid NOT NULL, revision_id uuid NOT NULL, name varchar(160) NOT NULL,
 FOREIGN KEY(organization_id,revision_id) REFERENCES cmdb_cluster_template_revisions(organization_id,id),
 UNIQUE(organization_id,id)
);
CREATE TABLE cmdb_cluster_slots (
 organization_id uuid NOT NULL, instance_id uuid NOT NULL, module_key text NOT NULL, deployment_id uuid NOT NULL,
 PRIMARY KEY(instance_id,module_key), UNIQUE(organization_id,deployment_id),
 FOREIGN KEY(organization_id,instance_id) REFERENCES cmdb_cluster_instances(organization_id,id) ON DELETE CASCADE,
 FOREIGN KEY(organization_id,deployment_id) REFERENCES services(organization_id,id) ON DELETE CASCADE
);
CREATE TABLE cmdb_cluster_operations (
 organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE, operation_id uuid NOT NULL,
 actor uuid NOT NULL REFERENCES users ON DELETE CASCADE, request jsonb NOT NULL,response jsonb NOT NULL,applied_at timestamptz NOT NULL DEFAULT now(),
 PRIMARY KEY(organization_id,operation_id)
);
