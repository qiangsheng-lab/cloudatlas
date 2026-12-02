WITH visible_service AS MATERIALIZED (
    SELECT service_id, product_id FROM workspace_catalog_access($1,$2) WHERE service_id=$3
), gateways AS MATERIALIZED (
    SELECT d.deployment_id, d.org_id, workload.id AS workload_id, workload.ci_type_id AS workload_type_id,
           ingress.id AS ingress_id,
           trim(ingress.cloud_region) AS region,
           coalesce(env.bk_set_env, CASE org_scope.environment WHEN 'pre' THEN 2 WHEN 'prod' THEN 3 END) AS environment,
           jsonb_build_object(
               'deployment_id', d.deployment_id, 'name', coalesce(nullif(s.display_name,''),s.name),
               'region', trim(ingress.cloud_region),
               'ingress', jsonb_build_object('id', ingress.id, 'name', coalesce(nullif(ingress.display_name,''),ingress.name))
           ) AS endpoint
    FROM visible_service v JOIN workspace_deployment_access($1,$2) d USING(service_id)
    JOIN services s ON s.id=d.deployment_id
    LEFT JOIN workspace_environments org_scope ON (org_scope.workspace_id,org_scope.organization_id)=($1,d.org_id)
    LEFT JOIN cmdb_cluster_slots slot ON (slot.organization_id,slot.deployment_id)=(d.org_id,d.deployment_id)
    LEFT JOIN cmdb_cluster_instances env ON (env.organization_id,env.id,env.product_id)=(d.org_id,slot.instance_id,v.product_id)
    JOIN service_cis members ON members.service_id=d.deployment_id
    JOIN cis workload ON (workload.organization_id,workload.id)=(d.org_id,members.ci_id) AND workload.deleted_at IS NULL
    JOIN ci_types wt ON wt.id=workload.ci_type_id AND wt.is_builtin AND wt.name='k8s_workload'
    JOIN service_cis inputs ON inputs.service_id=d.deployment_id AND inputs.role='ingress'
    JOIN cis ingress ON (ingress.organization_id,ingress.id)=(d.org_id,inputs.ci_id) AND ingress.deleted_at IS NULL
    JOIN ci_types it ON it.id=ingress.ci_type_id AND it.is_builtin AND it.name='cloud_lb'
    WHERE nullif(trim(ingress.cloud_region),'') IS NOT NULL
), paths AS (
    SELECT edge.id, source.region AS from_region, target.region AS to_region,
           count(*) OVER (PARTITION BY edge.id) AS matches,
           jsonb_build_object(
               'id', edge.id, 'environment', coalesce(source.environment,target.environment),
               'source', source.endpoint, 'target', target.endpoint,
               'evidence', edge.meta #>> '{gateway_route,evidence}'
           ) AS path
    FROM gateways source
    JOIN ci_instance_associations edge ON (edge.organization_id,edge.src_ci_id)=(source.org_id,source.workload_id)
    JOIN gateways target ON (target.org_id,target.workload_id)=(edge.organization_id,edge.dst_ci_id)
    JOIN ci_object_associations model ON (model.id,model.src_ci_type_id,model.dst_ci_type_id)=
        (edge.object_association_id,source.workload_type_id,target.workload_type_id)
        AND (model.organization_id IS NULL OR model.organization_id=edge.organization_id)
    JOIN ci_association_kinds kind ON kind.id=model.association_kind_id AND kind.name='forwards_to' AND kind.is_directional
        AND (kind.organization_id IS NULL OR kind.organization_id=edge.organization_id)
    WHERE edge.source='user' AND source.deployment_id<>target.deployment_id AND source.region<>target.region
      AND (source.environment IS NULL OR target.environment IS NULL OR source.environment=target.environment)
      AND source.ingress_id::text = edge.meta #>> '{gateway_route,source_ingress_id}'
      AND target.ingress_id::text = edge.meta #>> '{gateway_route,target_ingress_id}'
      AND coalesce(edge.meta #>> '{gateway_route,source_deployment_id}',source.deployment_id::text)=source.deployment_id::text
      AND coalesce(edge.meta #>> '{gateway_route,target_deployment_id}',target.deployment_id::text)=target.deployment_id::text
      AND jsonb_typeof(edge.meta #> '{gateway_route,evidence}')='string'
      AND nullif(trim(edge.meta #>> '{gateway_route,evidence}'),'') IS NOT NULL
)
SELECT coalesce((SELECT jsonb_agg(path ORDER BY from_region,to_region,id) FROM paths WHERE matches=1),'[]'::jsonb)
FROM visible_service
