ALTER TABLE workspace_services ADD COLUMN service_class text NOT NULL DEFAULT 'standard'
 CHECK (service_class IN ('critical','standard','support'));
ALTER TABLE cmdb_business_sets ADD COLUMN rule jsonb CHECK(rule IS NULL OR jsonb_typeof(rule)='object');

CREATE VIEW business_service_fields AS SELECT s.*,w.service_class
 FROM workspace_catalog_services s JOIN workspace_services w USING(workspace_id,id);
CREATE VIEW cmdb_scoped.business_service_fields WITH (security_barrier=true) AS
 SELECT s.*,w.service_class FROM cmdb_scoped.workspace_catalog_services s
 JOIN public.workspace_services w USING(workspace_id,id);

CREATE VIEW cmdb_effective_set_members AS
 SELECT m.* FROM cmdb_business_set_members m JOIN cmdb_business_sets b ON b.id=m.set_id WHERE b.rule IS NULL
 UNION ALL
 SELECT b.id,'service',s.id FROM cmdb_business_sets b JOIN workspace_environments e ON e.organization_id=b.organization_id
 JOIN business_service_fields s ON s.workspace_id=e.workspace_id
 WHERE b.rule IS NOT NULL AND (b.rule->>'team_id' IS NULL OR s.team_id=(b.rule->>'team_id')::uuid)
 AND (b.rule->>'service_class' IS NULL OR s.service_class=b.rule->>'service_class');

CREATE VIEW cmdb_scoped.cmdb_effective_set_members WITH(security_barrier=true) AS
 SELECT m.* FROM public.cmdb_effective_set_members m JOIN public.cmdb_business_sets b ON b.id=m.set_id
 WHERE b.organization_id=cmdb_scoped.env() AND
 ((m.dimension='application' AND EXISTS(SELECT FROM cmdb_scoped.workspace_applications a WHERE a.id=m.subject_id))
 OR (m.dimension='product' AND EXISTS(SELECT FROM cmdb_scoped.workspace_products p WHERE p.id=m.subject_id))
 OR (m.dimension='service' AND EXISTS(SELECT FROM cmdb_scoped.workspace_catalog_services s WHERE s.id=m.subject_id)));

CREATE OR REPLACE VIEW cmdb_scoped.cmdb_business_sets WITH(security_barrier=true) AS
 SELECT b.id,b.organization_id,b.name,b.created_by,NULL::jsonb AS rule FROM public.cmdb_business_sets b
 WHERE b.organization_id=cmdb_scoped.env() AND EXISTS(SELECT FROM cmdb_scoped.cmdb_effective_set_members m WHERE m.set_id=b.id);
