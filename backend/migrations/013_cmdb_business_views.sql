-- An explicit, empty reader assignment denies all business data. Removing its final
-- grant must never accidentally expand access to an entire environment.
CREATE TABLE cmdb_business_readers (
  organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
  user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
  PRIMARY KEY (organization_id,user_id)
);
CREATE TABLE cmdb_business_grants (
  organization_id uuid NOT NULL, user_id uuid NOT NULL, dimension text NOT NULL CHECK(dimension IN ('team','product')),
  subject_id uuid NOT NULL, PRIMARY KEY (organization_id,user_id,dimension,subject_id),
  FOREIGN KEY (organization_id,user_id) REFERENCES cmdb_business_readers ON DELETE CASCADE
);
CREATE TABLE cmdb_business_sets (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
  name text NOT NULL CHECK(length(btrim(name)) BETWEEN 1 AND 160), created_by uuid REFERENCES users ON DELETE SET NULL,
  UNIQUE(organization_id,name)
);
CREATE TABLE cmdb_business_set_members (
  set_id uuid NOT NULL REFERENCES cmdb_business_sets ON DELETE CASCADE,
  dimension text NOT NULL CHECK(dimension IN ('application','product','service')), subject_id uuid NOT NULL,
  PRIMARY KEY(set_id,dimension,subject_id)
);
CREATE TABLE cmdb_saved_views (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES organizations ON DELETE CASCADE,
  owner_id uuid NOT NULL REFERENCES users ON DELETE CASCADE, name text NOT NULL CHECK(length(btrim(name)) BETWEEN 1 AND 160),
  shared boolean NOT NULL DEFAULT false, version integer NOT NULL DEFAULT 1 CHECK(version=1),
  params jsonb NOT NULL CHECK(jsonb_typeof(params)='object'), UNIQUE(organization_id,owner_id,name)
);
CREATE SCHEMA cmdb_scoped;
CREATE FUNCTION cmdb_scoped.env() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT NULLIF(current_setting('cloudatlas.env',true),'')::uuid $$;
CREATE FUNCTION cmdb_scoped.viewer() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT NULLIF(current_setting('cloudatlas.viewer',true),'')::uuid $$;

CREATE VIEW cmdb_scoped.workspace_catalog_services WITH (security_barrier=true) AS
SELECT s.* FROM public.workspace_catalog_services s
JOIN public.workspace_environments e ON e.workspace_id=s.workspace_id AND e.organization_id=cmdb_scoped.env()
LEFT JOIN public.workspace_applications a ON a.id=s.application_id AND a.workspace_id=s.workspace_id
WHERE EXISTS(SELECT 1 FROM public.cmdb_business_grants g WHERE g.organization_id=e.organization_id AND g.user_id=cmdb_scoped.viewer()
 AND ((g.dimension='team' AND g.subject_id=s.team_id) OR (g.dimension='product' AND g.subject_id=a.product_id)));
CREATE VIEW cmdb_scoped.workspace_services AS SELECT s.* FROM public.workspace_services s JOIN cmdb_scoped.workspace_catalog_services c USING(id,workspace_id);
CREATE VIEW cmdb_scoped.workspace_products AS
 SELECT p.* FROM public.workspace_products p JOIN public.workspace_environments e ON e.workspace_id=p.workspace_id AND e.organization_id=cmdb_scoped.env()
 WHERE EXISTS(SELECT 1 FROM public.cmdb_business_grants g WHERE g.organization_id=e.organization_id AND g.user_id=cmdb_scoped.viewer()
 AND ((g.dimension='product' AND g.subject_id=p.id) OR (g.dimension='team' AND g.subject_id=p.team_id)));
CREATE VIEW cmdb_scoped.workspace_applications AS SELECT a.* FROM public.workspace_applications a JOIN cmdb_scoped.workspace_products p ON (p.workspace_id,p.id)=(a.workspace_id,a.product_id);
CREATE VIEW cmdb_scoped.workspace_teams AS
 SELECT t.* FROM public.workspace_teams t JOIN public.workspace_environments e ON e.workspace_id=t.workspace_id AND e.organization_id=cmdb_scoped.env()
 WHERE EXISTS(SELECT 1 FROM cmdb_scoped.workspace_products p WHERE p.team_id=t.id) OR EXISTS(
 SELECT 1 FROM public.cmdb_business_grants g WHERE g.organization_id=e.organization_id AND g.user_id=cmdb_scoped.viewer() AND g.dimension='team' AND g.subject_id=t.id);
CREATE VIEW cmdb_scoped.workspace_service_deployments AS
 SELECT d.* FROM public.workspace_service_deployments d JOIN cmdb_scoped.workspace_catalog_services s ON (s.workspace_id,s.id)=(d.workspace_id,d.catalog_service_id)
 WHERE d.organization_id=cmdb_scoped.env();
CREATE VIEW cmdb_scoped.services AS
 SELECT d.* FROM public.services d JOIN cmdb_scoped.workspace_service_deployments m ON m.deployment_id=d.id AND d.organization_id=m.organization_id WHERE d.deleted_at IS NULL;
CREATE VIEW cmdb_scoped.visible_business_services AS
 SELECT cmdb_scoped.env() AS organization_id,id,name,name AS display_name FROM cmdb_scoped.workspace_catalog_services;

-- Authorize directly bound assets and their recorded downstream dependencies. An asset
-- directly bound only to another business is a boundary, including as an intermediate hop.
CREATE VIEW cmdb_scoped.visible_ci_ids AS
WITH RECURSIVE assets AS (SELECT id,parent_ci_id,ci_type_id FROM public.cis WHERE organization_id=cmdb_scoped.env() AND deleted_at IS NULL),
roots AS (SELECT DISTINCT b.ci_id FROM public.service_cis b JOIN cmdb_scoped.services d ON d.id=b.service_id JOIN assets a ON a.id=b.ci_id),
foreign_roots AS (SELECT b.ci_id FROM public.service_cis b JOIN public.services d ON d.id=b.service_id
 WHERE d.organization_id=cmdb_scoped.env() AND d.deleted_at IS NULL EXCEPT SELECT ci_id FROM roots),
edges AS (SELECT e.src_ci_id src,e.dst_ci_id dst,k.is_directional directed FROM public.ci_instance_associations e
 JOIN assets a ON a.id=e.src_ci_id JOIN assets b ON b.id=e.dst_ci_id
 JOIN public.ci_object_associations m ON m.id=e.object_association_id AND m.src_ci_type_id=a.ci_type_id AND m.dst_ci_type_id=b.ci_type_id
 JOIN public.ci_association_kinds k ON k.id=m.association_kind_id
 WHERE e.organization_id=cmdb_scoped.env() AND (m.organization_id IS NULL OR m.organization_id=e.organization_id)
 AND (k.organization_id IS NULL OR k.organization_id=e.organization_id)),
arcs AS (SELECT src,dst FROM edges UNION ALL SELECT dst,src FROM edges WHERE NOT directed UNION ALL SELECT parent_ci_id,id FROM assets WHERE parent_ci_id IS NOT NULL),
walk(id,depth) AS (SELECT ci_id,0 FROM roots UNION SELECT a.dst,w.depth+1 FROM walk w JOIN arcs a ON a.src=w.id
 WHERE w.depth<4 AND NOT EXISTS(SELECT FROM foreign_roots f WHERE f.ci_id=a.dst))
SELECT DISTINCT id FROM walk;
CREATE VIEW cmdb_scoped.cis WITH (security_barrier=true) AS
 SELECT c.* FROM public.cis c JOIN cmdb_scoped.visible_ci_ids v USING(id);
CREATE VIEW cmdb_scoped.service_cis AS
 SELECT b.* FROM public.service_cis b JOIN cmdb_scoped.services d ON d.id=b.service_id JOIN cmdb_scoped.cis c ON c.id=b.ci_id;
CREATE VIEW cmdb_scoped.ci_instance_associations AS SELECT e.* FROM public.ci_instance_associations e
 JOIN cmdb_scoped.visible_ci_ids s ON s.id=e.src_ci_id JOIN cmdb_scoped.visible_ci_ids t ON t.id=e.dst_ci_id WHERE e.organization_id=cmdb_scoped.env();
-- Hide both the membership and the name of a set containing no visible member.
CREATE VIEW cmdb_scoped.cmdb_business_set_members AS SELECT m.* FROM public.cmdb_business_set_members m JOIN public.cmdb_business_sets s ON s.id=m.set_id
 WHERE s.organization_id=cmdb_scoped.env() AND ((m.dimension='product' AND EXISTS(SELECT FROM cmdb_scoped.workspace_products p WHERE p.id=m.subject_id))
 OR (m.dimension='application' AND EXISTS(SELECT FROM cmdb_scoped.workspace_applications a WHERE a.id=m.subject_id))
 OR (m.dimension='service' AND EXISTS(SELECT FROM cmdb_scoped.workspace_catalog_services c WHERE c.id=m.subject_id)));
CREATE VIEW cmdb_scoped.cmdb_business_sets AS SELECT s.* FROM public.cmdb_business_sets s WHERE EXISTS(SELECT FROM cmdb_scoped.cmdb_business_set_members m WHERE m.set_id=s.id);
