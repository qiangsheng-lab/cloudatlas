WITH RECURSIVE roots AS MATERIALIZED (
 SELECT b.ci_id FROM service_cis b JOIN cis c ON c.id=b.ci_id AND c.organization_id=$4 AND c.deleted_at IS NULL WHERE b.service_id=$3
 UNION SELECT b.ci_id FROM workspace_deployment_assets b JOIN cis c ON c.id=b.ci_id AND c.deleted_at IS NULL
 JOIN cloud_accounts a ON (a.id,a.organization_id)=(c.cloud_account_id,c.organization_id) AND a.workspace_id=$1 AND a.deleted_at IS NULL
 WHERE (b.workspace_id,b.deployment_id)=($1,$3)
), scopes AS (SELECT DISTINCT c.organization_id org FROM roots r JOIN cis c ON c.id=r.ci_id),
assets AS MATERIALIZED (SELECT c.id,c.organization_id,c.ci_type_id,c.parent_ci_id,c.name,c.display_name,c.cloud_account_id FROM cis c
 JOIN scopes s ON s.org=c.organization_id WHERE c.deleted_at IS NULL),
foreign_roots AS (SELECT b.ci_id FROM service_cis b JOIN services d ON d.id=b.service_id AND d.deleted_at IS NULL JOIN scopes s ON s.org=d.organization_id
 UNION SELECT ci_id FROM workspace_deployment_assets WHERE workspace_id=$1),
allowed_routes AS MATERIALIZED (SELECT edge_id FROM cmdb_authorized_routes($4) WHERE deployment_id=$3),
edges AS (
 SELECT a.src_ci_id src,a.dst_ci_id dst,k.is_directional directed FROM ci_instance_associations a
 JOIN assets s ON s.id=a.src_ci_id AND s.organization_id=a.organization_id JOIN assets d ON d.id=a.dst_ci_id AND d.organization_id=a.organization_id
 JOIN ci_object_associations m ON m.id=a.object_association_id AND m.src_ci_type_id=s.ci_type_id AND m.dst_ci_type_id=d.ci_type_id
 JOIN ci_association_kinds k ON k.id=m.association_kind_id
 WHERE (m.organization_id IS NULL OR m.organization_id=a.organization_id) AND (k.organization_id IS NULL OR k.organization_id=a.organization_id)
 AND (k.name<>'registered_backend' OR EXISTS(SELECT FROM allowed_routes p WHERE p.edge_id=a.id))
), arcs AS (SELECT src,dst FROM edges UNION ALL SELECT dst,src FROM edges WHERE NOT directed UNION ALL
 SELECT p.id,c.id FROM assets c JOIN assets p ON p.id=c.parent_ci_id AND p.organization_id=c.organization_id),
walk(id,depth) AS (SELECT ci_id,0 FROM roots UNION SELECT a.dst,w.depth+1 FROM walk w JOIN arcs a ON a.src=w.id WHERE w.depth<$5
 AND (EXISTS(SELECT FROM roots r WHERE r.ci_id=a.dst) OR NOT EXISTS(SELECT FROM foreign_roots f WHERE f.ci_id=a.dst))),
reached AS (SELECT id,min(depth) depth FROM walk GROUP BY id), matches AS (
 SELECT a.id,coalesce(nullif(a.display_name,''),a.name) name,t.name AS ci_type,r.depth,c.name AS source_account,CASE WHEN c.id IS NOT NULL THEN coalesce(pool.name,local_pool.name) END AS pool_name,
 EXISTS(SELECT FROM workspace_deployment_assets x WHERE (x.workspace_id,x.deployment_id,x.ci_id)=($1,$3,a.id)) AS explicit_binding
 FROM reached r JOIN assets a USING(id) JOIN ci_types t ON t.id=a.ci_type_id
 LEFT JOIN (SELECT c.* FROM workspace_accounts($1,$2) v JOIN cloud_accounts c ON c.id=v.account_id) c ON c.id=a.cloud_account_id
 LEFT JOIN cmdb_host_placements hp ON hp.ci_id=a.id AND hp.organization_id=a.organization_id
 LEFT JOIN workspace_ci_pool_entries ip ON ip.ci_id=a.id AND ip.organization_id=a.organization_id
 LEFT JOIN cmdb_host_directories local_pool ON local_pool.id=coalesce(hp.directory_id,ip.directory_id) AND local_pool.organization_id=a.organization_id
 LEFT JOIN workspace_resource_pools pool ON pool.id=local_pool.workspace_pool_id AND pool.workspace_id=$1
 WHERE strpos(lower(concat_ws(' ',a.name,a.display_name,t.name)),lower($6))>0
)
SELECT count(*),coalesce((SELECT jsonb_agg(to_jsonb(p) ORDER BY depth,lower(name),id) FROM (SELECT * FROM matches ORDER BY depth,lower(name),id LIMIT $7 OFFSET $8)p),'[]') FROM matches
