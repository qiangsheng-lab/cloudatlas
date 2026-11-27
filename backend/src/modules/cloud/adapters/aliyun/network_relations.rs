//! Only provider identifiers certify topology. Each paginated list returns the
//! positively identified records even when a later page is unavailable.
use super::*;
use futures_util::{stream, StreamExt};
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Copy)]
pub(super) enum Inventory {
    Instances,
    Disks,
    Snapshots,
    Vpcs,
    Clbs,
    Rds,
}
use Inventory::*;
impl Inventory {
    fn action(self) -> &'static str {
        match self {
            Instances => "DescribeInstances",
            Disks => "DescribeDisks",
            Snapshots => "DescribeSnapshots",
            Vpcs => "DescribeVpcs",
            Clbs => "DescribeLoadBalancers",
            Rds => "DescribeDBInstances",
        }
    }
    fn array(self) -> &'static str {
        match self {
            Instances => "/Instances/Instance",
            Disks => "/Disks/Disk",
            Snapshots => "/Snapshots/Snapshot",
            Vpcs => "/Vpcs/Vpc",
            Clbs => "/LoadBalancers/LoadBalancer",
            Rds => "/Items/DBInstance",
        }
    }
    fn parse(self, body: &Value, region: &str) -> Vec<DiscoveredResource> {
        match self{
        Instances=>parse_ecs_instances(body,region),Disks=>parse_ecs_disks(body,region),
        Snapshots=>parse_ecs_snapshots(body,region),Clbs=>parse_slb_instances(body,region),Rds=>parse_rds_instances(body,region),
        Vpcs=>body.pointer(self.array()).and_then(Value::as_array).into_iter().flatten().map(|v| {
            let id=v["VpcId"].as_str().unwrap_or_default();
            DiscoveredResource{cloud_resource_id:id.into(),resource_name:v["VpcName"].as_str().filter(|s|!s.is_empty()).unwrap_or(id).into(),
                resource_type:"vpc".into(),region:Some(region.to_owned()),tags:tags_from_ecs_tag_list(&v["Tags"]),
                meta:json!({"cidr_block":v["CidrBlock"].as_str(),"status":v["Status"].as_str()})}
        }).collect()
    }
    }
    fn scope(self, region: &str) -> (String, &'static str) {
        match self {
            Vpcs => (format!("vpc.{region}.aliyuncs.com"), "2016-04-28"),
            Clbs => (SLB_ENDPOINT.to_owned(), SLB_VERSION),
            Rds => (RDS_ENDPOINT.to_owned(), RDS_VERSION),
            _ => (format!("ecs.{region}.aliyuncs.com"), ECS_VERSION),
        }
    }
}

async fn pages<F, Fut>(
    kind: Inventory,
    region: &str,
    mut fetch: F,
) -> (Vec<DiscoveredResource>, bool)
where
    F: FnMut(u32) -> Fut,
    Fut: std::future::Future<Output = AppResult<Value>>,
{
    let mut records = Vec::new();
    let mut ids = HashSet::new();
    let mut total = None;
    for page in 1u32.. {
        let body = match fetch(page).await {
            Ok(body) => body,
            Err(error) => {
                tracing::warn!(region,action=kind.action(),%error,"Provider listing incomplete");
                break;
            }
        };
        let total_key = if matches!(kind, Rds) {
            "TotalRecordCount"
        } else {
            "TotalCount"
        };
        let Some(count) = body[total_key].as_u64() else {
            break;
        };
        if !body.pointer(kind.array()).is_some_and(Value::is_array)
            || total.is_some_and(|n| n != count)
        {
            break;
        }
        total = Some(count);
        // A response carrying an explicit conflicting region cannot establish scope.
        if body
            .pointer(kind.array())
            .and_then(Value::as_array)
            .is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["RegionId"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty() && id != region)
                })
            })
        {
            break;
        }
        let batch = kind.parse(&body, region);
        let progress = !batch.is_empty();
        let mut valid = true;
        for resource in batch {
            if resource.cloud_resource_id.is_empty()
                || !ids.insert(resource.cloud_resource_id.clone())
            {
                valid = false;
                continue;
            }
            records.push(resource);
        }
        if !valid || records.len() as u64 > count {
            break;
        }
        if records.len() as u64 == count {
            return (records, true);
        }
        if !progress {
            break;
        }
    }
    (records, false)
}

fn default_ecs_backends(body: &Value, id: &str) -> (Vec<String>, bool) {
    let mut servers = BTreeSet::new();
    if body["LoadBalancerId"].as_str() != Some(id) {
        return (Vec::new(), false);
    }
    let Some(rows) = body
        .pointer("/BackendServers/BackendServer")
        .and_then(Value::as_array)
    else {
        return (Vec::new(), false);
    };
    let mut complete = true;
    for s in rows {
        match s["Type"].as_str() {
            Some("ecs") => match s["ServerId"].as_str().filter(|s| !s.is_empty()) {
                Some(id) => {
                    servers.insert(id.to_owned());
                }
                None => complete = false,
            },
            Some("eni" | "eci") => {}
            _ => complete = false,
        }
    }
    (servers.into_iter().collect(), complete)
}

impl AliyunAdapter {
    pub(super) async fn relation_inventory(
        &self,
        region: &str,
        kind: Inventory,
    ) -> (Vec<DiscoveredResource>, bool) {
        let (endpoint, version) = kind.scope(region);
        pages(kind, region, |page| {
            let params = BTreeMap::from([
                ("Action".into(), kind.action().into()),
                ("Version".into(), version.into()),
                ("RegionId".into(), region.into()),
                (
                    "PageSize".into(),
                    if matches!(kind, Rds) { "30" } else { "50" }.into(),
                ),
                ("PageNumber".into(), page.to_string()),
            ]);
            self.call(&endpoint, params)
        })
        .await
    }
    pub(super) async fn clb_backends(
        &self,
        region: &str,
        lbs: Vec<DiscoveredResource>,
    ) -> (Vec<DiscoveredResource>, bool) {
        let mut results=stream::iter(lbs).map(|mut lb| async move {
            let params=BTreeMap::from([("Action".into(),"DescribeLoadBalancerAttribute".into()),
                ("Version".into(),SLB_VERSION.into()),("RegionId".into(),region.into()),("LoadBalancerId".into(),lb.cloud_resource_id.clone())]);
            let detail = match self.call(SLB_ENDPOINT, params).await {
                Ok(body) => Some(body),
                Err(error) => {
                    tracing::warn!(region,id=%lb.cloud_resource_id,%error,"CLB backend registration unavailable");
                    None
                },
            };
            let (ids, confirmed) = if let Some(body) = detail.as_ref() {
                if body["LoadBalancerId"].as_str()==Some(&lb.cloud_resource_id) {
                    if let Some(vpc)=body["VpcId"].as_str().filter(|id|!id.is_empty()){lb.meta["vpc_id"]=json!(vpc)}
                }
                default_ecs_backends(body, &lb.cloud_resource_id)
            } else { (vec![], false) };
            if self.lb_backend_discovery { self.detailed_clb(region,&mut lb,detail.as_ref()).await; }
            lb.meta["registered_ecs_ids"]=json!(ids);
            lb.meta["backend_coverage"]=json!(if confirmed{"clb_default_group"}else{"unconfirmed_clb_default_group"});
            (lb,confirmed)
        }).buffer_unordered(4);
        let mut complete = true;
        let mut records = Vec::new();
        while let Some((lb, ok)) = results.next().await {
            records.push(lb);
            complete &= ok;
        }
        (records, complete)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_group_uses_typed_ids_and_rejects_incomplete_or_foreign_details() {
        let body = json!({"LoadBalancerId":"lb","BackendServers":{"BackendServer":[{"Type":"ecs","ServerId":"i1"},
            {"Type":"eni","ServerId":"eni1","ServerIp":"192.0.2.1"},{"Type":"ecs","ServerId":"i1"}]}});
        assert_eq!(default_ecs_backends(&body, "lb"), (vec!["i1".into()], true));
        assert!(!default_ecs_backends(&body, "other").1);
        let incomplete = json!({"LoadBalancerId":"lb","BackendServers":{"BackendServer":[{"Type":"ecs","ServerId":"i1"},{"ServerIp":"192.0.2.23"}]}});
        assert_eq!(
            default_ecs_backends(&incomplete, "lb"),
            (vec!["i1".into()], false)
        );
        assert_eq!(
            default_ecs_backends(
                &json!({"LoadBalancerId":"lb","BackendServers":{"BackendServer":[]}}),
                "lb"
            ),
            (vec![], true)
        );
    }
    #[tokio::test]
    async fn vpc_listing_preserves_verified_pages_and_detects_missing_repeated_or_failed_pages() {
        let first = json!({"TotalCount":2,"Vpcs":{"Vpc":[{"VpcId":"vpc-a","VpcName":"mesh","CidrBlock":"10.0.0.0/16"}]}});
        let next = json!({"TotalCount":2,"Vpcs":{"Vpc":[{"VpcId":"vpc-b"}]}});
        for tail in [
            Some(next),
            Some(first.clone()),
            Some(json!({"TotalCount":2})),
            None,
        ] {
            let good = tail
                .as_ref()
                .is_some_and(|v| v.pointer("/Vpcs/Vpc/0/VpcId") == Some(&json!("vpc-b")));
            let (rows, complete) = pages(Vpcs, "east", |n| {
                std::future::ready(if n == 1 {
                    Ok(first.clone())
                } else {
                    tail.clone()
                        .ok_or_else(|| AppError::Cloud("no access".into()))
                })
            })
            .await;
            assert_eq!(complete, good);
            assert_eq!(rows.len(), if good { 2 } else { 1 });
            assert_eq!(rows[0].resource_type, "vpc");
            assert_eq!(rows[0].meta["cidr_block"], "10.0.0.0/16");
        }
    }
}
