//! ACK publication evidence. Only routing fields are retained from Kubernetes objects.
use super::pipeline::AckNetworkScope;
use crate::error::AppResult;
use crate::modules::cloud::adapters::kubernetes::KubernetesAdapter;
use serde::Serialize;
use serde_json::Value;
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Route {
    lb_resource: String,
    ingress_uid: String,
    namespace: String,
    ingress_name: String,
    host: String,
    path: String,
    path_type: String,
    backend: String,
    pod_uid: String,
    port: u16,
}

fn collect(
    classes: &Value,
    configs: &Value,
    ingresses: &Value,
    services: &Value,
    slices: &Value,
) -> BTreeSet<Route> {
    let configs: BTreeMap<_, _> = rows(&configs["items"])
        .filter_map(|c| {
            Some((
                c.pointer("/metadata/name")?.as_str()?,
                c.pointer("/status/loadBalancer/id")?.as_str()?,
            ))
        })
        .collect();
    let classes: BTreeMap<_, _> = rows(&classes["items"])
        .filter_map(|c| {
            let p = c.pointer("/spec/parameters")?;
            if c.pointer("/spec/controller")?.as_str()? != "ingress.k8s.alibabacloud/alb"
                || p["kind"] != "AlbConfig"
                || p["apiGroup"] != "alibabacloud.com"
            {
                return None;
            }
            Some((
                c.pointer("/metadata/name")?.as_str()?,
                *configs.get(p["name"].as_str()?)?,
            ))
        })
        .collect();
    let mut ports = BTreeMap::new();
    for s in rows(&services["items"]) {
        let (Some(ns), Some(svc), Some(uid)) = (
            s["metadata"]["namespace"].as_str(),
            s["metadata"]["name"].as_str(),
            s["metadata"]["uid"].as_str(),
        ) else {
            continue;
        };
        for p in rows(&s["spec"]["ports"]) {
            if p["protocol"].as_str().unwrap_or("TCP") != "TCP" {
                continue;
            }
            let name = p["name"].as_str().unwrap_or("");
            if let Some(number) = p["port"].as_u64() {
                ports.insert((ns, svc, number.to_string()), (name, uid));
                if !name.is_empty() {
                    ports.insert((ns, svc, name.to_owned()), (name, uid));
                }
            }
        }
    }
    let mut targets: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for s in rows(&slices["items"]) {
        let (Some(ns), Some(svc)) = (
            s["metadata"]["namespace"].as_str(),
            s["metadata"]["labels"]["kubernetes.io/service-name"].as_str(),
        ) else {
            continue;
        };
        let owner = rows(&s["metadata"]["ownerReferences"])
            .find(|r| r["kind"] == "Service")
            .and_then(|r| r["uid"].as_str());
        for e in rows(&s["endpoints"]) {
            if e["conditions"]["ready"] == false || e["conditions"]["terminating"] == true {
                continue;
            }
            let r = &e["targetRef"];
            if r["kind"] != "Pod" || r["namespace"].as_str().is_some_and(|v| v != ns) {
                continue;
            }
            let Some(uid) = r["uid"].as_str().filter(|v| !v.is_empty()) else {
                continue;
            };
            for p in rows(&s["ports"]) {
                if p["protocol"].as_str().unwrap_or("TCP") != "TCP" {
                    continue;
                }
                if let Some(port) = p["port"]
                    .as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .filter(|n| *n > 0)
                {
                    targets
                        .entry((ns, svc, p["name"].as_str().unwrap_or("")))
                        .or_default()
                        .insert((uid, port, owner));
                }
            }
        }
    }
    let mut result = BTreeSet::new();
    for i in rows(&ingresses["items"]) {
        let meta = &i["metadata"];
        let (Some(ns), Some(name), Some(uid), Some(lb)) = (
            meta["namespace"].as_str(),
            meta["name"].as_str(),
            meta["uid"].as_str(),
            i["spec"]["ingressClassName"]
                .as_str()
                .or_else(|| meta["annotations"]["kubernetes.io/ingress.class"].as_str())
                .and_then(|k| classes.get(k)),
        ) else {
            continue;
        };
        if !meta["deletionTimestamp"].is_null() {
            continue;
        }
        for rule in rows(&i["spec"]["rules"]) {
            for path in rows(&rule["http"]["paths"]) {
                let backend = &path["backend"]["service"];
                let Some(svc) = backend["name"].as_str() else {
                    continue;
                };
                let port_name = backend["port"]["name"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| backend["port"]["number"].as_u64().map(|n| n.to_string()));
                let Some((key, svc_uid)) = port_name.and_then(|p| ports.get(&(ns, svc, p))) else {
                    continue;
                };
                let (Some(pattern), Some(typ)) = (path["path"].as_str(), path["pathType"].as_str())
                else {
                    continue;
                };
                if !matches!(typ, "Exact" | "Prefix") {
                    continue;
                }
                for &(pod, port, owner) in targets.get(&(ns, svc, *key)).into_iter().flatten() {
                    if owner.is_some_and(|u| u != *svc_uid) {
                        continue;
                    }
                    result.insert(Route {
                        lb_resource: (*lb).to_string(),
                        namespace: ns.into(),
                        ingress_name: name.into(),
                        ingress_uid: uid.into(),
                        host: rule["host"].as_str().unwrap_or("").to_ascii_lowercase(),
                        path: pattern.into(),
                        path_type: typ.into(),
                        backend: svc.into(),
                        pod_uid: pod.into(),
                        port,
                    });
                }
            }
        }
    }
    result
}

pub(crate) async fn observe(
    db: &PgPool,
    org: Uuid,
    account: Uuid,
    ack: &AckNetworkScope<'_>,
    k: &KubernetesAdapter,
) -> AppResult<()> {
    let ns = k
        .namespace_scope()
        .map(|n| format!("/namespaces/{n}"))
        .unwrap_or_default();
    let ingress = format!("/apis/networking.k8s.io/v1{ns}/ingresses");
    let svc = format!("/api/v1{ns}/services");
    let slices = format!("/apis/discovery.k8s.io/v1{ns}/endpointslices");
    let pages = tokio::try_join!(
        k.get_list("/apis/networking.k8s.io/v1/ingressclasses"),
        k.get_list("/apis/alibabacloud.com/v1/albconfigs"),
        k.get_list(&ingress),
        k.get_list(&svc),
        k.get_list(&slices)
    );
    let complete = pages.is_ok() && ns.is_empty();
    let data = pages
        .as_ref()
        .ok()
        .map(|(a, b, c, d, e)| collect(a, b, c, d, e));
    let mut tx = db.begin().await?;
    let accepted=sqlx::query("INSERT INTO cmdb_ack_route_scans(organization_id,account_id,cluster_id,region,vpc_id,generation,complete) VALUES($1,$2,$3,$4,$5,$6,$7)
      ON CONFLICT(organization_id,account_id,cluster_id) DO UPDATE SET region=excluded.region,vpc_id=excluded.vpc_id,generation=excluded.generation,
      complete=excluded.complete,observed_at=now() WHERE cmdb_ack_route_scans.generation<excluded.generation")
      .bind(org).bind(account).bind(ack.cluster_id).bind(ack.region).bind(ack.vpc).bind(ack.generation).bind(complete).execute(&mut *tx).await?.rows_affected();
    if accepted > 0 {
        if complete {
            sqlx::query("DELETE FROM cmdb_ack_routes WHERE organization_id=$1 AND account_id=$2 AND cluster_id=$3")
            .bind(org).bind(account).bind(ack.cluster_id).execute(&mut *tx).await?;
        }
        if let Some(routes) = data {
            sqlx::query("INSERT INTO cmdb_ack_routes SELECT $1,$2,$3,r.* FROM jsonb_to_recordset($4) r(lb_resource text,ingress_uid text,namespace text,
              ingress_name text,host text,path text,path_type text,backend text,pod_uid text,port int) ON CONFLICT DO NOTHING")
              .bind(org).bind(account).bind(ack.cluster_id).bind(serde_json::json!(routes)).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    if pages.is_err() {
        tracing::warn!(%account,cluster=ack.cluster_id,"ACK ingress evidence incomplete; last observations retained");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn publication_uses_class_namespace_named_port_and_ready_pod_uid() {
        let classes = json!({"items":[{"metadata":{"name":"internal"},"spec":{"controller":"ingress.k8s.alibabacloud/alb","parameters":{"apiGroup":"alibabacloud.com","kind":"AlbConfig","name":"alb"}}}]});
        let configs = json!({"items":[{"metadata":{"name":"alb"},"status":{"loadBalancer":{"id":"alb-one"}}}]});
        let ing = json!({"items":[{"metadata":{"namespace":"pre","name":"gateway","uid":"ingress-one"},"spec":{"ingressClassName":"internal","rules":[{"host":"Api.Example.test","http":{"paths":[{"path":"/api","pathType":"Prefix","backend":{"service":{"name":"gateway","port":{"name":"http"}}}}]}}]}}]});
        let svc = json!({"items":[{"metadata":{"namespace":"pre","name":"gateway","uid":"svc-one"},"spec":{"ports":[{"name":"http","port":80,"targetPort":"web"}]}}]});
        let ep = json!({"metadata":{"namespace":"pre","labels":{"kubernetes.io/service-name":"gateway"},"ownerReferences":[{"kind":"Service","uid":"svc-one"}]},
            "ports":[{"name":"http","port":8080},{"name":"other","port":8999}],"endpoints":[{"targetRef":{"kind":"Pod","uid":"pod-one"},"conditions":{"ready":true}},
            {"targetRef":{"kind":"Pod","uid":"not-ready"},"conditions":{"ready":false}},{"targetRef":{"kind":"Pod","uid":"terminating"},"conditions":{"terminating":true}}]});
        let mut foreign = ep.clone();
        foreign["metadata"]["namespace"] = json!("prod");
        let mut obsolete = ep.clone();
        obsolete["metadata"]["ownerReferences"][0]["uid"] = json!("old-service");
        obsolete["endpoints"][0]["targetRef"]["uid"] = json!("old-pod");
        let slices = json!({"items":[ep,foreign,obsolete]});
        let matched = collect(&classes, &configs, &ing, &svc, &slices);
        assert_eq!(matched.len(), 1);
        let r = matched.first().unwrap();
        assert_eq!(
            (&*r.host, &*r.lb_resource, &*r.pod_uid, r.port),
            ("api.example.test", "alb-one", "pod-one", 8080)
        );
        let mut wrong = classes.clone();
        wrong["items"][0]["spec"]["controller"] = json!("example.test/other");
        assert!(collect(&wrong, &configs, &ing, &svc, &slices).is_empty());
    }
}
