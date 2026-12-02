//! K8s rightsizing pipeline: persists discovered cluster/workload data,
//! records usage samples and recomputes P95 recommendations + savings.
//!
//! Design: fetch happens in the kubernetes cloud adapter (`discover_nodes` /
//! `discover_workloads`); this module is pure persistence + math so it is
//! integration-testable with fixture structs (see spec 2026-08-17 §4.3).

use std::collections::HashMap;

use chrono::{Duration, Utc};
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::modules::cloud::adapters::{
    kubernetes::{
        K8sNodeInfo, K8sWorkload, K8sWorkloadInventory, KubernetesAdapter, NetworkIdentity,
    },
    AnyAdapter,
};

/// Nearest-rank percentile over a sorted slice (0.0..=1.0).
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Compute (p95_cpu_m, p95_mem_mi, rec_cpu_m, rec_mem_mi, monthly_cost, savings).
/// <5 samples -> latest sample instead of percentile. rec floors: 10 mCPU / 16 MiB.
pub fn compute_recommendation(
    cpu_request_m: i64,
    mem_request_mi: i64,
    cpu_samples: &[f64],
    mem_samples: &[f64],
    cpu_rate: f64,
    mem_rate: f64,
) -> (f64, f64, i64, i64, f64, f64) {
    let mut cs = cpu_samples.to_vec();
    cs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut ms = mem_samples.to_vec();
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let p95_cpu = if cs.len() < 5 {
        cs.last().copied().unwrap_or(0.0)
    } else {
        percentile(&cs, 0.95)
    };
    let p95_mem = if ms.len() < 5 {
        ms.last().copied().unwrap_or(0.0)
    } else {
        percentile(&ms, 0.95)
    };

    let rec_cpu = (p95_cpu.ceil().max(10.0)) as i64;
    let rec_mem = (p95_mem.ceil().max(16.0)) as i64;

    let monthly_cost = (cpu_request_m as f64 / 1000.0 * cpu_rate
        + mem_request_mi as f64 / 1024.0 * mem_rate)
        * 730.0;
    let savings = ((cpu_request_m as f64 - rec_cpu as f64).max(0.0) / 1000.0 * cpu_rate
        + (mem_request_mi as f64 - rec_mem as f64).max(0.0) / 1024.0 * mem_rate)
        * 730.0;

    (p95_cpu, p95_mem, rec_cpu, rec_mem, monthly_cost, savings)
}

/// Nodes that count toward cluster capacity — excludes serverless
/// `virtual-kubelet` nodes whose pooled (near-infinite) capacity would overflow
/// the NUMERIC(10,2) capacity columns and misrepresent real cluster resources.
fn real_capacity_nodes(nodes: &[K8sNodeInfo]) -> Vec<&K8sNodeInfo> {
    nodes
        .iter()
        .filter(|n| !n.name.contains("virtual-kubelet"))
        .collect()
}

/// Upsert the cluster row; returns its id.
pub async fn upsert_cluster(
    db: &PgPool,
    org_id: Uuid,
    account_id: Uuid,
    name: &str,
    nodes: &[K8sNodeInfo],
    cpu_rate: f64,
    mem_rate: f64,
) -> AppResult<Uuid> {
    let real_nodes = real_capacity_nodes(nodes);
    let node_count = real_nodes.len() as i32;
    let total_vcpu: f64 = real_nodes.iter().map(|n| n.cpu_cores).sum();
    let total_memory_gb: f64 = real_nodes.iter().map(|n| n.memory_gb).sum();
    let region = real_nodes.iter().find_map(|n| n.region.clone());
    let provider = real_nodes
        .iter()
        .map(|n| n.provider.as_str())
        .find(|p| *p != "on-prem")
        .unwrap_or("on-prem");
    let monthly_cost = real_nodes
        .iter()
        .map(|n| (n.cpu_cores * cpu_rate + n.memory_gb * mem_rate) * 730.0)
        .sum::<f64>();

    let meta = serde_json::json!({
        "nodes": nodes.iter().map(|n| serde_json::json!({
            "name": n.name, "cpu_cores": n.cpu_cores, "memory_gb": n.memory_gb,
            "region": n.region, "provider": n.provider,
        })).collect::<Vec<_>>()
    });

    let row = sqlx::query_as::<_, (Uuid,)>(
        r#"
        INSERT INTO k8s_clusters
            (organization_id, cloud_account_id, name, region, provider,
             node_count, total_vcpu, total_memory_gb, monthly_cost, meta, last_synced_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW())
        ON CONFLICT (organization_id, name) DO UPDATE SET
            cloud_account_id = EXCLUDED.cloud_account_id,
            region = COALESCE(EXCLUDED.region, k8s_clusters.region),
            provider = EXCLUDED.provider,
            node_count = EXCLUDED.node_count,
            total_vcpu = EXCLUDED.total_vcpu,
            total_memory_gb = EXCLUDED.total_memory_gb,
            monthly_cost = EXCLUDED.monthly_cost,
            meta = CASE
                WHEN k8s_clusters.cloud_account_id IS DISTINCT FROM EXCLUDED.cloud_account_id
                    OR jsonb_typeof(k8s_clusters.meta) <> 'object' THEN EXCLUDED.meta
                ELSE k8s_clusters.meta || EXCLUDED.meta
            END,
            last_synced_at = NOW(),
            updated_at = NOW()
        RETURNING id
        "#,
    )
    .bind(org_id)
    .bind(account_id)
    .bind(name)
    .bind(region)
    .bind(provider)
    .bind(node_count)
    .bind(total_vcpu)
    .bind(total_memory_gb)
    .bind(monthly_cost)
    .bind(meta)
    .fetch_one(db)
    .await?;

    Ok(row.0)
}

/// Upsert workload rows; returns workload ids keyed by (namespace, name).
pub async fn upsert_workloads(
    db: &PgPool,
    org_id: Uuid,
    cluster_id: Uuid,
    workloads: &[K8sWorkload],
) -> AppResult<HashMap<(String, String), Uuid>> {
    let mut ids = HashMap::new();
    for wl in workloads {
        let row = sqlx::query_as::<_, (Uuid,)>(
            r#"
            INSERT INTO k8s_workload_metrics
                (organization_id, cluster_id, namespace, workload_name, workload_type,
                 container_name, cpu_request_m, mem_request_mi, cpu_limit_m, mem_limit_mi)
            VALUES ($1, $2, $3, $4, $5, NULL, $6, $7, $8, $9)
            ON CONFLICT (organization_id, cluster_id, namespace, workload_name, COALESCE(container_name, ''))
            DO UPDATE SET
                workload_type = EXCLUDED.workload_type,
                cpu_request_m = EXCLUDED.cpu_request_m,
                mem_request_mi = EXCLUDED.mem_request_mi,
                cpu_limit_m = EXCLUDED.cpu_limit_m,
                mem_limit_mi = EXCLUDED.mem_limit_mi,
                updated_at = NOW()
            RETURNING id
            "#,
        )
        .bind(org_id)
        .bind(cluster_id)
        .bind(&wl.namespace)
        .bind(&wl.name)
        .bind(&wl.kind)
        .bind(wl.cpu_request_m)
        .bind(wl.mem_request_mi)
        .bind(wl.cpu_limit_m)
        .bind(wl.mem_limit_mi)
        .fetch_one(db)
        .await?;
        ids.insert((wl.namespace.clone(), wl.name.clone()), row.0);
    }
    Ok(ids)
}

/// Record one usage sample per workload with current usage; prune old samples.
pub async fn record_samples(
    db: &PgPool,
    org_id: Uuid,
    cluster_id: Uuid,
    workloads: &[K8sWorkload],
    workload_ids: &HashMap<(String, String), Uuid>,
) -> AppResult<u32> {
    let mut inserted = 0u32;
    for wl in workloads {
        let Some((cpu, mem)) = wl.usage else { continue };
        if !workload_ids.contains_key(&(wl.namespace.clone(), wl.name.clone())) {
            continue;
        }
        sqlx::query(
            r#"
            INSERT INTO k8s_usage_samples
                (organization_id, cluster_id, namespace, workload_name, workload_type,
                 cpu_usage_m, mem_usage_mi, sample_time)
            VALUES ($1, $2, $3, $4, $5, $6, $7, NOW())
            "#,
        )
        .bind(org_id)
        .bind(cluster_id)
        .bind(&wl.namespace)
        .bind(&wl.name)
        .bind(&wl.kind)
        .bind(cpu)
        .bind(mem)
        .execute(db)
        .await?;
        inserted += 1;
    }

    // Prune samples older than 60 days.
    sqlx::query("DELETE FROM k8s_usage_samples WHERE sample_time < NOW() - INTERVAL '60 days'")
        .execute(db)
        .await?;

    Ok(inserted)
}

/// Recompute P95 / recommendations / savings for every workload from the
/// samples of the last `observation_days` (cluster_id is globally unique).
pub async fn recompute_recommendations(
    db: &PgPool,
    cluster_id: Uuid,
    workloads: &[K8sWorkload],
    workload_ids: &HashMap<(String, String), Uuid>,
    cpu_rate: f64,
    mem_rate: f64,
    observation_days: i64,
) -> AppResult<u32> {
    let mut updated = 0u32;
    let cutoff = Utc::now() - Duration::days(observation_days);
    for wl in workloads {
        let Some(&wl_id) = workload_ids.get(&(wl.namespace.clone(), wl.name.clone())) else {
            continue;
        };
        let samples = sqlx::query_as::<_, (f64, f64)>(
            r#"
            SELECT cpu_usage_m::float8, mem_usage_mi::float8 FROM k8s_usage_samples
            WHERE cluster_id = $1 AND namespace = $2 AND workload_name = $3
              AND sample_time >= $4
            ORDER BY sample_time
            "#,
        )
        .bind(cluster_id)
        .bind(&wl.namespace)
        .bind(&wl.name)
        .bind(cutoff)
        .fetch_all(db)
        .await?;

        if samples.is_empty() {
            continue; // no usage data (metrics-server absent or no pods)
        }
        let cpu_samples: Vec<f64> = samples.iter().map(|(c, _)| *c).collect();
        let mem_samples: Vec<f64> = samples.iter().map(|(_, m)| *m).collect();

        let (p95_cpu, p95_mem, rec_cpu, rec_mem, monthly_cost, savings) = compute_recommendation(
            wl.cpu_request_m,
            wl.mem_request_mi,
            &cpu_samples,
            &mem_samples,
            cpu_rate,
            mem_rate,
        );

        sqlx::query(
            r#"
            UPDATE k8s_workload_metrics
            SET cpu_p95_m = $2, mem_p95_mi = $3, cpu_rec_m = $4, mem_rec_mi = $5,
                monthly_cost = $6, potential_savings = $7,
                observation_days = $8, evaluated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(wl_id)
        .bind(p95_cpu)
        .bind(p95_mem)
        .bind(rec_cpu)
        .bind(rec_mem)
        .bind(monthly_cost)
        .bind(savings)
        .bind(observation_days)
        .execute(db)
        .await?;
        updated += 1;
    }
    Ok(updated)
}

/// Full sync for a kubernetes account: cluster -> workloads -> samples -> recompute.
pub async fn sync_account(
    db: &PgPool,
    org_id: Uuid,
    account_id: Uuid,
    adapter: &AnyAdapter,
    config: &Value,
) -> AppResult<()> {
    sync_account_to_pool(db, org_id, account_id, adapter, config, None).await
}

pub(crate) async fn sync_account_to_pool(
    db: &PgPool,
    org_id: Uuid,
    account_id: Uuid,
    adapter: &AnyAdapter,
    config: &Value,
    directory: Option<Uuid>,
) -> AppResult<()> {
    let AnyAdapter::Kubernetes(k) = adapter else {
        return Ok(());
    };

    let cluster_name = configured_cluster_name(k, config);
    sync_cluster_with_network(
        db,
        k,
        ClusterSyncScope {
            org_id,
            account_id,
            cluster_name: &cluster_name,
            directory,
        },
        config,
        None,
    )
    .await
}

pub(crate) fn configured_cluster_name(adapter: &KubernetesAdapter, config: &Value) -> String {
    config
        .get("cluster_name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| adapter.server_host())
}

/// Sync one k8s cluster's nodes + workloads into the rightsizing tables.
///
/// Shared by direct `kubernetes` accounts and by per-ACK-cluster discovery,
/// which builds a [`KubernetesAdapter`] from each cluster's kubeconfig.
pub async fn sync_cluster(
    db: &PgPool,
    org_id: Uuid,
    account_id: Uuid,
    k: &KubernetesAdapter,
    cluster_name: &str,
    config: &Value,
) -> AppResult<()> {
    sync_cluster_with_network(
        db,
        k,
        ClusterSyncScope {
            org_id,
            account_id,
            cluster_name,
            directory: None,
        },
        config,
        None,
    )
    .await
}

pub(crate) struct AckNetworkScope<'a> {
    pub cluster_id: &'a str,
    pub region: &'a str,
    pub vpc: &'a str,
    pub generation: i64,
}

#[derive(Clone, Copy)]
pub(crate) struct ClusterSyncScope<'a> {
    pub org_id: Uuid,
    pub account_id: Uuid,
    pub cluster_name: &'a str,
    pub directory: Option<Uuid>,
}

struct TopologyRun<'a> {
    scope_key: &'a str,
    run: Uuid,
    generation: i64,
}

async fn save_metrics_check(
    db: &PgPool,
    scope: ClusterSyncScope<'_>,
    check: &Value,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE k8s_clusters SET meta=jsonb_set(meta, '{pod_metrics}', $4::jsonb)
         WHERE organization_id=$1 AND cloud_account_id=$2 AND name=$3
           AND (meta #>> '{pod_metrics,checked_at}' IS NULL OR
                (meta #>> '{pod_metrics,checked_at}')::timestamptz <= ($4->>'checked_at')::timestamptz)",
    )
    .bind(scope.org_id)
    .bind(scope.account_id)
    .bind(scope.cluster_name)
    .bind(check)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn sync_cluster_with_network(
    db: &PgPool,
    k: &KubernetesAdapter,
    scope: ClusterSyncScope<'_>,
    config: &Value,
    ack: Option<AckNetworkScope<'_>>,
) -> AppResult<()> {
    let ClusterSyncScope {
        org_id,
        account_id,
        cluster_name,
        ..
    } = scope;
    let cpu_rate = config
        .get("cpu_hourly_cost")
        .and_then(Value::as_f64)
        .unwrap_or(0.04);
    let mem_rate = config
        .get("memory_hourly_cost")
        .and_then(Value::as_f64)
        .unwrap_or(0.005);

    let generation: i64 = sqlx::query_scalar("SELECT nextval('ci_relation_generation')")
        .fetch_one(db)
        .await?;
    let run = Uuid::new_v4();
    let scope_key = format!(
        "k8s/{account_id}/{}",
        serde_json::json!([cluster_name, k.namespace_scope()])
    );
    let (metrics_status, usage) = k.pod_metrics().await;
    let metrics_check = serde_json::json!({"status": metrics_status, "checked_at": Utc::now()});
    let ((nodes, node_network), inventory) = match async {
        Ok::<_, AppError>((
            k.discover_nodes_and_network().await?,
            k.discover_workloads(&usage).await?,
        ))
    }
    .await
    {
        Ok(result) => result,
        Err(error) => {
            // Record the metrics check for an existing cluster even if inventory failed.
            if let Err(metrics_error) = save_metrics_check(db, scope, &metrics_check).await {
                tracing::warn!(%account_id, %metrics_error, "Kubernetes metrics status could not be saved");
            }
            sqlx::query(
                "SELECT ci_reconcile_relations($1,$2,$3,'k8s_topology',NULL,$4,$5,false,'[]')",
            )
            .bind(org_id)
            .bind(account_id)
            .bind(&scope_key)
            .bind(run)
            .bind(generation)
            .execute(db)
            .await?;
            return Err(error);
        }
    };
    let workloads = &inventory.workloads;
    let cluster_id = upsert_cluster(
        db,
        org_id,
        account_id,
        cluster_name,
        &nodes,
        cpu_rate,
        mem_rate,
    )
    .await?;

    save_metrics_check(db, scope, &metrics_check).await?;
    let workload_ids = upsert_workloads(db, org_id, cluster_id, workloads).await?;
    let inserted = record_samples(db, org_id, cluster_id, workloads, &workload_ids).await?;
    let updated = recompute_recommendations(
        db,
        cluster_id,
        workloads,
        &workload_ids,
        cpu_rate,
        mem_rate,
        14,
    )
    .await?;

    let cis_created = sync_k8s_cis(
        db,
        scope,
        &nodes,
        &node_network,
        &inventory,
        TopologyRun {
            scope_key: &scope_key,
            run,
            generation,
        },
    )
    .await?;

    if let Some(ack) = ack {
        let complete = inventory.network_complete
            && inventory.topology_complete
            && node_network.len() == nodes.len();
        let mut rows = Vec::new();
        for n in node_network
            .iter()
            .chain(inventory.network_identities.iter())
        {
            let resource = if let Some(ns) = &n.namespace {
                pod_ci_resource_id(cluster_name, ns, &n.name)
            } else {
                format!("k8s/node/{cluster_name}/{}", n.name)
            };
            rows.push(serde_json::json!({"native":resource,"kind":if n.namespace.is_some(){"pod"}else{"node"},
                "uid":n.uid,"ips":n.ips,"instance_id":n.instance_id,"active":n.active}));
        }
        crate::modules::cloud::network_sync::record_cluster(
            db, org_id, account_id, &ack, &rows, complete,
        )
        .await?;
        super::ingress_routes::observe(db, org_id, account_id, &ack, k).await?;
    }
    tracing::info!(
        account_id = %account_id,
        cluster = %cluster_name,
        nodes = nodes.len(),
        workloads = workloads.len(),
        pods = inventory.pods.len(),
        samples = inserted,
        recomputed = updated,
        pod_metrics = ?metrics_status,
        cis_created = cis_created,
        "Kubernetes pipeline sync complete"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_nearest_rank() {
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 0.95), 4.0);
        assert_eq!(percentile(&[1.0, 2.0, 3.0], 0.5), 2.0);
        assert_eq!(percentile(&[], 0.95), 0.0);
    }

    #[test]
    fn compute_recommendation_p95_and_floors() {
        let samples = vec![100.0, 200.0, 300.0, 400.0, 500.0, 600.0];
        let (p95_cpu, _p95_mem, rec_cpu, rec_mem, cost, savings) =
            compute_recommendation(1000, 1024, &samples, &samples, 0.04, 0.005);
        assert_eq!(p95_cpu, 600.0);
        assert_eq!(rec_cpu, 600);
        assert_eq!(rec_mem, 600);
        // cost = (1.0 * 0.04 + 1.0 * 0.005) * 730
        assert!((cost - 32.85).abs() < 1e-9);
        // savings = ((1.0 - 0.6) * 0.04 + (1.0 - 0.586) * 0.005) * 730
        assert!(savings > 10.0 && savings < 15.0, "got {savings}");
    }

    #[test]
    fn compute_recommendation_few_samples_uses_latest() {
        let samples = vec![10.0, 700.0];
        let (p95_cpu, _, rec_cpu, _, _, _) =
            compute_recommendation(1000, 1024, &samples, &samples, 0.04, 0.005);
        assert_eq!(p95_cpu, 700.0);
        assert_eq!(rec_cpu, 700);
    }

    #[test]
    fn compute_recommendation_zero_usage_keeps_floors() {
        let (_, _, rec_cpu, rec_mem, _, savings) =
            compute_recommendation(500, 512, &[0.0], &[0.0], 0.04, 0.005);
        assert_eq!(rec_cpu, 10);
        assert_eq!(rec_mem, 16);
        assert!(savings > 0.0); // request 500m/512Mi vs rec 10m/16Mi
    }

    #[test]
    fn real_capacity_nodes_excludes_virtual_kubelet() {
        fn node(name: &str, cpu: f64, mem: f64) -> K8sNodeInfo {
            K8sNodeInfo {
                name: name.into(),
                cpu_cores: cpu,
                memory_gb: mem,
                region: None,
                provider: "on-prem".into(),
            }
        }
        let nodes = vec![
            node("node-worker-1", 16.0, 125.0),
            node("virtual-kubelet-cn-hongkong-b", 0.0, 65536000.0),
            node("virtual-kubelet-cn-hongkong-c", 0.0, 65536000.0),
        ];
        let real = real_capacity_nodes(&nodes);
        assert_eq!(real.len(), 1);
        assert_eq!(real[0].name, "node-worker-1");
        let total_mem: f64 = real.iter().map(|n| n.memory_gb).sum();
        assert!(total_mem < 10.0 * 1e8, "must stay under NUMERIC(10,2) cap");
    }
}
// ─── K8s → CMDB CI sync (gap closure T15) ────────────────────────────────────

/// Builtin k8s CI type ids (migration 035).
pub(crate) const K8S_TYPE_CLUSTER: Uuid = uuid::uuid!("20000000-0000-0000-0000-000000000011");
const K8S_TYPE_NAMESPACE: Uuid = uuid::uuid!("20000000-0000-0000-0000-000000000012");
const K8S_TYPE_NODE: Uuid = uuid::uuid!("20000000-0000-0000-0000-000000000013");
const K8S_TYPE_WORKLOAD: Uuid = uuid::uuid!("20000000-0000-0000-0000-000000000014");
pub(crate) const K8S_TYPE_POD: Uuid = uuid::uuid!("20000000-0000-0000-0000-000000000015");

pub(crate) fn cluster_ci_resource_id(cluster: &str) -> String {
    format!("k8s/cluster/{cluster}")
}

pub(crate) fn pod_ci_resource_id(cluster: &str, namespace: &str, pod: &str) -> String {
    format!("k8s/pod/{cluster}/{namespace}/{pod}")
}

pub(crate) async fn audit_ci_creation(
    connection: &mut PgConnection,
    org_id: Uuid,
    ci_id: Uuid,
    resource_id: &str,
    via: &str,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO ci_audit_logs (ci_id, organization_id, operation, field_changes, source)
         VALUES ($1, $2, 'create', $3, 'discovery')",
    )
    .bind(ci_id)
    .bind(org_id)
    .bind(serde_json::json!({ "via": via, "resource": resource_id }))
    .execute(connection)
    .await?;
    Ok(())
}

/// Upsert one CI row keyed by cloud_resource_id; returns (id, created).
/// Created rows get a discovery-source audit entry.
#[allow(clippy::too_many_arguments)]
async fn upsert_k8s_ci(
    connection: &mut PgConnection,
    org_id: Uuid,
    account_id: Uuid,
    ci_type_id: Uuid,
    cloud_resource_id: &str,
    name: &str,
    region: Option<&str>,
    meta: Value,
) -> AppResult<(Uuid, bool)> {
    let row = sqlx::query(
        r#"
        INSERT INTO cis
            (organization_id, ci_type_id, cloud_account_id, cloud_resource_id,
             cloud_region, name, meta, tags, lifecycle_state, discovered_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7, '{}'::jsonb, 'active', NOW())
        ON CONFLICT (organization_id, cloud_account_id, cloud_resource_id) DO UPDATE SET
            name = EXCLUDED.name,
            cloud_region = COALESCE(EXCLUDED.cloud_region, cis.cloud_region),
            meta = cis.meta || EXCLUDED.meta,
            discovered_at = NOW(),
            updated_at = NOW()
        RETURNING id, (xmax = 0) AS created
        "#,
    )
    .bind(org_id)
    .bind(ci_type_id)
    .bind(account_id)
    .bind(cloud_resource_id)
    .bind(region)
    .bind(name)
    .bind(&meta)
    .fetch_one(&mut *connection)
    .await?;

    let id: Uuid = sqlx::Row::get(&row, "id");
    let created: bool = sqlx::Row::get(&row, "created");
    if created {
        audit_ci_creation(connection, org_id, id, cloud_resource_id, "k8s_pipeline").await?;
    }
    Ok((id, created))
}

/// Link two CIs through a builtin object association (idempotent).
fn observed_link(
    src: Uuid,
    dst: Uuid,
    src_type: Uuid,
    dst_type: Uuid,
    kind: Uuid,
) -> serde_json::Value {
    serde_json::json!({"src_ci_id":src,"dst_ci_id":dst,"src_type":src_type,"dst_type":dst_type,"kind":kind})
}

const KIND_CONTAINS: Uuid = uuid::uuid!("30000000-0000-0000-0000-000000000005");
const KIND_RUN_ON: Uuid = uuid::uuid!("30000000-0000-0000-0000-000000000002");

/// Mirror a cluster's inventory and discovered relationships together.
async fn sync_k8s_cis(
    db: &PgPool,
    ClusterSyncScope {
        org_id,
        account_id,
        cluster_name,
        directory,
    }: ClusterSyncScope<'_>,
    nodes: &[K8sNodeInfo],
    node_network: &[NetworkIdentity],
    inventory: &K8sWorkloadInventory,
    TopologyRun {
        scope_key,
        run,
        generation,
    }: TopologyRun<'_>,
) -> AppResult<usize> {
    let real_nodes = real_capacity_nodes(nodes);
    let mut transaction = db.begin().await?;
    if let Some(pool) = directory {
        sqlx::query("SELECT set_config('cloudatlas.discovery_pool',$1,true)")
            .bind(pool.to_string())
            .execute(&mut *transaction)
            .await?;
    }
    let mut observations = Vec::new();
    let mut complete = inventory.topology_complete;
    let mut created = 0;
    let cluster_resource = cluster_ci_resource_id(cluster_name);

    let (cluster_ci, is_new) = upsert_k8s_ci(
        &mut transaction, org_id, account_id, K8S_TYPE_CLUSTER, &cluster_resource, cluster_name,
        nodes.iter().find_map(|n| n.region.as_deref()),
        serde_json::json!({
            "region": nodes.iter().find_map(|n| n.region.as_deref()),
            "provider": real_nodes.iter().map(|n| n.provider.as_str()).find(|p| *p != "on-prem").unwrap_or("on-prem"),
            "node_count": real_nodes.len(),
            "total_vcpu": real_nodes.iter().map(|n| n.cpu_cores).sum::<f64>(),
            "total_memory_gb": real_nodes.iter().map(|n| n.memory_gb).sum::<f64>(),
        }),
    )
    .await?;
    created += usize::from(is_new);

    let ecs_identities: HashMap<_, _> = node_network
        .iter()
        .filter(|identity| identity.active && identity.instance_id.is_some())
        .map(|identity| (identity.name.as_str(), identity))
        .collect();
    let mut node_cis = HashMap::new();
    for node in nodes {
        let ecs_identity = ecs_identities.get(node.name.as_str());
        let (node_ci, is_new) = upsert_k8s_ci(
            &mut transaction,
            org_id,
            account_id,
            K8S_TYPE_NODE,
            &format!("k8s/node/{cluster_name}/{}", node.name),
            &node.name,
            node.region.as_deref(),
            serde_json::json!({
                "cpu_cores": node.cpu_cores,
                "memory_gb": node.memory_gb,
                "region": node.region,
                "provider": node.provider,
                "ecs_instance_id": ecs_identity.and_then(|identity| identity.instance_id.as_deref()),
                "ecs_instance_created_at": ecs_identity
                    .and_then(|identity| identity.created_at.as_ref())
                    .map(chrono::DateTime::timestamp),
            }),
        )
        .await?;
        created += usize::from(is_new);
        node_cis.insert(node.name.as_str(), node_ci);
    }

    let mut namespaces: Vec<&str> = inventory
        .namespaces
        .iter()
        .map(String::as_str)
        .chain(inventory.workloads.iter().map(|w| w.namespace.as_str()))
        .chain(inventory.pods.iter().map(|p| p.namespace.as_str()))
        .collect();
    namespaces.sort_unstable();
    namespaces.dedup();
    let mut namespace_cis = HashMap::new();
    for namespace in namespaces {
        let (namespace_ci, is_new) = upsert_k8s_ci(
            &mut transaction,
            org_id,
            account_id,
            K8S_TYPE_NAMESPACE,
            &format!("k8s/ns/{cluster_name}/{namespace}"),
            namespace,
            None,
            serde_json::json!({ "cluster_name": cluster_name }),
        )
        .await?;
        created += usize::from(is_new);
        namespace_cis.insert(namespace, namespace_ci);
        observations.push(observed_link(
            cluster_ci,
            namespace_ci,
            K8S_TYPE_CLUSTER,
            K8S_TYPE_NAMESPACE,
            KIND_CONTAINS,
        ));
    }

    let mut workload_cis = HashMap::new();
    for workload in &inventory.workloads {
        let (workload_ci, is_new) = upsert_k8s_ci(
            &mut transaction,
            org_id,
            account_id,
            K8S_TYPE_WORKLOAD,
            &format!(
                "k8s/wl/{cluster_name}/{}/{}/{}",
                workload.namespace, workload.name, workload.kind
            ),
            &workload.name,
            None,
            serde_json::json!({
                "workload_type": workload.kind,
                "namespace": workload.namespace,
                "replicas": workload.pod_names.len(),
                "cpu_request_m": workload.cpu_request_m,
                "mem_request_mi": workload.mem_request_mi,
                "cpu_limit_m": workload.cpu_limit_m,
                "mem_limit_mi": workload.mem_limit_mi,
            }),
        )
        .await?;
        created += usize::from(is_new);
        workload_cis.insert(
            (
                workload.namespace.as_str(),
                workload.kind.as_str(),
                workload.name.as_str(),
            ),
            workload_ci,
        );
        observations.push(observed_link(
            namespace_cis[workload.namespace.as_str()],
            workload_ci,
            K8S_TYPE_NAMESPACE,
            K8S_TYPE_WORKLOAD,
            KIND_CONTAINS,
        ));
    }

    for pod in &inventory.pods {
        let workload_ci = pod
            .workload
            .as_ref()
            .and_then(|(kind, name)| {
                workload_cis.get(&(pod.namespace.as_str(), kind.as_str(), name.as_str()))
            })
            .copied();
        let node_ci = pod
            .node_name
            .as_deref()
            .and_then(|name| node_cis.get(name))
            .copied();
        let (pod_ci, is_new) = upsert_k8s_ci(
            &mut transaction,
            org_id,
            account_id,
            K8S_TYPE_POD,
            &pod_ci_resource_id(cluster_name, &pod.namespace, &pod.name),
            &pod.name,
            None,
            serde_json::json!({
                "namespace": pod.namespace,
                "workload_name": pod.workload.as_ref().map(|(_, name)| name),
                "node": pod.node_name,
            }),
        )
        .await?;
        created += usize::from(is_new);

        if (pod.workload.is_some() && workload_ci.is_none())
            || (pod.node_name.is_some() && node_ci.is_none())
        {
            complete = false;
        }

        if let Some(workload_ci) = workload_ci {
            observations.push(observed_link(
                workload_ci,
                pod_ci,
                K8S_TYPE_WORKLOAD,
                K8S_TYPE_POD,
                KIND_CONTAINS,
            ));
        }
        if let Some(node_ci) = node_ci {
            observations.push(observed_link(
                pod_ci,
                node_ci,
                K8S_TYPE_POD,
                K8S_TYPE_NODE,
                KIND_RUN_ON,
            ));
        }
    }

    sqlx::query(r#"WITH obs AS (
           SELECT d.id AS definition_id,x.src_ci_id,x.dst_ci_id,x.src_ci_id::text AS source_resource_id,
             x.dst_ci_id::text AS target_resource_id, CASE WHEN d.id IS NULL THEN 'model_missing' END AS reason
           FROM jsonb_to_recordset($7) x(src_ci_id uuid,dst_ci_id uuid,src_type uuid,dst_type uuid,kind uuid)
           LEFT JOIN ci_object_associations d ON d.organization_id IS NULL AND
             (d.src_ci_type_id,d.dst_ci_type_id,d.association_kind_id)=(x.src_type,x.dst_type,x.kind)
        ) SELECT ci_reconcile_relations($1,$2,$3,'k8s_topology',NULL,$4,$5,$6,coalesce(jsonb_agg(to_jsonb(obs)),'[]')) FROM obs"#)
        .bind(org_id).bind(account_id).bind(scope_key).bind(run).bind(generation).bind(complete)
        .bind(serde_json::json!(observations)).execute(&mut *transaction).await?;

    transaction.commit().await?;
    Ok(created)
}
