-- Bound planner expansion when several business projections occur in one recursive impact query.
-- The search path keeps PostgreSQL from inlining both the visibility traversal and the rule/UID proof at each join.
CREATE FUNCTION cmdb_authorized_routes(o uuid) RETURNS TABLE(deployment_id uuid,lb_id uuid,member_id uuid,target_ci_id uuid,edge_id uuid,rule_id text)
LANGUAGE sql STABLE ROWS 100 SET search_path=pg_catalog,public AS $$
 SELECT t.deployment_id,t.lb_id,t.member_id,t.target_ci_id,t.edge_id,t.rule_id
 FROM public.cmdb_ownership_targets t JOIN public.services d ON d.id=t.deployment_id AND d.organization_id=o AND d.deleted_at IS NULL
$$;
CREATE FUNCTION cmdb_scoped.readable_ci_ids() RETURNS TABLE(id uuid)
LANGUAGE sql STABLE ROWS 500 SET search_path=pg_catalog,public AS $$
WITH RECURSIVE assets AS (SELECT id,parent_ci_id,ci_type_id FROM public.cis WHERE organization_id=cmdb_scoped.env() AND deleted_at IS NULL),
roots AS (SELECT DISTINCT b.ci_id,b.service_id FROM public.service_cis b JOIN cmdb_scoped.services d ON d.id=b.service_id JOIN assets a ON a.id=b.ci_id),
foreign_roots AS (SELECT b.ci_id FROM public.service_cis b JOIN public.services d ON d.id=b.service_id
 WHERE d.organization_id=cmdb_scoped.env() AND d.deleted_at IS NULL EXCEPT SELECT ci_id FROM roots),
edges AS (SELECT e.src_ci_id src,e.dst_ci_id dst,k.is_directional directed,CASE WHEN k.name='registered_backend' THEN e.id END route_edge FROM public.ci_instance_associations e
 JOIN assets a ON a.id=e.src_ci_id JOIN assets b ON b.id=e.dst_ci_id
 JOIN public.ci_object_associations m ON m.id=e.object_association_id AND m.src_ci_type_id=a.ci_type_id AND m.dst_ci_type_id=b.ci_type_id
 JOIN public.ci_association_kinds k ON k.id=m.association_kind_id
 WHERE e.organization_id=cmdb_scoped.env() AND (m.organization_id IS NULL OR m.organization_id=e.organization_id)
 AND (k.organization_id IS NULL OR k.organization_id=e.organization_id)),
allowed AS MATERIALIZED (SELECT deployment_id,edge_id FROM public.cmdb_authorized_routes(cmdb_scoped.env())),
arcs AS (SELECT src,dst,route_edge FROM edges UNION ALL SELECT dst,src,route_edge FROM edges WHERE NOT directed UNION ALL SELECT parent_ci_id,id,NULL::uuid FROM assets WHERE parent_ci_id IS NOT NULL),
walk(id,depth,deployment_id) AS (SELECT ci_id,0,service_id FROM roots UNION SELECT a.dst,w.depth+1,w.deployment_id FROM walk w JOIN arcs a ON a.src=w.id
 WHERE w.depth<4 AND (a.route_edge IS NULL OR EXISTS(SELECT FROM allowed t WHERE t.deployment_id=w.deployment_id AND t.edge_id=a.route_edge)) AND NOT EXISTS(SELECT FROM foreign_roots f WHERE f.ci_id=a.dst))
SELECT DISTINCT id FROM walk;
$$;
CREATE OR REPLACE VIEW cmdb_scoped.visible_ci_ids AS SELECT id FROM cmdb_scoped.readable_ci_ids();
CREATE OR REPLACE VIEW cmdb_scoped.ci_instance_associations AS SELECT e.* FROM public.ci_instance_associations e
 JOIN cmdb_scoped.visible_ci_ids s ON s.id=e.src_ci_id JOIN cmdb_scoped.visible_ci_ids t ON t.id=e.dst_ci_id
 JOIN public.ci_object_associations a ON a.id=e.object_association_id JOIN public.ci_association_kinds k ON k.id=a.association_kind_id
 WHERE e.organization_id=cmdb_scoped.env() AND (k.name<>'registered_backend' OR EXISTS(
 SELECT FROM public.cmdb_authorized_routes(cmdb_scoped.env()) v JOIN cmdb_scoped.services d ON d.id=v.deployment_id WHERE v.edge_id=e.id));

-- One shared target may have several registrations and rules. Project individual rules before pagination, totals or export.
DO $$
DECLARE cols text;
BEGIN
 SELECT string_agg(CASE WHEN attname='bindings' THEN
   'coalesce((SELECT jsonb_agg(b) FROM jsonb_array_elements(m.bindings) b WHERE b->>''rule_id''=ANY(authorized.rules)),''[]'') AS bindings'
   ELSE format('m.%I',attname) END,', ' ORDER BY attnum) INTO cols
 FROM pg_attribute WHERE attrelid='public.ci_network_members'::regclass AND attnum>0 AND NOT attisdropped;
 EXECUTE 'CREATE OR REPLACE VIEW cmdb_scoped.ci_network_members WITH (security_barrier=true) AS SELECT '||cols||
 ' FROM public.ci_network_members m JOIN (SELECT t.member_id,array_agg(DISTINCT t.rule_id) rules FROM public.cmdb_authorized_routes(cmdb_scoped.env()) t
 JOIN cmdb_scoped.services d ON d.id=t.deployment_id GROUP BY t.member_id) authorized ON authorized.member_id=m.id';
END $$;
