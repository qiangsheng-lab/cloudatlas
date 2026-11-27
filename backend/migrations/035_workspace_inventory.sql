-- The workspace is the read boundary. A Set describes deployment environment;
-- account summary grants and legacy storage partitions do not imply inventory access.
CREATE FUNCTION workspace_storage_orgs(w uuid) RETURNS TABLE(org_id uuid)
LANGUAGE sql STABLE AS $$
    SELECT organization_id FROM workspace_environments WHERE workspace_id=w
    UNION SELECT organization_id FROM workspace_inventory_scopes WHERE workspace_id=w
$$;

CREATE FUNCTION workspace_inventory_deployments(w uuid,u uuid,business uuid,logical uuid,environment smallint)
RETURNS TABLE(deployment_id uuid,service_id uuid,org_id uuid,product_id uuid)
LANGUAGE sql STABLE AS $$
    SELECT a.deployment_id,a.service_id,a.org_id,a.product_id
    FROM workspace_deployment_access(w,u) a
    WHERE (business IS NULL OR a.product_id=business) AND (logical IS NULL OR a.service_id=logical)
      AND (environment IS NULL OR EXISTS (
          SELECT FROM cmdb_cluster_slots m JOIN cmdb_cluster_instances s
            ON (s.organization_id,s.id)=(m.organization_id,m.instance_id)
          WHERE (m.organization_id,m.deployment_id)=(a.org_id,a.deployment_id)
            AND s.product_id=a.product_id AND s.bk_set_env=environment))
$$;

CREATE FUNCTION workspace_inventory_bindings(w uuid)
RETURNS TABLE(deployment_id uuid,ci_id uuid,role text)
LANGUAGE sql STABLE AS $$
    SELECT d.id,c.id,coalesce(b.role,'')
    FROM workspace_storage_orgs(w) o JOIN services d ON d.organization_id=o.org_id AND d.deleted_at IS NULL
    JOIN service_cis b ON b.service_id=d.id JOIN cis c ON (c.id,c.organization_id)=(b.ci_id,d.organization_id) AND c.deleted_at IS NULL
    UNION
    SELECT d.id,c.id,'' FROM workspace_deployment_assets b JOIN services d ON d.id=b.deployment_id AND d.deleted_at IS NULL
    JOIN cis c ON c.id=b.ci_id AND c.deleted_at IS NULL
    JOIN cloud_accounts a ON (a.id,a.organization_id)=(c.cloud_account_id,c.organization_id) AND a.workspace_id=w AND a.deleted_at IS NULL
    WHERE b.workspace_id=w AND NOT EXISTS (SELECT FROM service_cis native WHERE (native.service_id,native.ci_id)=(b.deployment_id,b.ci_id))
$$;

CREATE FUNCTION workspace_inventory_edges(w uuid)
RETURNS TABLE(edge_id uuid,org_id uuid,src uuid,dst uuid,channel text,relation text,kind text,label text,directed boolean)
LANGUAGE sql STABLE AS $$
    SELECT a.id,a.organization_id,s.id,d.id,'association',m.id::text,k.name::text,k.display_name::text,k.is_directional
    FROM workspace_storage_orgs(w) o JOIN ci_instance_associations a ON a.organization_id=o.org_id
    JOIN cis s ON (s.id,s.organization_id)=(a.src_ci_id,o.org_id) AND s.deleted_at IS NULL
    JOIN cis d ON (d.id,d.organization_id)=(a.dst_ci_id,o.org_id) AND d.deleted_at IS NULL
    JOIN ci_object_associations m ON (m.id,m.src_ci_type_id,m.dst_ci_type_id)=(a.object_association_id,s.ci_type_id,d.ci_type_id)
        AND (m.organization_id IS NULL OR m.organization_id=o.org_id)
    JOIN ci_association_kinds k ON k.id=m.association_kind_id AND (k.organization_id IS NULL OR k.organization_id=o.org_id)
    UNION ALL
    SELECT c.id,o.org_id,p.id,c.id,'parent','parent','parent','Parent of',true
    FROM workspace_storage_orgs(w) o JOIN cis c ON c.organization_id=o.org_id AND c.deleted_at IS NULL
    JOIN cis p ON p.id=c.parent_ci_id AND p.organization_id=o.org_id AND p.deleted_at IS NULL
$$;

CREATE FUNCTION workspace_inventory_assets(w uuid,u uuid,business uuid,logical uuid,environment smallint)
RETURNS TABLE(ci_id uuid,local_org uuid,inventory_access boolean)
LANGUAGE sql STABLE ROWS 1000 SET search_path=pg_catalog,public AS $$
WITH RECURSIVE full_orgs AS MATERIALIZED (
    SELECT o.org_id FROM workspace_storage_orgs(w) o JOIN organization_members m ON (m.organization_id,m.user_id)=(o.org_id,u)
    WHERE NOT EXISTS (SELECT FROM cmdb_business_readers r WHERE (r.organization_id,r.user_id)=(o.org_id,u))
), managed AS MATERIALIZED (SELECT account_id FROM workspace_accounts(w,u) WHERE can_manage),
eligible AS MATERIALIZED (SELECT * FROM workspace_inventory_deployments(w,u,business,logical,environment)),
bindings AS MATERIALIZED (SELECT * FROM workspace_inventory_bindings(w)),
roots AS MATERIALIZED (
    SELECT DISTINCT b.ci_id,b.deployment_id FROM bindings b JOIN eligible d USING(deployment_id) JOIN cis c ON c.id=b.ci_id
    WHERE business IS NOT NULL OR logical IS NOT NULL OR environment IS NOT NULL OR NOT EXISTS (SELECT FROM full_orgs f WHERE f.org_id=c.organization_id)
), edges AS MATERIALIZED (SELECT * FROM workspace_inventory_edges(w) WHERE EXISTS (SELECT FROM roots)),
arcs AS (SELECT src,dst,CASE WHEN kind='registered_backend' THEN edge_id END proof FROM edges UNION ALL
         SELECT dst,src,CASE WHEN kind='registered_backend' THEN edge_id END FROM edges WHERE NOT directed),
proofs AS MATERIALIZED (
    SELECT t.deployment_id,t.edge_id FROM (SELECT DISTINCT org_id FROM eligible) o CROSS JOIN LATERAL cmdb_authorized_routes(o.org_id) t
    JOIN (SELECT DISTINCT deployment_id FROM roots) r ON r.deployment_id=t.deployment_id
), walk(ci_id,deployment_id,depth) AS (
    SELECT ci_id,deployment_id,0 FROM roots UNION
    SELECT a.dst,v.deployment_id,v.depth+1 FROM walk v JOIN arcs a ON a.src=v.ci_id
    WHERE v.depth<4 AND (a.proof IS NULL OR EXISTS(SELECT FROM proofs p WHERE (p.deployment_id,p.edge_id)=(v.deployment_id,a.proof)))
      AND (NOT EXISTS(SELECT FROM bindings b WHERE b.ci_id=a.dst) OR EXISTS(SELECT FROM roots r WHERE (r.ci_id,r.deployment_id)=(a.dst,v.deployment_id)))
), reached AS (SELECT DISTINCT walk.ci_id FROM walk),
assets AS (
    SELECT c.id,f.org_id,m.account_id,r.ci_id linked
    FROM workspace_storage_orgs(w) o JOIN cis c ON c.organization_id=o.org_id AND c.deleted_at IS NULL
    LEFT JOIN full_orgs f USING(org_id) LEFT JOIN managed m ON m.account_id=c.cloud_account_id LEFT JOIN reached r ON r.ci_id=c.id
)
SELECT id,org_id,(org_id IS NOT NULL OR account_id IS NOT NULL) FROM assets
WHERE linked IS NOT NULL OR (business IS NULL AND logical IS NULL AND environment IS NULL AND (org_id IS NOT NULL OR account_id IS NOT NULL))
$$;
