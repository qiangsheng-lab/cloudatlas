WITH visible_accounts AS MATERIALIZED (
 SELECT a.id,a.name FROM workspace_accounts($1,$2) v JOIN cloud_accounts a ON a.id=v.account_id
), assets AS MATERIALIZED (
 SELECT c.id,coalesce(nullif(c.display_name,''),c.name) AS name,
        t.id AS type_id,t.name AS type_key,t.display_name AS type_name,t.is_builtin,
        cl.name AS classification,CASE WHEN v.inventory_access THEN c.lifecycle_state::text END AS lifecycle, CASE WHEN v.inventory_access THEN c.cloud_region END AS region,
        a.id AS account_id,a.name AS account_name,v.local_org,v.inventory_access
 FROM workspace_inventory_assets($1,$2,$3,$4,$5) v JOIN cis c ON c.id=v.ci_id
 JOIN ci_types t ON t.id=c.ci_type_id AND (t.organization_id IS NULL OR t.organization_id=c.organization_id)
 LEFT JOIN ci_classifications cl ON cl.id=t.classification_id AND (cl.organization_id IS NULL OR cl.organization_id=c.organization_id)
 LEFT JOIN visible_accounts a ON a.id=c.cloud_account_id
 WHERE ($6::uuid IS NULL OR a.id=$6) AND ($7::uuid IS NULL OR t.id=$7)
   AND ($8='' OR strpos(lower(concat_ws(' ',c.display_name,c.name,t.name,c.id::text)),lower($8))>0)
   AND ($9::uuid IS NULL OR c.id=$9)
)
