-- A stable service instance is one expected process key on one bound host and deployment.
WITH endpoints AS (
 SELECT 'old' AS side,d.id deployment_id,c.id host,p.def->>'key' AS key,p.def
 FROM services d JOIN service_deployment_revisions pin ON (pin.organization_id,pin.deployment_id)=(d.organization_id,d.id)
 JOIN service_template_revisions r ON (r.organization_id,r.id)=(pin.organization_id,pin.revision_id)
 CROSS JOIN LATERAL jsonb_array_elements(coalesce(r.snapshot->'processes','[]')) p(def)
 JOIN service_cis sc ON sc.service_id=d.id JOIN cis c ON c.id=sc.ci_id AND c.organization_id=d.organization_id AND c.deleted_at IS NULL
 JOIN ci_types ct ON ct.id=c.ci_type_id AND ct.deleted_at IS NULL AND ct.name IN('cloud_instance','k8s_node','on_prem_server')
 WHERE d.organization_id=$1 AND d.id=$2 AND d.deleted_at IS NULL
 UNION ALL
 SELECT 'new',d.id,c.id,p.def->>'key',p.def
 FROM services d JOIN service_template_revisions r ON r.organization_id=d.organization_id AND r.id=$4
 CROSS JOIN LATERAL jsonb_array_elements(coalesce(r.snapshot->'processes','[]')) p(def)
 JOIN service_cis sc ON sc.service_id=d.id JOIN cis c ON c.id=sc.ci_id AND c.organization_id=d.organization_id AND c.deleted_at IS NULL
 JOIN ci_types ct ON ct.id=c.ci_type_id AND ct.deleted_at IS NULL AND ct.name IN('cloud_instance','k8s_node','on_prem_server')
 WHERE d.organization_id=$1 AND d.id=$3 AND d.deleted_at IS NULL
), unchanged AS (
 SELECT deployment_id,host,key FROM endpoints GROUP BY deployment_id,host,key HAVING count(DISTINCT side)=2 AND count(DISTINCT def)=1
), affected AS (
 SELECT DISTINCT deployment_id,host,key FROM endpoints EXCEPT SELECT * FROM unchanged)
SELECT count(*) FROM affected
