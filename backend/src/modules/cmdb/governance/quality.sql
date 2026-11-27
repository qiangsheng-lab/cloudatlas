, active_bindings AS (
    SELECT m.ci_id, m.role FROM service_cis m JOIN services d ON d.id=m.service_id
    WHERE d.organization_id=$1 AND d.deleted_at IS NULL
), candidates AS (
    SELECT a.id,a.name,p.mode,p.roles,p.ancestor_kinds,c.ci_type_id,c.cloud_account_id,c.cloud_region
    FROM assets a JOIN cis c USING (id)
    LEFT JOIN cmdb_ownership_policies p ON p.organization_id=$1 AND p.ci_type_id=c.ci_type_id
    WHERE ($2::uuid IS NULL OR c.ci_type_id=$2) AND ($3::uuid IS NULL OR c.cloud_account_id=$3)
      AND ($4::text IS NULL OR c.cloud_region=$4)
), ancestors(root,id,step) AS (
    SELECT id,id,0 FROM candidates WHERE mode='inherit'
    UNION
    SELECT w.root,l.source_id,w.step+1 FROM ancestors w JOIN candidates c ON c.id=w.root
    JOIN links l ON l.target_id=w.id AND l.channel<>'service' AND l.kind=c.ancestor_kinds[w.step+1]
    WHERE w.step<cardinality(c.ancestor_kinds)
), ci_status AS (
 SELECT c.*,CASE WHEN c.mode IS NULL THEN 'unknown' WHEN c.mode='exempt' THEN 'exempt'
   WHEN EXISTS (SELECT 1 FROM active_bindings b WHERE b.ci_id=c.id AND (cardinality(c.roles)=0 OR b.role=ANY(c.roles))) THEN 'ok'
   WHEN EXISTS (SELECT 1 FROM ancestors w JOIN active_bindings b ON b.ci_id=w.id WHERE w.root=c.id AND w.step=cardinality(c.ancestor_kinds) AND (cardinality(c.roles)=0 OR b.role=ANY(c.roles))) THEN 'ok'
   ELSE 'issue' END AS status FROM candidates c
), env AS (SELECT workspace_id FROM workspace_environments WHERE organization_id=$1), local_deps AS (
 SELECT d.id,coalesce(nullif(d.display_name,''),d.name) AS name,m.catalog_service_id AS service_id
 FROM services d LEFT JOIN workspace_service_deployments m ON m.deployment_id=d.id AND m.organization_id=$1 AND m.workspace_id=(SELECT workspace_id FROM env)
 WHERE d.organization_id=$1 AND d.deleted_at IS NULL
), snapshot_candidates AS (
 SELECT c.id,c.name,
   CASE WHEN p.reason IS NOT NULL THEN 'issue' WHEN e.edge_id IS NOT NULL THEN 'ok' ELSE 'unknown' END AS status,
   coalesce(p.reason,CASE WHEN e.edge_id IS NOT NULL THEN 'confirmed' WHEN NOT coalesce(s.complete,false) THEN 'incomplete' ELSE 'unobserved' END) AS reason
 FROM candidates c JOIN ci_types t ON t.id=c.ci_type_id AND t.name='cloud_snapshot' AND t.is_builtin
 JOIN cloud_accounts ca ON ca.id=c.cloud_account_id AND ca.organization_id=$1 AND ca.provider='alibaba' AND ca.deleted_at IS NULL
 LEFT JOIN LATERAL (SELECT sc.* FROM ci_relation_scopes sc WHERE sc.organization_id=$1 AND sc.account_id=c.cloud_account_id
   AND sc.region=c.cloud_region AND sc.rule='snapshot_source_disk' ORDER BY sc.generation DESC,sc.scope_key LIMIT 1) s ON true
 LEFT JOIN LATERAL (SELECT p.reason FROM ci_relation_pending p WHERE p.organization_id=$1 AND p.scope_key=s.scope_key AND p.src_ci_id=c.id AND p.run_id=s.run_id
   ORDER BY p.reason LIMIT 1) p ON true
 LEFT JOIN LATERAL (SELECT ev.edge_id FROM ci_relation_evidence ev JOIN ci_instance_associations a ON a.id=ev.edge_id
   JOIN assets target ON target.id=a.dst_ci_id WHERE a.src_ci_id=c.id AND a.organization_id=$1 AND ev.source_key=s.scope_key AND ev.run_id=s.run_id
   AND ev.rule='snapshot_source_disk' AND ev.status='confirmed' LIMIT 1) e ON true
), quality_rows AS (
 SELECT 'ownership' AS metric,c.id::text AS id,c.name,c.status,
   CASE WHEN c.mode IS NULL THEN 'no_policy' WHEN c.status='issue' AND EXISTS (SELECT 1 FROM active_bindings b WHERE b.ci_id=c.id) THEN 'role_mismatch'
        WHEN c.status='issue' THEN 'unbound' ELSE c.status END AS reason, 'ci' AS kind FROM ci_status c
 UNION ALL SELECT 'no_deployment',s.id::text,s.name,CASE WHEN EXISTS(SELECT 1 FROM local_deps d WHERE d.service_id=s.id) THEN 'ok' ELSE 'issue' END,'no_deployment','service'
 FROM workspace_services s JOIN env USING(workspace_id)
 UNION ALL SELECT 'unmapped',d.id::text,d.name,CASE WHEN d.service_id IS NULL THEN 'issue' ELSE 'ok' END,'unmapped','deployment' FROM local_deps d WHERE EXISTS(SELECT 1 FROM env)
 UNION ALL SELECT 'snapshot_relation',id::text,name,status,reason,'ci' FROM snapshot_candidates
 UNION ALL SELECT 'snapshot_relation',concat(sc.scope_key,':',p.source_resource_id,':',p.target_resource_id),p.source_resource_id,
   CASE WHEN p.run_id=sc.run_id THEN 'issue' ELSE 'unknown' END,
   CASE WHEN p.run_id=sc.run_id THEN p.reason ELSE 'incomplete' END,'observation'
 FROM ci_relation_pending p JOIN ci_relation_scopes sc ON (sc.organization_id,sc.scope_key)=(p.organization_id,p.scope_key)
 WHERE p.organization_id=$1 AND sc.rule='snapshot_source_disk' AND NOT EXISTS(SELECT 1 FROM assets a WHERE a.id=p.src_ci_id)
 AND ($2::uuid IS NULL OR EXISTS(SELECT 1 FROM ci_types t WHERE t.id=$2 AND t.name='cloud_snapshot' AND t.organization_id IS NULL))
 AND ($3::uuid IS NULL OR sc.account_id=$3) AND ($4::text IS NULL OR sc.region=$4)
 UNION ALL SELECT 'cardinality',concat(cf.definition_id,':',cf.side,':',cf.ci_id),c.name,'issue',cf.side,'conflict' FROM ci_relation_cardinality_conflicts cf
 JOIN candidates c ON c.id=cf.ci_id WHERE cf.organization_id=$1
)
