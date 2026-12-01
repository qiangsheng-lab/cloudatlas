, deployments AS MATERIALIZED (SELECT * FROM workspace_inventory_deployments($1,$2,$3,$4,$5)),
endpoints AS MATERIALIZED (
 SELECT e.channel,e.relation,e.kind,e.label,e.directed,s.type_id::text source,t.type_id::text target,
        s.id source_id,s.name source_name,t.id target_id,t.name target_name,e.edge_id,e.org_id,
        e.kind='registered_backend' AND NOT (s.inventory_access AND t.inventory_access
          AND $3::uuid IS NULL AND $4::uuid IS NULL AND $5::smallint IS NULL) AS needs_proof
 FROM workspace_inventory_edges($1) e JOIN assets s ON s.id=e.src JOIN assets t ON t.id=e.dst
 WHERE $10::uuid IS NULL OR e.src=$10 OR e.dst=$10
), proof_orgs AS MATERIALIZED (SELECT DISTINCT org_id FROM endpoints WHERE needs_proof),
proofs AS MATERIALIZED (
 SELECT DISTINCT t.edge_id FROM proof_orgs o CROSS JOIN LATERAL cmdb_authorized_routes(o.org_id) t
 JOIN deployments d ON d.deployment_id=t.deployment_id
), links AS (
 SELECT e.channel,e.relation,e.kind,e.label,e.directed,e.source,e.target,e.source_id,e.source_name,e.target_id,e.target_name
 FROM endpoints e WHERE NOT e.needs_proof OR e.edge_id IN(SELECT edge_id FROM proofs)
 UNION ALL
 SELECT DISTINCT 'service',b.role,'service',b.role,true,'services',a.type_id::text,
        d.service_id,s.name,a.id,a.name
 FROM deployments d JOIN workspace_inventory_bindings($1) b USING(deployment_id)
 JOIN assets a ON a.id=b.ci_id JOIN workspace_catalog_services s ON (s.workspace_id,s.id)=($1,d.service_id)
 WHERE $10::uuid IS NULL OR a.id=$10
)
