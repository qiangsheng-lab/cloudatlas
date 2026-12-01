-- Workloads missing usable requests can share that day's real billed cluster
-- costs using their own measured CPU and memory. Keep the time, identity and
-- capacity boundaries of the original allocation.
CREATE OR REPLACE VIEW service_cost_k8s_lines AS
WITH weights AS (
    SELECT b.organization_id,b.cloud_account_id,w.ci_id,b.date,b.currency,b.cluster_id,b.source_line_count,b.cost,
           (CASE WHEN w.cpu_capacity_m>0 THEN w.cpu_request_m/GREATEST(w.cpu_capacity_m,sum(w.cpu_request_m) OVER by_bill)
                 ELSE 0 END
          + CASE WHEN w.memory_capacity_mi>0 THEN w.memory_request_mi/GREATEST(w.memory_capacity_mi,sum(w.memory_request_mi) OVER by_bill)
                 ELSE 0 END)/2 AS share
    FROM service_cost_ack_source_days b
    JOIN LATERAL (
        SELECT r.ci_id,r.cpu_request_m,r.memory_request_mi,r.cpu_capacity_m,r.memory_capacity_mi
        FROM service_cost_ack_workload_requests r
        WHERE (r.organization_id,r.cloud_account_id,r.cluster_id)=(b.organization_id,b.cloud_account_id,b.cluster_id)
          AND b.date BETWEEN r.observed_from AND r.observed_through
          AND ((r.cpu_capacity_m>0 AND r.cpu_request_m>0) OR (r.memory_capacity_mi>0 AND r.memory_request_mi>0))
        UNION ALL
        SELECT c.id,coalesce(sample.cpu,0),coalesce(sample.memory,0),k.cpu_capacity_m,k.memory_capacity_mi
        FROM service_cost_ack_clusters k
        JOIN cis c ON (c.organization_id,c.cloud_account_id)=(k.organization_id,k.cloud_account_id)
                  AND split_part(c.cloud_resource_id,'/',3)=k.name AND c.deleted_at IS NULL AND c.lifecycle_state='active'
                  AND c.cloud_resource_id LIKE 'k8s/wl/%'
        JOIN ci_types ty ON ty.id=c.ci_type_id AND ty.name='k8s_workload'
        CROSS JOIN LATERAL (
            SELECT avg(s.cpu_usage_m) FILTER (WHERE s.cpu_usage_m>=0 AND s.cpu_usage_m<'Infinity'::numeric) AS cpu,
                   avg(s.mem_usage_mi) FILTER (WHERE s.mem_usage_mi>=0 AND s.mem_usage_mi<'Infinity'::numeric) AS memory
            FROM k8s_usage_samples s
            WHERE (s.organization_id,s.cluster_id)=(k.organization_id,k.cluster_id)
              AND (s.namespace,s.workload_name,s.workload_type)=
                  (split_part(c.cloud_resource_id,'/',4),split_part(c.cloud_resource_id,'/',5),split_part(c.cloud_resource_id,'/',6))
              AND s.sample_time >= (b.date::timestamp AT TIME ZONE 'Asia/Shanghai')
              AND s.sample_time < ((b.date+1)::timestamp AT TIME ZONE 'Asia/Shanghai')
        ) sample
        WHERE (k.organization_id,k.cloud_account_id,k.cluster_id)=(b.organization_id,b.cloud_account_id,b.cluster_id)
          AND b.date BETWEEN GREATEST(k.observed_from,(c.created_at AT TIME ZONE 'Asia/Shanghai')::date)
                         AND LEAST(k.observed_through,(c.discovered_at AT TIME ZONE 'Asia/Shanghai')::date)
          AND ((k.cpu_capacity_m>0 AND sample.cpu>0) OR (k.memory_capacity_mi>0 AND sample.memory>0))
          AND NOT EXISTS (
              SELECT FROM service_cost_ack_workload_requests r
              WHERE r.ci_id=c.id AND (r.organization_id,r.cloud_account_id,r.cluster_id)=
                                    (b.organization_id,b.cloud_account_id,b.cluster_id)
                AND b.date BETWEEN r.observed_from AND r.observed_through
                AND ((r.cpu_capacity_m>0 AND r.cpu_request_m>0) OR (r.memory_capacity_mi>0 AND r.memory_request_mi>0))
          )
    ) w ON true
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
