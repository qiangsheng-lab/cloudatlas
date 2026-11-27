-- Account collection readers can see CIs observed by their source account.
-- Manual CIs and business-filtered perspectives keep their existing access paths.
CREATE OR REPLACE FUNCTION workspace_inventory_assets(
    w uuid, u uuid, business uuid, logical uuid, environment smallint
) RETURNS TABLE(ci_id uuid, local_org uuid, inventory_access boolean)
LANGUAGE sql STABLE ROWS 1000 SET search_path=pg_catalog,public AS $$
WITH RECURSIVE full_orgs AS MATERIALIZED (
    SELECT o.org_id FROM workspace_storage_orgs(w) o
    JOIN organization_members m ON (m.organization_id,m.user_id)=(o.org_id,u)
    WHERE NOT EXISTS (
        SELECT FROM cmdb_business_readers r WHERE (r.organization_id,r.user_id)=(o.org_id,u)
    )
), readable_accounts AS MATERIALIZED (
    SELECT account_id,can_manage FROM workspace_accounts(w,u)
), eligible AS MATERIALIZED (
    SELECT * FROM workspace_inventory_deployments(w,u,business,logical,environment)
), bindings AS MATERIALIZED (
    SELECT * FROM workspace_inventory_bindings(w)
), roots AS MATERIALIZED (
    SELECT DISTINCT b.ci_id,b.deployment_id FROM bindings b
    JOIN eligible d USING(deployment_id) JOIN cis c ON c.id=b.ci_id
    WHERE business IS NOT NULL OR logical IS NOT NULL OR environment IS NOT NULL
        OR NOT EXISTS (SELECT FROM full_orgs f WHERE f.org_id=c.organization_id)
), edges AS MATERIALIZED (
    SELECT * FROM workspace_inventory_edges(w) WHERE EXISTS (SELECT FROM roots)
), arcs AS (
    SELECT src,dst,CASE WHEN kind='registered_backend' THEN edge_id END proof FROM edges
    UNION ALL
    SELECT dst,src,CASE WHEN kind='registered_backend' THEN edge_id END FROM edges WHERE NOT directed
), proofs AS MATERIALIZED (
    SELECT t.deployment_id,t.edge_id FROM (SELECT DISTINCT org_id FROM eligible) o
    CROSS JOIN LATERAL cmdb_authorized_routes(o.org_id) t
    JOIN (SELECT DISTINCT deployment_id FROM roots) r ON r.deployment_id=t.deployment_id
), walk(ci_id,deployment_id,depth) AS (
    SELECT ci_id,deployment_id,0 FROM roots
    UNION
    SELECT a.dst,v.deployment_id,v.depth+1 FROM walk v JOIN arcs a ON a.src=v.ci_id
    WHERE v.depth<4
        AND (a.proof IS NULL OR EXISTS (
            SELECT FROM proofs p WHERE (p.deployment_id,p.edge_id)=(v.deployment_id,a.proof)
        ))
        AND (NOT EXISTS (SELECT FROM bindings b WHERE b.ci_id=a.dst) OR EXISTS (
            SELECT FROM roots r WHERE (r.ci_id,r.deployment_id)=(a.dst,v.deployment_id)
        ))
), reached AS (SELECT DISTINCT walk.ci_id FROM walk),
assets AS (
    SELECT c.id,f.org_id,a.account_id,r.ci_id AS linked
    FROM workspace_storage_orgs(w) o JOIN cis c ON c.organization_id=o.org_id AND c.deleted_at IS NULL
    LEFT JOIN full_orgs f USING(org_id)
    LEFT JOIN readable_accounts a ON a.account_id=c.cloud_account_id AND (
        a.can_manage OR c.discovered_at IS NOT NULL OR EXISTS (
            -- Older discovery rows may only have the resource-to-CI link.
            SELECT FROM resources source
            WHERE (source.organization_id,source.cloud_account_id,source.ci_id) =
                  (c.organization_id,c.cloud_account_id,c.id)
        )
    )
    LEFT JOIN reached r ON r.ci_id=c.id
)
SELECT id,org_id,(org_id IS NOT NULL OR account_id IS NOT NULL) FROM assets
WHERE linked IS NOT NULL OR (business IS NULL AND logical IS NULL AND environment IS NULL
    AND (org_id IS NOT NULL OR account_id IS NOT NULL))
$$;
