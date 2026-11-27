WITH env AS (SELECT workspace_id FROM workspace_environments WHERE organization_id=$1),
biz AS (
 SELECT a.id,a.name FROM workspace_applications a JOIN env USING(workspace_id)
 UNION ALL SELECT o.id,o.name FROM organizations o WHERE o.id=$1 AND NOT EXISTS(SELECT FROM env)
), modules AS (
 SELECT d.id,coalesce(nullif(d.display_name,''),d.name) AS name,
 CASE WHEN EXISTS(SELECT FROM env) THEN l.application_id ELSE $1 END AS business_id,
 tr.template_id
 FROM services d LEFT JOIN workspace_service_deployments m ON m.deployment_id=d.id AND m.organization_id=$1
 LEFT JOIN workspace_services l ON l.id=m.catalog_service_id AND l.workspace_id=m.workspace_id
 LEFT JOIN service_deployment_revisions dr ON dr.organization_id=$1 AND dr.deployment_id=d.id
 LEFT JOIN service_template_revisions tr ON tr.id=dr.revision_id AND tr.organization_id=$1
 WHERE d.organization_id=$1 AND d.deleted_at IS NULL
), host_types AS (
 SELECT t.id,t.display_name AS name FROM ci_types t WHERE t.deleted_at IS NULL AND t.organization_id IS NULL AND t.is_builtin AND t.name IN ('cloud_instance','on_prem_server','k8s_node')
), hosts AS (
 SELECT c.id,c.ci_type_id,coalesce(nullif(c.display_name,''),c.name) AS name,c.cloud_resource_id,c.meta,
 coalesce(p.stage,CASE WHEN EXISTS(SELECT 1 FROM service_cis b JOIN modules d ON d.id=b.service_id WHERE b.ci_id=c.id) THEN 'legacy' ELSE 'public' END) AS stage,
 p.directory_id,p.business_id,p.deployment_id,p.managed_binding_id,coalesce(p.version,0) AS version
 FROM cis c JOIN host_types t ON t.id=c.ci_type_id LEFT JOIN cmdb_host_placements p ON p.ci_id=c.id AND p.organization_id=$1
 WHERE c.organization_id=$1 AND c.deleted_at IS NULL
)
