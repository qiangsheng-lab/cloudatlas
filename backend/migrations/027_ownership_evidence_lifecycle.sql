-- Require both cluster and load-balancer coverage before invalidating a previous decision.
CREATE OR REPLACE FUNCTION cmdb_ownership_snapshot(dep uuid) RETURNS TABLE(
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
 'complete',coalesce((SELECT sc.complete AND NOT EXISTS (
    SELECT FROM (SELECT o.cluster_id FROM observations o WHERE o.lb_id=k.id UNION
     SELECT w->>'cluster' FROM public.cmdb_ownership_items i CROSS JOIN LATERAL jsonb_array_elements(i.evidence->'routes') w
     WHERE i.deployment_id=dep AND i.value_id=k.id) clusters
    LEFT JOIN public.cmdb_ack_route_scans a ON a.organization_id=sc.organization_id AND a.account_id=sc.account_id AND a.cluster_id=clusters.cluster_id
    LEFT JOIN public.ci_network_cluster_scans ks ON (ks.organization_id,ks.account_id,ks.cluster_id)=(a.organization_id,a.account_id,a.cluster_id)
    WHERE NOT coalesce(a.complete AND ks.complete,false)) FROM public.ci_network_lb_scans sc WHERE sc.lb_ci_id=k.id),false))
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

CREATE OR REPLACE VIEW cmdb_ownership_route_matches AS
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
WHERE coalesce((binding->>'current')::boolean,true) AND binding->>'kind'='rule' AND coalesce(binding->>'rule_id','')<>''
 AND lower(coalesce(binding->>'status','running')) IN ('running','active','available','enabled')
 AND lower(coalesce(binding->>'rule_status','available')) IN ('running','active','available','enabled')
 AND coalesce((binding->>'weight')::int,100)>0
 AND binding->'condition_types' <@ '["Host","Path"]'::jsonb
 AND ((r.host='' AND NOT (binding->'condition_types' ? 'Host')) OR binding->'hosts' ? r.host)
 AND (binding->'paths' ? r.path OR (r.path_type='Prefix' AND binding->'paths' ? (rtrim(r.path,'/')||'/*'))
    OR (r.path='/' AND NOT (binding->'condition_types' ? 'Path')));
CREATE OR REPLACE VIEW cmdb_ownership_targets AS
SELECT m.* FROM cmdb_ownership_route_matches m JOIN cmdb_ownership_items i
 ON i.deployment_id=m.deployment_id AND i.value_id=m.lb_id AND i.state='confirmed'
 AND i.item IN ('internal:'||m.lb_id,'external:'||m.lb_id) AND i.evidence->'routes' @> jsonb_build_array(m.witness)
JOIN service_cis b ON b.service_id=i.deployment_id AND b.ci_id=m.lb_id AND b.role='ingress'
WHERE EXISTS(SELECT FROM public.cmdb_ownership_snapshot(i.deployment_id) s WHERE s.item=i.item AND s.state='confirmed');


-- Mark loss of membership once, even if the person is subsequently added to the environment again.
CREATE FUNCTION cmdb_ownership_member_departed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_TABLE_NAME='users' THEN
   UPDATE cmdb_ownership_items SET state='needs_review',version=version+1 WHERE item='owner' AND value_id=NEW.id AND state='confirmed';
 ELSE
   UPDATE cmdb_ownership_items i SET state='needs_review',version=i.version+1 FROM services d WHERE d.id=i.deployment_id AND
   d.organization_id=OLD.organization_id AND i.item='owner' AND i.value_id=OLD.user_id AND i.state='confirmed';
 END IF;
 RETURN NULL;
END $$;
CREATE TRIGGER cmdb_ownership_member_left AFTER DELETE ON organization_members FOR EACH ROW EXECUTE FUNCTION cmdb_ownership_member_departed();
CREATE TRIGGER cmdb_ownership_user_disabled AFTER UPDATE OF deleted_at,is_active ON users FOR EACH ROW
 WHEN ((OLD.is_active AND NOT NEW.is_active) OR (OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL)) EXECUTE FUNCTION cmdb_ownership_member_departed();

CREATE FUNCTION cmdb_review_changed_routes(o uuid,acct uuid) RETURNS void LANGUAGE sql AS $$
 WITH candidates AS MATERIALIZED (
 SELECT i.deployment_id,i.item FROM cmdb_ownership_items i JOIN cis c ON c.id=i.value_id AND c.organization_id=o AND c.cloud_account_id=acct
 WHERE i.item<>'owner' AND i.state='confirmed'
 ), changed AS (UPDATE cmdb_ownership_items i SET state='needs_review',version=i.version+1
 FROM candidates c CROSS JOIN LATERAL cmdb_ownership_snapshot(c.deployment_id) s
 WHERE (i.deployment_id,i.item)=(c.deployment_id,c.item) AND s.item=c.item AND s.state='needs_review' AND i.state='confirmed'
 RETURNING i.deployment_id,i.item,i.evidence)
 INSERT INTO ci_audit_logs(organization_id,operation,source,resource_type,resource_id,field_changes)
 SELECT o,'update','discovery','service_ownership',deployment_id::text,jsonb_build_object('item',item,'after',
 jsonb_build_object('state','needs_review','reason','Publication evidence changed'),'previous_evidence',evidence) FROM changed
$$;
