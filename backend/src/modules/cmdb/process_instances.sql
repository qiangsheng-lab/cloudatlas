WITH deployment AS(
 SELECT d.id,r.id revision_id,r.revision,coalesce(r.snapshot->'processes','[]') definitions FROM services d
 LEFT JOIN service_deployment_revisions p ON p.organization_id=d.organization_id AND p.deployment_id=d.id
 LEFT JOIN service_template_revisions r ON r.organization_id=d.organization_id AND r.id=p.revision_id
 WHERE d.organization_id=$1 AND d.id=$2 AND d.deleted_at IS NULL
), hosts AS (
 SELECT sc.ci_id,c.name,coalesce(nullif(c.display_name,''),c.name) display_name FROM deployment d JOIN service_cis sc ON sc.service_id=d.id
 JOIN cis c ON c.id=sc.ci_id AND c.organization_id=$1 AND c.deleted_at IS NULL JOIN ci_types t ON t.id=c.ci_type_id AND t.deleted_at IS NULL
 WHERE t.name IN('cloud_instance','k8s_node','on_prem_server') AND (t.organization_id=$1 OR t.organization_id IS NULL)
), candidates AS(
 SELECT h.ci_id,h.name,h.display_name,p.def FROM hosts h CROSS JOIN deployment d CROSS JOIN LATERAL jsonb_array_elements(d.definitions) p(def)
), paged AS (
 SELECT * FROM candidates ORDER BY lower(display_name),ci_id,def->>'key' LIMIT $3 OFFSET $4
), rows AS(
 SELECT concat(($2::uuid)::text,'/',p.ci_id,'/',p.def->>'key') AS instance_id,p.ci_id,p.display_name,p.def AS expected, o.observed_at,o.report_id,o.key_fingerprint,CASE WHEN current_schema()='cmdb_scoped' THEN observed.permitted ELSE observed.listeners END AS actual,
 CASE WHEN o.report_id IS NULL THEN 'unreported' WHEN o.observed_at < now()-interval '24 hours' THEN 'stale'
 WHEN observed.exact THEN 'matched' WHEN NOT o.complete THEN 'partial' WHEN jsonb_array_length(observed.listeners)>0 THEN 'mismatch' ELSE 'absent' END status
 FROM paged p LEFT JOIN LATERAL(SELECT * FROM cmdb_process_observations o WHERE o.organization_id=$1 AND o.ci_id=p.ci_id ORDER BY observed_at DESC,received_at DESC,report_id LIMIT 1)o ON true
 CROSS JOIN LATERAL(SELECT coalesce(jsonb_agg(v ORDER BY v->>'address',v->>'port',v->>'pid'),'[]') listeners,
 coalesce(jsonb_agg(v ORDER BY v->>'pid') FILTER(WHERE v->>'protocol'=p.def->>'protocol' AND v->>'port'=p.def->>'port' AND (p.def->>'address'='*' OR v->>'address'=p.def->>'address')),'[]') permitted,
 bool_or(v->>'protocol'=p.def->>'protocol' AND v->>'port'=p.def->>'port' AND (p.def->>'address'='*' OR v->>'address'=p.def->>'address')) exact
 FROM jsonb_array_elements(coalesce(o.listeners,'[]')) v WHERE v->>'binary'=p.def->>'binary') observed
)
SELECT (SELECT count(*) FROM candidates),jsonb_build_object('revision',d.revision,'revision_id',d.revision_id,'hosts',(SELECT count(*) FROM hosts),'definitions',jsonb_array_length(d.definitions),
'items',(SELECT coalesce(jsonb_agg(to_jsonb(r) ORDER BY lower(r.display_name),r.ci_id,r.expected->>'key'),'[]') FROM rows r)) FROM deployment d
