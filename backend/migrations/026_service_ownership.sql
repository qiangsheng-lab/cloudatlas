-- Maintenance follows the logical business. Effective values and evidence belong to a single deployment.
ALTER TABLE workspace_services ADD COLUMN default_contact_id uuid REFERENCES users(id) ON DELETE SET NULL;
CREATE TABLE cmdb_maintenance_grants (
    workspace_id uuid NOT NULL,service_id uuid NOT NULL,user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    action text NOT NULL CHECK(action IN ('confirm_ingress','maintain_owner')),
    PRIMARY KEY(workspace_id,service_id,user_id,action),
    FOREIGN KEY(workspace_id,service_id) REFERENCES workspace_services(workspace_id,id) ON DELETE CASCADE
);
CREATE INDEX cmdb_maintenance_grants_user ON cmdb_maintenance_grants(user_id,workspace_id);
CREATE TABLE cmdb_ownership_items (
    deployment_id uuid NOT NULL REFERENCES services ON DELETE CASCADE,item text NOT NULL,
    state text NOT NULL CHECK(state IN ('confirmed','rejected','not_applicable','revoked','needs_review')),
    actor uuid REFERENCES users,reason text NOT NULL,decided_at timestamptz NOT NULL DEFAULT now(),
    value_id uuid,evidence jsonb NOT NULL, prior_value uuid, version bigint NOT NULL DEFAULT 1,
    PRIMARY KEY(deployment_id,item)
);
CREATE TABLE cmdb_service_decision_operations (
    deployment_id uuid NOT NULL REFERENCES services ON DELETE CASCADE, operation_id uuid NOT NULL,
    actor uuid NOT NULL REFERENCES users,request jsonb NOT NULL,result jsonb NOT NULL,
    PRIMARY KEY(deployment_id,operation_id)
);
CREATE TABLE cmdb_ack_route_scans (
    organization_id uuid NOT NULL REFERENCES organizations,account_id uuid NOT NULL REFERENCES cloud_accounts,
    cluster_id text NOT NULL,region text NOT NULL,vpc_id text NOT NULL,generation bigint NOT NULL,
    complete boolean NOT NULL, observed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY(organization_id,account_id,cluster_id)
);
CREATE TABLE cmdb_ack_routes (
    organization_id uuid NOT NULL,account_id uuid NOT NULL,cluster_id text NOT NULL,
    lb_resource text NOT NULL, ingress_uid text NOT NULL, namespace text NOT NULL, ingress_name text NOT NULL,
    host text NOT NULL,path text NOT NULL,path_type text NOT NULL,backend text NOT NULL,
    pod_uid text NOT NULL, port integer NOT NULL CHECK(port BETWEEN 1 AND 65535),
    PRIMARY KEY(organization_id,account_id,cluster_id,ingress_uid,host,path,backend,pod_uid,port),
    FOREIGN KEY(organization_id,account_id,cluster_id) REFERENCES cmdb_ack_route_scans ON DELETE CASCADE
);
CREATE INDEX cmdb_ack_routes_uid ON cmdb_ack_routes(organization_id,account_id,cluster_id,pod_uid);
CREATE FUNCTION cmdb_ingress_kind(address text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE lower(address) WHEN 'intranet' THEN 'internal' WHEN 'internal' THEN 'internal'
        WHEN 'internet' THEN 'external' WHEN 'public' THEN 'external' END
$$;
-- A workload binding proves ownership of its Pods only through its recorded contains edge.
CREATE VIEW cmdb_deployment_pods AS
SELECT b.service_id AS deployment_id,p.id AS pod_id FROM service_cis b JOIN services d ON d.id=b.service_id AND d.deleted_at IS NULL
JOIN cis p ON p.id=b.ci_id AND p.organization_id=d.organization_id AND p.deleted_at IS NULL
JOIN ci_types t ON t.id=p.ci_type_id AND t.is_builtin AND t.name='k8s_pod'
UNION
SELECT b.service_id,p.id FROM service_cis b JOIN services d ON d.id=b.service_id AND d.deleted_at IS NULL
JOIN cis w ON w.id=b.ci_id AND w.organization_id=d.organization_id AND w.deleted_at IS NULL
JOIN ci_types wt ON wt.id=w.ci_type_id AND wt.is_builtin AND wt.name='k8s_workload'
JOIN ci_instance_associations e ON e.src_ci_id=w.id AND e.organization_id=d.organization_id
JOIN ci_object_associations a ON a.id=e.object_association_id AND a.src_ci_type_id=wt.id
JOIN ci_association_kinds k ON k.id=a.association_kind_id AND k.organization_id IS NULL AND k.name='contains'
JOIN cis p ON p.id=e.dst_ci_id AND p.ci_type_id=a.dst_ci_type_id AND p.organization_id=d.organization_id AND p.deleted_at IS NULL
JOIN ci_types pt ON pt.id=p.ci_type_id AND pt.is_builtin AND pt.name='k8s_pod';

CREATE VIEW cmdb_ownership_registrations AS
SELECT p.deployment_id,l.id AS lb_id,cmdb_ingress_kind(l.meta->>'address_type') AS kind,m.id AS member_id,
 m.target_ci_id,m.target_uid,m.edge_id,m.port,m.group_id,m.bindings,l.cloud_resource_id,sc.organization_id,sc.account_id,
 i.cluster_id,sc.region,sc.vpc_id,sc.complete AS lb_complete
FROM cmdb_deployment_pods p JOIN ci_network_members m ON m.target_ci_id=p.pod_id
JOIN ci_network_lb_scans sc ON sc.lb_ci_id=m.lb_ci_id
JOIN cis l ON l.id=sc.lb_ci_id AND l.organization_id=sc.organization_id AND l.cloud_account_id=sc.account_id AND l.deleted_at IS NULL
JOIN ci_network_k8s_identities i ON i.organization_id=sc.organization_id AND i.account_id=sc.account_id
 AND i.ci_id=p.pod_id AND i.kind='pod' AND i.uid=m.target_uid AND i.active
JOIN ci_network_cluster_scans ks ON (ks.organization_id,ks.account_id,ks.cluster_id)=(i.organization_id,i.account_id,i.cluster_id)
 AND ks.region=sc.region AND ks.vpc_id=sc.vpc_id
WHERE m.status='confirmed' AND m.forwarding AND m.edge_id IS NOT NULL AND cmdb_ingress_kind(l.meta->>'address_type') IS NOT NULL;

-- ALB Prefix routes can be rendered as an exact path plus a path ending in /*.
-- Extra header/cookie/regex predicates are ambiguous and are left for human review.
CREATE VIEW cmdb_ownership_route_matches AS
SELECT DISTINCT n.deployment_id,n.lb_id,n.member_id,n.target_ci_id,n.edge_id,binding->>'rule_id' AS rule_id,
 jsonb_build_object('cluster',n.cluster_id,'ingress_uid',r.ingress_uid,'namespace',r.namespace,'ingress',r.ingress_name,
 'host',r.host,'path',r.path,'backend',r.backend,'rule_id',binding->>'rule_id','group_id',n.group_id,
 'uid',n.target_uid,'port',n.port) AS witness
FROM cmdb_ownership_registrations n
JOIN cmdb_ack_route_scans s ON (s.organization_id,s.account_id,s.cluster_id)=(n.organization_id,n.account_id,n.cluster_id)
 AND (s.region,s.vpc_id)=(n.region,n.vpc_id)
JOIN cmdb_ack_routes r ON (r.organization_id,r.account_id,r.cluster_id)=(s.organization_id,s.account_id,s.cluster_id)
 AND r.lb_resource=n.cloud_resource_id AND r.pod_uid=n.target_uid AND r.port=n.port
CROSS JOIN LATERAL jsonb_array_elements(n.bindings) binding
WHERE binding->>'kind'='rule' AND coalesce(binding->>'rule_id','')<>''
 AND lower(coalesce(binding->>'status','running')) IN ('running','active','available','enabled')
 AND lower(coalesce(binding->>'rule_status','available')) IN ('running','active','available','enabled')
 AND coalesce((binding->>'weight')::int,100)>0
 AND binding->'condition_types' <@ '["Host","Path"]'::jsonb
 AND ((r.host='' AND NOT (binding->'condition_types' ? 'Host')) OR binding->'hosts' ? r.host)
 AND (binding->'paths' ? r.path OR (r.path_type='Prefix' AND binding->'paths' ? (rtrim(r.path,'/')||'/*'))
    OR (r.path='/' AND NOT (binding->'condition_types' ? 'Path')));
CREATE VIEW cmdb_ownership_targets AS
SELECT m.* FROM cmdb_ownership_route_matches m JOIN cmdb_ownership_items i
 ON i.deployment_id=m.deployment_id AND i.value_id=m.lb_id AND i.state='confirmed'
 AND i.item IN ('internal:'||m.lb_id,'external:'||m.lb_id) AND i.evidence->'routes' @> jsonb_build_array(m.witness)
JOIN service_cis b ON b.service_id=i.deployment_id AND b.ci_id=m.lb_id AND b.role='ingress';

-- Legacy intake can change canonical values. A past decision must never certify that replacement.
CREATE FUNCTION cmdb_ownership_invalidate() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE dep uuid; val uuid;
BEGIN
 IF current_setting('cloudatlas.ownership_write',true)='on' THEN RETURN NULL; END IF;
 IF TG_TABLE_NAME='services' THEN
   UPDATE cmdb_ownership_items SET state='needs_review',version=version+1 WHERE deployment_id=NEW.id AND item='owner' AND state<>'revoked';
 ELSIF TG_TABLE_NAME='workspace_service_deployments' THEN
   UPDATE cmdb_ownership_items SET state='needs_review',version=version+1 WHERE deployment_id=OLD.deployment_id AND state<>'revoked';
 ELSE
   IF TG_OP<>'INSERT' AND OLD.role='ingress' THEN
     UPDATE cmdb_ownership_items SET state='needs_review',version=version+1 WHERE deployment_id=OLD.service_id AND value_id=OLD.ci_id AND state<>'revoked';
   END IF;
   IF TG_OP<>'DELETE' AND NEW.role='ingress' THEN
     UPDATE cmdb_ownership_items SET state='needs_review',version=version+1 WHERE deployment_id=NEW.service_id AND value_id=NEW.ci_id AND state<>'revoked';
   END IF;
 END IF;
 RETURN NULL;
END $$;
CREATE TRIGGER cmdb_owner_changed AFTER UPDATE OF owner_id ON services FOR EACH ROW WHEN (OLD.owner_id IS DISTINCT FROM NEW.owner_id) EXECUTE FUNCTION cmdb_ownership_invalidate();
CREATE TRIGGER cmdb_binding_added AFTER INSERT OR DELETE ON service_cis FOR EACH ROW EXECUTE FUNCTION cmdb_ownership_invalidate();
CREATE TRIGGER cmdb_binding_changed AFTER UPDATE ON service_cis FOR EACH ROW WHEN ((OLD.service_id,OLD.ci_id,OLD.role) IS DISTINCT FROM (NEW.service_id,NEW.ci_id,NEW.role)) EXECUTE FUNCTION cmdb_ownership_invalidate();
CREATE TRIGGER cmdb_ownership_remapped AFTER UPDATE OF catalog_service_id ON workspace_service_deployments FOR EACH ROW WHEN (NEW.catalog_service_id<>OLD.catalog_service_id) EXECUTE FUNCTION cmdb_ownership_invalidate();
CREATE TRIGGER cmdb_ownership_unmapped AFTER DELETE ON workspace_service_deployments FOR EACH ROW EXECUTE FUNCTION cmdb_ownership_invalidate();
CREATE FUNCTION cmdb_ownership_snapshot(dep uuid) RETURNS TABLE(
 item text,kind text,candidate uuid,label text,state text,version text,basis text,evidence jsonb,
 reason text,actor uuid,decided_at timestamptz,registered boolean,prior_value uuid) LANGUAGE sql STABLE AS $$
WITH deployment AS (SELECT * FROM public.services WHERE id=dep AND deleted_at IS NULL),
registered AS (SELECT c.id,public.cmdb_ingress_kind(c.meta->>'address_type') AS kind FROM public.service_cis b
 JOIN public.cis c ON c.id=b.ci_id AND c.deleted_at IS NULL JOIN deployment d ON b.service_id=d.id AND c.organization_id=d.organization_id WHERE role='ingress'),
observations AS MATERIALIZED (SELECT * FROM public.cmdb_ownership_registrations WHERE deployment_id=dep),
candidates AS (
 SELECT id,kind FROM registered WHERE kind IS NOT NULL UNION SELECT lb_id,kind FROM observations
 UNION SELECT value_id,split_part(i.item,':',1) FROM public.cmdb_ownership_items i
 WHERE deployment_id=dep AND i.item LIKE '%:%'
), route_data AS (
 SELECT m.lb_id,jsonb_agg(DISTINCT m.witness ORDER BY m.witness) AS routes FROM public.cmdb_ownership_route_matches m WHERE m.deployment_id=dep GROUP BY m.lb_id
), slots AS (
 SELECT 'owner' AS key,'owner' AS kind,d.owner_id AS candidate,u.display_name::text AS label,d.owner_id IS NOT NULL AS registered,
 'member' AS basis,jsonb_build_object('active',coalesce(u.is_active AND u.deleted_at IS NULL AND om.user_id IS NOT NULL,false)) AS evidence
 FROM deployment d LEFT JOIN public.users u ON u.id=d.owner_id LEFT JOIN public.organization_members om ON om.organization_id=d.organization_id AND om.user_id=d.owner_id
 UNION ALL
 SELECT k.kind||':'||k.id,k.kind,k.id,coalesce(nullif(c.display_name,''),c.name),EXISTS(SELECT FROM registered b WHERE b.id=k.id),
 CASE WHEN r.routes IS NOT NULL THEN 'route' WHEN EXISTS(SELECT FROM observations o WHERE o.lb_id=k.id) THEN 'shared_target' ELSE 'registered' END,
 jsonb_build_object('routes',coalesce(r.routes,'[]'),'available',c.deleted_at IS NULL AND public.cmdb_ingress_kind(c.meta->>'address_type')=k.kind,
 'complete',coalesce((SELECT sc.complete AND NOT EXISTS(SELECT FROM observations o LEFT JOIN public.cmdb_ack_route_scans a
 ON (a.organization_id,a.account_id,a.cluster_id)=(o.organization_id,o.account_id,o.cluster_id)
 WHERE o.lb_id=k.id AND NOT coalesce(a.complete,false)) FROM public.ci_network_lb_scans sc WHERE sc.lb_ci_id=k.id),false))
 FROM candidates k JOIN public.cis c ON c.id=k.id JOIN deployment d ON c.organization_id=d.organization_id LEFT JOIN route_data r ON r.lb_id=k.id
 UNION ALL
 SELECT x,x,NULL,NULL,false,'none','{}'::jsonb FROM unnest(ARRAY['internal','external']) x
 WHERE NOT EXISTS(SELECT FROM candidates k WHERE k.kind=x) OR EXISTS(SELECT FROM public.cmdb_ownership_items i WHERE i.deployment_id=dep AND i.item=x)
), current AS (
 SELECT s.*,i.state AS stored,i.version AS revision,i.reason,i.actor,i.decided_at,i.prior_value,i.evidence AS previous,
 CASE WHEN i.state='confirmed' AND ((s.kind='owner' AND NOT (s.evidence->>'active')::boolean)
    OR (s.kind<>'owner' AND (NOT coalesce((s.evidence->>'available')::boolean,false) OR
      (s.evidence->>'complete'='true' AND s.evidence->'routes' IS DISTINCT FROM i.evidence->'routes')))) THEN 'needs_review'
 WHEN i.state='not_applicable' AND EXISTS(SELECT FROM candidates c WHERE c.kind=s.kind) THEN 'needs_review'
 ELSE coalesce(i.state,CASE WHEN s.registered THEN 'registered' WHEN s.candidate IS NULL THEN 'missing' ELSE 'candidate' END) END AS disposition
 FROM slots s LEFT JOIN public.cmdb_ownership_items i ON i.deployment_id=dep AND i.item=s.key
)
SELECT key,kind,candidate,label,disposition,md5(jsonb_build_array(
 (SELECT catalog_service_id FROM public.workspace_service_deployments WHERE deployment_id=dep),key,candidate,registered,disposition,revision,evidence)::text),
 basis,evidence,reason,actor,decided_at,registered,prior_value FROM current
$$;

-- Evaluate both read visibility and business write authority inside the mutation transaction.
CREATE FUNCTION cmdb_ownership_access(o uuid,dep uuid,viewer uuid) RETURNS TABLE(service_id uuid,workspace_id uuid,
 can_ingress boolean,can_owner boolean,can_revoke boolean) LANGUAGE sql STABLE AS $$
WITH acl AS (
 SELECT d.id,m.catalog_service_id,m.workspace_id,
 EXISTS(SELECT FROM public.cmdb_business_readers x WHERE x.organization_id=o AND x.user_id=viewer) AS restricted,
 ARRAY(SELECT lower(r.name) FROM public.user_roles ur JOIN public.roles r ON r.id=ur.role_id AND (r.organization_id IS NULL OR r.organization_id=o)
       WHERE ur.user_id=viewer AND ur.organization_id=o) AS roles,
 EXISTS(SELECT FROM public.cmdb_business_grants g WHERE g.organization_id=o AND g.user_id=viewer
       AND ((g.dimension='team' AND g.subject_id=s.team_id) OR (g.dimension='product' AND g.subject_id=a.product_id))) AS readable
 FROM public.services d JOIN public.organization_members om ON om.organization_id=o AND om.user_id=viewer
 JOIN public.users u ON u.id=viewer AND u.is_active AND u.deleted_at IS NULL
 LEFT JOIN public.workspace_service_deployments m ON m.deployment_id=d.id AND m.organization_id=o
 LEFT JOIN public.workspace_catalog_services s ON (s.workspace_id,s.id)=(m.workspace_id,m.catalog_service_id)
 LEFT JOIN public.workspace_applications a ON (a.workspace_id,a.id)=(s.workspace_id,s.application_id)
 WHERE d.id=dep AND d.organization_id=o AND d.deleted_at IS NULL
), permissions AS (
 SELECT acl.*,NOT restricted AND roles && ARRAY['owner','admin','finops','cmdb editor','cmdb_editor'] AS editor,
 ARRAY(SELECT g.action FROM public.cmdb_maintenance_grants g WHERE (g.workspace_id,g.service_id,g.user_id)=(acl.workspace_id,acl.catalog_service_id,viewer)) AS actions
 FROM acl WHERE NOT restricted OR readable
)
SELECT catalog_service_id,workspace_id,editor OR 'confirm_ingress'=ANY(actions),editor OR 'maintain_owner'=ANY(actions),NOT restricted AND 'owner'=ANY(roles)
FROM permissions
$$;
CREATE FUNCTION cmdb_maintenance_admin(ws uuid,viewer uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
SELECT EXISTS(SELECT FROM public.workspace_environments WHERE workspace_id=ws) AND NOT EXISTS(
 SELECT FROM public.workspace_environments e WHERE e.workspace_id=ws AND (
 EXISTS(SELECT FROM public.cmdb_business_readers b WHERE b.organization_id=e.organization_id AND b.user_id=viewer)
 OR NOT EXISTS(SELECT FROM public.organization_members om JOIN public.users u ON u.id=om.user_id AND u.is_active AND u.deleted_at IS NULL
 JOIN public.user_roles ur ON (ur.organization_id,ur.user_id)=(om.organization_id,om.user_id)
 JOIN public.roles r ON r.id=ur.role_id AND (r.organization_id IS NULL OR r.organization_id=e.organization_id)
 WHERE om.organization_id=e.organization_id AND om.user_id=viewer AND lower(r.name)='owner')))
$$;
CREATE OR REPLACE VIEW cmdb_scoped.visible_ci_ids AS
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
arcs AS (SELECT src,dst,route_edge FROM edges UNION ALL SELECT dst,src,route_edge FROM edges WHERE NOT directed UNION ALL SELECT parent_ci_id,id,NULL::uuid FROM assets WHERE parent_ci_id IS NOT NULL),
walk(id,depth,deployment_id) AS (SELECT ci_id,0,service_id FROM roots UNION SELECT a.dst,w.depth+1,w.deployment_id FROM walk w JOIN arcs a ON a.src=w.id
 WHERE w.depth<4 AND (a.route_edge IS NULL OR EXISTS(SELECT FROM public.cmdb_ownership_targets t WHERE t.deployment_id=w.deployment_id AND t.edge_id=a.route_edge)) AND NOT EXISTS(SELECT FROM foreign_roots f WHERE f.ci_id=a.dst))
SELECT DISTINCT id FROM walk;

CREATE OR REPLACE VIEW cmdb_scoped.ci_instance_associations AS SELECT e.* FROM public.ci_instance_associations e
 JOIN cmdb_scoped.visible_ci_ids s ON s.id=e.src_ci_id JOIN cmdb_scoped.visible_ci_ids t ON t.id=e.dst_ci_id
 JOIN public.ci_object_associations a ON a.id=e.object_association_id JOIN public.ci_association_kinds k ON k.id=a.association_kind_id
 WHERE e.organization_id=cmdb_scoped.env() AND (k.name<>'registered_backend' OR EXISTS(
 SELECT FROM public.cmdb_ownership_targets v JOIN cmdb_scoped.services d ON d.id=v.deployment_id WHERE v.edge_id=e.id));

-- One shared target may have several registrations and rules. Project individual rules before pagination, totals or export.
DO $$
DECLARE cols text;
BEGIN
 SELECT string_agg(CASE WHEN attname='bindings' THEN
   'coalesce((SELECT jsonb_agg(b) FROM jsonb_array_elements(m.bindings) b WHERE b->>''rule_id''=ANY(authorized.rules)),''[]'') AS bindings'
   ELSE format('m.%I',attname) END,', ' ORDER BY attnum) INTO cols
 FROM pg_attribute WHERE attrelid='public.ci_network_members'::regclass AND attnum>0 AND NOT attisdropped;
 EXECUTE 'CREATE VIEW cmdb_scoped.ci_network_members WITH (security_barrier=true) AS SELECT '||cols||
 ' FROM public.ci_network_members m JOIN (SELECT t.member_id,array_agg(DISTINCT t.rule_id) rules FROM public.cmdb_ownership_targets t
 JOIN cmdb_scoped.services d ON d.id=t.deployment_id GROUP BY t.member_id) authorized ON authorized.member_id=m.id';
END $$;
