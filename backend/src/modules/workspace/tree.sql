WITH visible AS MATERIALIZED (SELECT * FROM workspace_catalog_access($1,$2)), deployments AS (
 SELECT a.deployment_id AS id,a.service_id,d.name,coalesce(nullif(d.display_name,''),d.name) AS display_name,
 i.id AS set_id,i.name AS set_name,i.bk_set_env,CASE WHEN i.id IS NOT NULL THEN m.module_key END AS module_key,
 CASE WHEN a.local_read THEN a.org_id END AS local_org,
 CASE WHEN a.local_read AND workspace_environment_manager(a.org_id,$2,true) THEN m.instance_id END AS binding_set_id,
 CASE WHEN a.local_read AND workspace_environment_manager(a.org_id,$2,true) THEN original.name END AS binding_set_name,
 CASE WHEN a.local_read AND workspace_environment_manager(a.org_id,$2,true) THEN m.module_key END AS binding_module
 FROM workspace_deployment_access($1,$2) a JOIN services d ON d.id=a.deployment_id
 LEFT JOIN cmdb_cluster_slots m ON m.organization_id=a.org_id AND m.deployment_id=d.id
 LEFT JOIN cmdb_cluster_instances original ON original.id=m.instance_id
 LEFT JOIN cmdb_cluster_instances i ON i.id=m.instance_id AND i.organization_id=m.organization_id AND i.product_id=a.product_id
), products AS (
 SELECT p.id,p.name,EXISTS(
     SELECT FROM resource_project_details u JOIN workspace_expense_accounts($1,$2) financial ON financial.id=u.cloud_account_id
     JOIN resources r ON r.id=u.resource_id AND r.resource_type='rds_instance' AND r.active
     WHERE u.workspace_id=$1 AND u.product_id=p.id
 ) AS has_rds,EXISTS(SELECT FROM workspace_product_readers g WHERE (g.workspace_id,g.product_id,g.user_id)=($1,p.id,$2)) AS full_business
 FROM workspace_products p WHERE p.workspace_id=$1 AND (EXISTS(SELECT FROM visible s WHERE s.product_id=p.id)
 OR EXISTS(SELECT FROM workspace_product_readers g WHERE (g.workspace_id,g.product_id,g.user_id)=($1,p.id,$2))
 OR EXISTS(SELECT FROM workspace_organizations e JOIN organization_members m USING(organization_id)
 WHERE e.workspace_id=$1 AND m.user_id=$2 AND (NOT EXISTS(SELECT FROM cmdb_business_readers b WHERE b.organization_id=e.organization_id AND b.user_id=$2)
 OR EXISTS(SELECT FROM cmdb_business_grants g WHERE g.organization_id=e.organization_id AND g.user_id=$2 AND
 ((g.dimension='product' AND g.subject_id=p.id) OR (g.dimension='team' AND g.subject_id=p.team_id))))))
), catalog AS (
 SELECT v.service_id AS id,v.product_id,s.application_id,s.name,s.code,a.name AS application_name FROM visible v
 JOIN workspace_catalog_services s ON s.id=v.service_id AND s.workspace_id=$1 LEFT JOIN workspace_applications a ON (a.workspace_id,a.id)=(s.workspace_id,s.application_id)
)
SELECT jsonb_build_object('products',coalesce((SELECT jsonb_agg(to_jsonb(p) ORDER BY name,id) FROM products p),'[]'),
 'services',coalesce((SELECT jsonb_agg(to_jsonb(s) ORDER BY name,id) FROM catalog s),'[]'),
 'deployments',coalesce((SELECT jsonb_agg(to_jsonb(d) ORDER BY display_name,id) FROM deployments d),'[]'),
 'can_grant',workspace_access_admin($1,$2))
