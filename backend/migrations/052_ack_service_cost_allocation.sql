-- Link Alibaba ACK costs with exact cluster and ECS instance identifiers.
-- Missing, ambiguous, directly assigned and idle costs remain outside workload totals.
CREATE VIEW service_cost_ack_clusters AS
SELECT k.id AS cluster_id,k.organization_id,k.cloud_account_id,k.name,k.meta->>'cluster_id' AS native_id,
       (k.created_at AT TIME ZONE 'Asia/Shanghai')::date AS observed_from,
       (k.last_synced_at AT TIME ZONE 'Asia/Shanghai')::date AS observed_through,
       GREATEST(k.total_vcpu,0)*1000 AS cpu_capacity_m,
       GREATEST(k.total_memory_gb,0)*1024 AS memory_capacity_mi
FROM k8s_clusters k
JOIN cloud_accounts a ON (a.id,a.organization_id)=(k.cloud_account_id,k.organization_id)
WHERE a.provider='alibaba' AND a.deleted_at IS NULL
  AND NULLIF(btrim(k.meta->>'cluster_id'),'') IS NOT NULL;

CREATE VIEW service_cost_ack_resource_ids AS
WITH candidates AS (
    SELECT c.cluster_id,c.organization_id,c.cloud_account_id,ids.resource_id AS cloud_resource_id,
           'control_plane'::text AS source_kind,c.observed_from,c.observed_through
    FROM service_cost_ack_clusters c
    CROSS JOIN LATERAL (VALUES (c.native_id),('ack:'||c.native_id)) ids(resource_id)
    UNION ALL
    SELECT c.cluster_id,c.organization_id,c.cloud_account_id,identity.instance_id,
           'worker',GREATEST(c.observed_from,(n.created_at AT TIME ZONE 'Asia/Shanghai')::date,identity.identity_from),
           LEAST(c.observed_through,(n.discovered_at AT TIME ZONE 'Asia/Shanghai')::date)
    FROM service_cost_ack_clusters c
    JOIN cis n ON (n.organization_id,n.cloud_account_id)=(c.organization_id,c.cloud_account_id)
              AND split_part(n.cloud_resource_id,'/',3)=c.name AND n.deleted_at IS NULL
              AND n.cloud_resource_id LIKE 'k8s/node/%'
    JOIN ci_types ty ON ty.id=n.ci_type_id AND ty.name='k8s_node'
    LEFT JOIN ci_network_k8s_identities observed ON
      (observed.organization_id,observed.account_id,observed.cluster_id,observed.ci_id)=
      (c.organization_id,c.cloud_account_id,c.native_id,n.id) AND observed.kind='node' AND observed.active
    CROSS JOIN LATERAL (
        SELECT CASE WHEN n.meta ? 'ecs_instance_id' THEN n.meta->>'ecs_instance_id'
                    ELSE observed.instance_id END AS instance_id,
               CASE WHEN jsonb_typeof(n.meta->'ecs_instance_created_at')='number'
                     AND (n.meta->>'ecs_instance_created_at')::double precision BETWEEN 0 AND 4102444800
                    THEN (to_timestamp((n.meta->>'ecs_instance_created_at')::double precision) AT TIME ZONE 'Asia/Shanghai')::date
                    WHEN n.meta ? 'ecs_instance_id' THEN (n.discovered_at AT TIME ZONE 'Asia/Shanghai')::date
               END AS identity_from
    ) identity
    WHERE identity.instance_id ~ '^i-[[:alnum:]-]+$'
      AND n.lifecycle_state='active'
)
SELECT x.organization_id,x.cloud_account_id,x.cloud_resource_id,x.source_kind,
       min(x.cluster_id::text)::uuid AS cluster_id,
       min(x.observed_from) AS observed_from,max(x.observed_through) AS observed_through
FROM candidates x
GROUP BY x.organization_id,x.cloud_account_id,x.cloud_resource_id,x.source_kind
HAVING count(DISTINCT x.cluster_id)=1;

-- Keep the cash ledger intact. Only direct cost after subscription adjustments
-- plus separately recognized prepayments enter the same service cost basis.
CREATE VIEW service_cost_ack_source_days AS
WITH amounts AS (
    SELECT r.cluster_id,r.organization_id,r.cloud_account_id,r.cloud_resource_id,r.source_kind,b.date,b.currency,b.cost
    FROM service_cost_ack_resource_ids r
    JOIN service_cost_direct_lines b ON (b.organization_id,b.cloud_account_id,b.cloud_resource_id)=
                                        (r.organization_id,r.cloud_account_id,r.cloud_resource_id)
    JOIN expenses e ON e.id=b.expense_id
    WHERE b.date BETWEEN r.observed_from AND r.observed_through
      AND ((r.source_kind='control_plane' AND e.service_name IN ('cs','csk','ack'))
           OR (r.source_kind='worker' AND e.service_name='ecs' AND e.resource_type='instance'))
      AND b.cost<>0
    UNION ALL
    SELECT r.cluster_id,r.organization_id,r.cloud_account_id,r.cloud_resource_id,r.source_kind,b.date,b.currency,b.cost
    FROM service_cost_ack_resource_ids r
    JOIN service_cost_amortized_lines b ON (b.organization_id,b.cloud_account_id,b.cloud_resource_id)=
                                           (r.organization_id,r.cloud_account_id,r.cloud_resource_id)
    WHERE b.date BETWEEN r.observed_from AND r.observed_through AND b.cost<>0
)
SELECT cluster_id,organization_id,cloud_account_id,date,btrim(currency) AS currency,
       sum(cost) AS cost,count(*) AS source_line_count,
       coalesce(sum(cost) FILTER (WHERE source_kind='control_plane'),0) AS control_plane_cost,
       coalesce(sum(cost) FILTER (WHERE source_kind='worker'),0) AS worker_cost
FROM amounts r
WHERE NOT EXISTS (
    SELECT FROM ci_finops_resource_ids i
    JOIN service_cis sc ON sc.ci_id=i.ci_id
    JOIN services s ON (s.id,s.organization_id)=(sc.service_id,i.organization_id) AND s.deleted_at IS NULL
    WHERE i.organization_id=r.organization_id AND (i.cloud_account_id IS NULL OR i.cloud_account_id=r.cloud_account_id)
      AND (i.cloud_resource_id=r.cloud_resource_id OR
           (r.source_kind='control_plane' AND i.cloud_resource_id='ack:'||r.cloud_resource_id))
)
GROUP BY cluster_id,organization_id,cloud_account_id,date,btrim(currency);

CREATE VIEW service_cost_ack_workload_requests AS
SELECT k.cluster_id,k.organization_id,k.cloud_account_id,c.id AS ci_id,
       GREATEST(k.observed_from,(c.created_at AT TIME ZONE 'Asia/Shanghai')::date) AS observed_from,
       LEAST(k.observed_through,(c.discovered_at AT TIME ZONE 'Asia/Shanghai')::date) AS observed_through,
       v.replicas*v.cpu_request_m AS cpu_request_m,v.replicas*v.memory_request_mi AS memory_request_mi,
       k.cpu_capacity_m,k.memory_capacity_mi
FROM service_cost_ack_clusters k
JOIN cis c ON (c.organization_id,c.cloud_account_id)=(k.organization_id,k.cloud_account_id)
          AND split_part(c.cloud_resource_id,'/',3)=k.name AND c.deleted_at IS NULL AND c.lifecycle_state='active'
          AND c.cloud_resource_id LIKE 'k8s/wl/%'
JOIN ci_types ty ON ty.id=c.ci_type_id AND ty.name='k8s_workload'
CROSS JOIN LATERAL (
    SELECT CASE WHEN jsonb_typeof(c.meta->'replicas')='number' THEN (c.meta->>'replicas')::numeric ELSE 0 END AS replicas,
           CASE WHEN jsonb_typeof(c.meta->'cpu_request_m')='number'
                THEN GREATEST(0,(c.meta->>'cpu_request_m')::numeric) ELSE 0 END AS cpu_request_m,
           CASE WHEN jsonb_typeof(c.meta->'mem_request_mi')='number'
                THEN GREATEST(0,(c.meta->>'mem_request_mi')::numeric) ELSE 0 END AS memory_request_mi
) v
WHERE v.replicas>0 AND (v.cpu_request_m>0 OR v.memory_request_mi>0);

-- The current inventory supplies observed replica reservations, bounded by the
-- dates on which the CI was first and last observed. Equal CPU and memory
-- weights are capped by the greater of capacity and total reservations to
-- preserve idle cost and never overspend on overcommitted clusters.
CREATE VIEW service_cost_k8s_lines AS
WITH weights AS (
    SELECT b.organization_id,b.cloud_account_id,w.ci_id,b.date,b.currency,b.cluster_id,b.source_line_count,b.cost,
           (CASE WHEN w.cpu_capacity_m>0 THEN w.cpu_request_m/GREATEST(w.cpu_capacity_m,sum(w.cpu_request_m) OVER by_bill)
                 ELSE 0 END
          + CASE WHEN w.memory_capacity_mi>0 THEN w.memory_request_mi/GREATEST(w.memory_capacity_mi,sum(w.memory_request_mi) OVER by_bill)
                 ELSE 0 END)/2 AS share
    FROM service_cost_ack_source_days b
    JOIN service_cost_ack_workload_requests w ON
      (w.organization_id,w.cloud_account_id,w.cluster_id)=(b.organization_id,b.cloud_account_id,b.cluster_id)
      AND b.date BETWEEN w.observed_from AND w.observed_through
    WHERE b.cost<>0
    WINDOW by_bill AS (PARTITION BY b.organization_id,b.cloud_account_id,b.cluster_id,b.date,b.currency)
), allocated AS (
    SELECT organization_id,cloud_account_id,ci_id,date,currency,cluster_id,source_line_count,trunc(cost*share,8) AS cost
    FROM weights WHERE share>0
)
SELECT a.organization_id,a.ci_id,a.date,a.currency,a.cost,a.cluster_id,a.source_line_count
FROM allocated a
LEFT JOIN LATERAL (
    SELECT true AS matched
    FROM ci_finops_resource_ids i
    WHERE (i.organization_id,i.ci_id)=(a.organization_id,a.ci_id)
      AND (i.cloud_account_id IS NULL OR i.cloud_account_id=a.cloud_account_id)
      AND (EXISTS (
          SELECT FROM expenses e WHERE (e.organization_id,e.cloud_account_id,e.cloud_resource_id,e.date)=
                                       (a.organization_id,a.cloud_account_id,i.cloud_resource_id,a.date)
            AND e.currency=a.currency AND e.cost<>0
      ) OR EXISTS (
          SELECT FROM service_cost_amortized_lines e WHERE (e.organization_id,e.cloud_account_id,e.cloud_resource_id,e.date)=
                                                           (a.organization_id,a.cloud_account_id,i.cloud_resource_id,a.date)
            AND e.currency=a.currency AND e.cost<>0
      ))
    LIMIT 1
) already_billed ON true
WHERE a.cost<>0 AND already_billed.matched IS NULL;

CREATE VIEW service_cost_k8s_coverage AS
SELECT b.cluster_id,b.organization_id,b.cloud_account_id,b.date,b.currency,
       b.cost AS source_cost,b.control_plane_cost,b.worker_cost,b.source_line_count,
       coalesce(sum(a.cost),0) AS workload_cost,b.cost-coalesce(sum(a.cost),0) AS unallocated_cost,
       count(a.ci_id) AS workload_count
FROM service_cost_ack_source_days b
LEFT JOIN service_cost_k8s_lines a ON (a.cluster_id,a.organization_id,a.date,a.currency)=
                                     (b.cluster_id,b.organization_id,b.date,b.currency)
GROUP BY b.cluster_id,b.organization_id,b.cloud_account_id,b.date,b.currency,
         b.cost,b.control_plane_cost,b.worker_cost,b.source_line_count;
