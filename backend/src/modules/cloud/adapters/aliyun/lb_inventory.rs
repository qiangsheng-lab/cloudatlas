//! Account-opt-in inventory. A group owned by a CLB, or in the same VPC as an
//! ALB/NLB, is not sufficient evidence that the load balancer uses that group.
use super::*;
use futures_util::{stream, StreamExt};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};

type Params = BTreeMap<String, String>;
trait ReadRpc {
    async fn read(&self, action: &str, params: Params) -> AppResult<Value>;
}
struct RegionalRpc<'a> {
    adapter: &'a AliyunAdapter,
    endpoint: &'a str,
    version: &'static str,
    region: &'a str,
}
impl ReadRpc for RegionalRpc<'_> {
    async fn read(&self, action: &str, mut params: Params) -> AppResult<Value> {
        params.insert("Action".into(), action.into());
        params.insert("Version".into(), self.version.into());
        params.insert("RegionId".into(), self.region.into());
        self.adapter.call(self.endpoint, params).await
    }
}

fn params(fields: &[(&str, &str)]) -> Params {
    fields
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
fn field<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row[key].as_str().filter(|s| !s.is_empty())
}
fn number(row: &Value, key: &str) -> Option<i64> {
    row[key].as_i64().or_else(|| field(row, key)?.parse().ok())
}

#[derive(Default)]
struct Rows {
    values: Vec<Value>,
    issue: Option<String>,
}
async fn rows(
    rpc: &impl ReadRpc,
    action: &str,
    mut query: Params,
    path: &str,
    paged: bool,
) -> Rows {
    let mut rows = Rows::default();
    let mut seen = HashSet::new();
    let mut expected = None;
    if paged {
        query.insert("MaxResults".into(), "100".into());
    }
    let issue = loop {
        let body = match rpc.read(action, query.clone()).await {
            Ok(body) => body,
            Err(e) => {
                tracing::warn!(action, error=%e, "Aliyun inventory request failed");
                break "request failed";
            }
        };
        let Some(items) = body.pointer(path).and_then(Value::as_array) else {
            break "missing result list";
        };
        rows.values.extend(items.iter().cloned());
        if !paged {
            return rows;
        }
        // ECS explicitly documents that TotalCount has no meaning in cursor mode.
        if action != "DescribeNetworkInterfaces" {
            if let Some(count) = body["TotalCount"].as_u64() {
                if expected.replace(count).is_some_and(|old| old != count) {
                    break "total changed during pagination";
                }
            }
        }
        match &body["NextToken"] {
            Value::Null => {}
            Value::String(token) if token.is_empty() => {}
            Value::String(token) => {
                if !seen.insert(token.clone()) {
                    break "repeated pagination token";
                }
                if items.is_empty() || seen.len() >= 10_000 {
                    break "pagination made no progress or exceeded limit";
                }
                query.insert("NextToken".into(), token.clone());
                continue;
            }
            _ => break "malformed pagination token",
        }
        if expected.is_some_and(|n| n != rows.values.len() as u64) {
            break "incomplete page count";
        }
        return rows;
    };
    rows.issue = Some(format!("{action}: {issue}"));
    rows
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Binding {
    kind: &'static str,
    listener_id: Option<String>,
    protocol: Option<String>,
    listener_port: Option<i64>,
    backend_port: Option<i64>,
    status: Option<String>,
    rule_id: Option<String>,
    rule_status: Option<String>,
    weight: Option<i64>,
    condition_types: Vec<String>,
    hosts: Vec<String>,
    paths: Vec<String>,
}
#[derive(Debug, Serialize)]
struct Member {
    target_type: String,
    target_id: String,
    group_id: String,
    group_kind: &'static str,
    server_ip: Option<String>,
    port: Option<i64>,
    weight: Option<i64>,
    role: Option<String>,
    status: Option<String>,
    health: Option<String>,
    bindings: Vec<Binding>,
}
#[derive(Default)]
struct Collection {
    // Group kind matters on CLB: default, virtual and primary/secondary use different APIs.
    groups: BTreeMap<(&'static str, String), BTreeSet<Binding>>,
    members: Vec<Member>,
    issues: BTreeSet<String>,
}
impl Collection {
    fn issue(&mut self, message: impl Into<String>) {
        self.issues.insert(message.into());
    }
    fn take_rows(&mut self, result: Rows) -> Vec<Value> {
        if let Some(issue) = result.issue {
            self.issue(issue);
        }
        result.values
    }
    fn bind(&mut self, kind: &'static str, id: &str, binding: Binding) {
        self.groups
            .entry((kind, id.into()))
            .or_default()
            .insert(binding);
    }
    fn member(
        &mut self,
        row: &Value,
        group: &str,
        kind: &'static str,
        bindings: &BTreeSet<Binding>,
        classic: bool,
    ) {
        let Some(ty) = field(row, if classic { "Type" } else { "ServerType" }) else {
            self.issue(format!("missing member type in {group}"));
            return;
        };
        let ty = ty.to_ascii_lowercase();
        let id = field(row, "ServerId")
            .or_else(|| (ty == "ip").then(|| field(row, "ServerIp")).flatten());
        let Some(id) = id else {
            self.issue(format!("missing {ty} member ID in {group}"));
            return;
        };
        if !matches!(ty.as_str(), "ecs" | "eni" | "eci" | "fc" | "ip") {
            self.issue(format!("unsupported member type {ty} in {group}"));
        }
        self.members.push(Member {
            target_type: ty,
            target_id: id.into(),
            group_id: group.into(),
            group_kind: kind,
            server_ip: field(row, "ServerIp").map(str::to_owned),
            port: number(row, "Port"),
            weight: number(row, "Weight"),
            role: if kind == "primary_secondary" {
                field(row, "ServerType").map(str::to_ascii_lowercase)
            } else {
                None
            },
            status: field(row, "Status").map(str::to_owned),
            health: field(row, "HealthStatus").map(str::to_owned),
            bindings: bindings.iter().cloned().collect(),
        });
    }
    fn finish(self, lb: &mut DiscoveredResource, product: &str) -> bool {
        let ok = self.issues.is_empty();
        lb.meta["lb_type"] = json!(product);
        lb.meta["lb_backend_inventory"] =
            json!({"product":product,"complete":ok,"members":self.members,"issues":self.issues});
        ok
    }
}

fn listener(row: &Value) -> Binding {
    Binding {
        kind: "listener",
        listener_id: field(row, "ListenerId").map(str::to_owned),
        protocol: field(row, "ListenerProtocol").map(str::to_owned),
        listener_port: number(row, "ListenerPort"),
        status: field(row, "ListenerStatus")
            .or_else(|| field(row, "Status"))
            .map(str::to_owned),
        ..Default::default()
    }
}
fn actions(c: &mut Collection, actions: &Value, binding: Binding) {
    let Some(actions) = actions.as_array().filter(|a| !a.is_empty()) else {
        c.issue("missing forwarding actions");
        return;
    };
    for action in actions {
        let (path, kind) = match field(action, "Type") {
            Some("ForwardGroup") => ("/ForwardGroupConfig/ServerGroupTuples", binding.kind),
            Some("TrafficMirror") => (
                "/TrafficMirrorConfig/MirrorGroupConfig/ServerGroupTuples",
                "mirror",
            ),
            Some(
                "FixedResponse" | "Redirect" | "Rewrite" | "InsertHeader" | "RemoveHeader"
                | "TrafficLimit" | "Cors",
            ) => continue,
            _ => {
                c.issue("unsupported ALB forwarding action");
                continue;
            }
        };
        let Some(tuples) = action
            .pointer(path)
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
        else {
            c.issue("missing ALB server group tuples");
            continue;
        };
        for tuple in tuples {
            if let Some(id) = field(tuple, "ServerGroupId") {
                c.bind(
                    "server_group",
                    id,
                    Binding {
                        kind,
                        weight: number(tuple, "Weight"),
                        ..binding.clone()
                    },
                );
            } else {
                c.issue("missing ALB target group ID");
            }
        }
    }
}

#[derive(Default)]
struct GroupCatalog {
    by_lb: BTreeMap<String, BTreeSet<String>>,
    issues: BTreeSet<String>,
}
async fn group_catalog(rpc: &impl ReadRpc, region: &str) -> GroupCatalog {
    let mut catalog = GroupCatalog::default();
    let result = rows(
        rpc,
        "ListServerGroups",
        Params::new(),
        "/ServerGroups",
        true,
    )
    .await;
    catalog.issues.extend(result.issue);
    let mut ids = HashSet::new();
    for item in result.values {
        if field(&item, "RegionId").is_some_and(|r| r != region) {
            catalog
                .issues
                .insert("ListServerGroups: foreign region".into());
            continue;
        }
        let Some(group) = field(&item, "ServerGroupId") else {
            catalog
                .issues
                .insert("ListServerGroups: missing group ID".into());
            continue;
        };
        if !ids.insert(group.to_owned()) {
            catalog
                .issues
                .insert("ListServerGroups: duplicate group".into());
        }
        // The SDK omits the optional array for unassociated groups. Exact bindings
        // are independently enumerated via listeners and ALB rules.
        if item["RelatedLoadBalancerIds"].is_null() {
            continue;
        }
        let Some(lbs) = item["RelatedLoadBalancerIds"].as_array() else {
            catalog
                .issues
                .insert("ListServerGroups: invalid related IDs".into());
            continue;
        };
        for lb in lbs {
            if let Some(lb) = lb.as_str().filter(|id| !id.is_empty()) {
                catalog
                    .by_lb
                    .entry(lb.into())
                    .or_default()
                    .insert(group.into());
            } else {
                catalog
                    .issues
                    .insert("ListServerGroups: invalid associated LB".into());
            }
        }
    }
    catalog
}

async fn modern_lb(
    rpc: &impl ReadRpc,
    region: &str,
    lb: &str,
    alb: bool,
    catalog: &GroupCatalog,
) -> Collection {
    let mut c = Collection::default();
    c.issues.clone_from(&catalog.issues);
    let l = rows(
        rpc,
        "ListListeners",
        params(&[("LoadBalancerIds.1", lb)]),
        "/Listeners",
        true,
    )
    .await;
    let mut listeners = BTreeMap::new();
    for row in c.take_rows(l) {
        if field(&row, "LoadBalancerId") != Some(lb)
            || field(&row, "RegionId").is_some_and(|r| r != region)
        {
            c.issue("ListListeners: foreign or missing identity");
            continue;
        }
        let Some(id) = field(&row, "ListenerId") else {
            c.issue("ListListeners: missing listener ID");
            continue;
        };
        let binding = listener(&row);
        if listeners.insert(id.to_owned(), binding.clone()).is_some() {
            c.issue("ListListeners: duplicate listener");
            continue;
        }
        if alb {
            actions(&mut c, &row["DefaultActions"], binding);
        } else if let Some(group) = field(&row, "ServerGroupId") {
            c.bind("server_group", group, binding);
        } else {
            c.issue("ListListeners: missing NLB target group");
        }
    }
    if alb {
        let rules = rows(
            rpc,
            "ListRules",
            params(&[("LoadBalancerIds.1", lb)]),
            "/Rules",
            true,
        )
        .await;
        let mut rule_ids = HashSet::new();
        for row in c.take_rows(rules) {
            let (Some(id), Some(listener_id)) = (field(&row, "RuleId"), field(&row, "ListenerId"))
            else {
                c.issue("ListRules: missing rule/listener ID");
                continue;
            };
            if field(&row, "LoadBalancerId") != Some(lb) || !rule_ids.insert(id.to_owned()) {
                c.issue("ListRules: foreign or duplicate rule");
                continue;
            }
            let conditions = |kind: &str, config: &str| -> Vec<String> {
                row["RuleConditions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|condition| condition["Type"] == kind)
                    .flat_map(|condition| {
                        condition[config]["Values"].as_array().into_iter().flatten()
                    })
                    .filter_map(Value::as_str)
                    .filter(|v| v.len() <= 2048)
                    .map(|v| {
                        if kind == "Host" {
                            v.to_ascii_lowercase()
                        } else {
                            v.to_owned()
                        }
                    })
                    .collect()
            };
            let binding = Binding {
                kind: "rule",
                hosts: conditions("Host", "HostConfig"),
                paths: conditions("Path", "PathConfig"),
                listener_id: Some(listener_id.into()),
                rule_id: Some(id.into()),
                rule_status: field(&row, "RuleStatus").map(str::to_owned),
                // Keep condition kinds, never authorization-header or cookie values.
                condition_types: row["RuleConditions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| field(v, "Type").map(str::to_owned))
                    .collect(),
                ..listeners.get(listener_id).cloned().unwrap_or_default()
            };
            actions(&mut c, &row["RuleActions"], binding);
        }
    }
    if let Some(groups) = catalog.by_lb.get(lb) {
        for group in groups {
            if !c.groups.contains_key(&("server_group", group.clone())) {
                // Explicit product-level binding, but a concurrent change or unavailable
                // listener/rule means its role could still be mirror/zero-weight.
                c.bind(
                    "server_group",
                    group,
                    Binding {
                        kind: "associated",
                        ..Default::default()
                    },
                );
                c.issue(format!(
                    "missing listener or rule for associated group {group}"
                ));
            }
        }
    }
    for ((kind, id), bindings) in std::mem::take(&mut c.groups) {
        let servers = rows(
            rpc,
            "ListServerGroupServers",
            params(&[("ServerGroupId", &id)]),
            "/Servers",
            true,
        )
        .await;
        if let Some(reason) = &servers.issue {
            c.issue(format!("{id}: {reason}"));
        }
        let mut seen = HashSet::new();
        for row in servers.values {
            if field(&row, "ServerGroupId") != Some(&id)
                || field(&row, "RegionId").is_some_and(|r| r != region)
            {
                c.issue(format!("foreign or missing member scope for {id}"));
                continue;
            }
            if !seen.insert((
                row["ServerType"].clone().to_string(),
                row["ServerId"].clone().to_string(),
                row["ServerIp"].clone().to_string(),
                number(&row, "Port"),
            )) {
                c.issue(format!("duplicate member in {id}"));
                continue;
            }
            c.member(&row, &id, kind, &bindings, false);
        }
    }
    c
}

async fn classic_listeners(rpc: &impl ReadRpc, lb: &str, c: &mut Collection) {
    let result = rows(
        rpc,
        "DescribeLoadBalancerListeners",
        params(&[("LoadBalancerId.1", lb)]),
        "/Listeners",
        true,
    )
    .await;
    let mut seen = HashSet::new();
    for row in c.take_rows(result) {
        let binding = listener(&row);
        let (Some(protocol), Some(port)) = (&binding.protocol, binding.listener_port) else {
            c.issue("CLB listener lacks protocol or port");
            continue;
        };
        if field(&row, "LoadBalancerId") != Some(lb) || !seen.insert((protocol.clone(), port)) {
            c.issue("foreign or duplicate CLB listener");
            continue;
        }
        if row
            .pointer("/HTTPListenerConfig/ListenerForward")
            .and_then(Value::as_str)
            == Some("on")
        {
            continue;
        }
        let cfg = &row[format!("{}ListenerConfig", protocol.to_ascii_uppercase())];
        if let Some(id) = field(cfg, "MasterSlaveServerGroupId")
            .or_else(|| field(&row, "MasterSlaveServerGroupId"))
        {
            c.bind("primary_secondary", id, binding.clone());
        } else if let Some(id) = field(&row, "VServerGroupId") {
            c.bind("virtual", id, binding.clone());
        } else if let Some(p) = number(&row, "BackendServerPort").filter(|p| *p > 0) {
            c.bind(
                "default",
                "default",
                Binding {
                    backend_port: Some(p),
                    ..binding.clone()
                },
            );
        } else {
            c.issue("CLB listener lacks a verifiable backend group");
        }
        if !matches!(protocol.as_str(), "http" | "https") {
            continue;
        }
        let result = rows(
            rpc,
            "DescribeRules",
            params(&[
                ("LoadBalancerId", lb),
                ("ListenerPort", &port.to_string()),
                ("ListenerProtocol", protocol),
            ]),
            "/Rules/Rule",
            false,
        )
        .await;
        for rule in c.take_rows(result) {
            match (field(&rule, "RuleId"), field(&rule, "VServerGroupId")) {
                (Some(id), Some(group)) => c.bind(
                    "virtual",
                    group,
                    Binding {
                        kind: "rule",
                        rule_id: Some(id.into()),
                        ..binding.clone()
                    },
                ),
                _ => c.issue("DescribeRules: missing rule or group ID"),
            }
        }
    }
}

async fn classic_groups(rpc: &impl ReadRpc, lb: &str, c: &mut Collection, virtual_groups: bool) {
    let (action, path, key, kind) = if virtual_groups {
        (
            "DescribeVServerGroups",
            "/VServerGroups/VServerGroup",
            "VServerGroupId",
            "virtual",
        )
    } else {
        (
            "DescribeMasterSlaveServerGroups",
            "/MasterSlaveServerGroups/MasterSlaveServerGroup",
            "MasterSlaveServerGroupId",
            "primary_secondary",
        )
    };
    let mut query = params(&[("LoadBalancerId", lb), ("IncludeListener", "true")]);
    if virtual_groups {
        query.insert("IncludeRule".into(), "true".into());
    }
    let result = rows(rpc, action, query, path, false).await;
    for row in c.take_rows(result) {
        let Some(group) = field(&row, key) else {
            c.issue(format!("{action}: missing group ID"));
            continue;
        };
        let associated = &row["AssociatedObjects"];
        // Some CLB regions omit AssociatedObjects for unbound groups. The listener
        // and rule inventory above independently enumerates actual bindings.
        if associated.is_null() {
            continue;
        }
        for (path, key) in [("/Listeners/Listener", "listener"), ("/Rules/Rule", "rule")] {
            let Some(nodes) = associated.pointer(path) else {
                continue;
            };
            let Some(nodes) = nodes.as_array() else {
                c.issue(format!("{action}: invalid associated objects"));
                continue;
            };
            for node in nodes {
                let binding = if key == "rule" {
                    let Some(id) = field(node, "RuleId") else {
                        c.issue(format!("{action}: missing rule ID"));
                        continue;
                    };
                    Binding {
                        kind: "rule",
                        rule_id: Some(id.into()),
                        ..Default::default()
                    }
                } else {
                    let (Some(proto), Some(port)) = (field(node, "Protocol"), number(node, "Port"))
                    else {
                        c.issue(format!("{action}: incomplete associated listener"));
                        continue;
                    };
                    Binding {
                        kind: "listener",
                        protocol: Some(proto.into()),
                        listener_port: Some(port),
                        ..Default::default()
                    }
                };
                let already_seen =
                    c.groups
                        .get(&(kind, group.to_owned()))
                        .is_some_and(|bindings| {
                            bindings.iter().any(|b| {
                                if key == "rule" {
                                    b.rule_id == binding.rule_id
                                } else {
                                    b.kind == "listener"
                                        && b.protocol == binding.protocol
                                        && b.listener_port == binding.listener_port
                                }
                            })
                        });
                if !already_seen {
                    c.bind(kind, group, binding);
                }
            }
        }
    }
}

async fn classic_lb(rpc: &impl ReadRpc, lb: &str, default: Option<&Value>) -> Collection {
    let mut c = Collection::default();
    classic_listeners(rpc, lb, &mut c).await;
    classic_groups(rpc, lb, &mut c, true).await;
    classic_groups(rpc, lb, &mut c, false).await;
    for ((kind, id), bindings) in std::mem::take(&mut c.groups) {
        let (body, path) = if kind == "default" {
            let Some(body) = default.filter(|b| field(b, "LoadBalancerId") == Some(lb)) else {
                c.issue("CLB default group detail unavailable");
                continue;
            };
            (body.clone(), "/BackendServers/BackendServer")
        } else {
            let (action, group_key, member_path) = if kind == "virtual" {
                (
                    "DescribeVServerGroupAttribute",
                    "VServerGroupId",
                    "/BackendServers/BackendServer",
                )
            } else {
                (
                    "DescribeMasterSlaveServerGroupAttribute",
                    "MasterSlaveServerGroupId",
                    "/MasterSlaveBackendServers/MasterSlaveBackendServer",
                )
            };
            let body = match rpc.read(action, params(&[(group_key, &id)])).await {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(action,group_id=%id,error=%e,"CLB group detail unavailable");
                    c.issue(format!("{action} {id}: request failed"));
                    continue;
                }
            };
            if field(&body, group_key) != Some(&id)
                || field(&body, "LoadBalancerId").is_some_and(|scope| scope != lb)
            {
                c.issue(format!("{action}: foreign group {id}"));
                continue;
            }
            (body, member_path)
        };
        if let Some(members) = body.pointer(path).and_then(Value::as_array) {
            for row in members {
                c.member(row, &id, kind, &bindings, true);
            }
        } else {
            c.issue(format!("CLB group {id}: missing member list"));
        }
    }
    c
}

impl AliyunAdapter {
    pub(super) async fn detailed_clb(
        &self,
        region: &str,
        lb: &mut DiscoveredResource,
        detail: Option<&Value>,
    ) {
        let rpc = RegionalRpc {
            adapter: self,
            endpoint: SLB_ENDPOINT,
            version: SLB_VERSION,
            region,
        };
        let inventory = classic_lb(&rpc, &lb.cloud_resource_id, detail).await;
        inventory.finish(lb, "clb");
    }

    pub(super) async fn detailed_modern(
        &self,
        region: &str,
        endpoint: &str,
        product: &str,
        lbs: Vec<DiscoveredResource>,
    ) -> Vec<DiscoveredResource> {
        if !self.lb_backend_discovery || lbs.is_empty() {
            return lbs;
        }
        let rpc = RegionalRpc {
            adapter: self,
            endpoint,
            version: if product == "alb" {
                ALB_VERSION
            } else {
                NLB_VERSION
            },
            region,
        };
        let catalog = group_catalog(&rpc, region).await;
        stream::iter(lbs)
            .map(|mut lb| {
                let rpc = &rpc;
                let catalog = &catalog;
                async move {
                    let inventory = modern_lb(
                        rpc,
                        region,
                        &lb.cloud_resource_id,
                        product == "alb",
                        catalog,
                    )
                    .await;
                    inventory.finish(&mut lb, product);
                    lb
                }
            })
            .buffer_unordered(4)
            .collect()
            .await
    }
    pub(super) async fn discover_enis(&self, region: &str) -> (Vec<DiscoveredResource>, bool) {
        let endpoint = format!("ecs.{region}.aliyuncs.com");
        let rpc = RegionalRpc {
            adapter: self,
            endpoint: &endpoint,
            version: ECS_VERSION,
            region,
        };
        collect_enis(&rpc, region).await
    }
}

async fn collect_enis(rpc: &impl ReadRpc, region: &str) -> (Vec<DiscoveredResource>, bool) {
    let result = rows(
        rpc,
        "DescribeNetworkInterfaces",
        Params::new(),
        "/NetworkInterfaceSets/NetworkInterfaceSet",
        true,
    )
    .await;
    let mut complete = result.issue.is_none();
    let mut seen = HashSet::new();
    let mut records = Vec::new();
    for row in result.values {
        let Some(id) = field(&row, "NetworkInterfaceId") else {
            complete = false;
            continue;
        };
        if !seen.insert(id.to_owned()) || field(&row, "RegionId").is_some_and(|r| r != region) {
            complete = false;
            continue;
        }
        let mut ips = BTreeSet::new();
        let mut add_ip = |val: Option<&str>| {
            if let Some(ip) = val.and_then(|s| s.parse::<std::net::IpAddr>().ok()) {
                ips.insert(ip.to_string());
            } else {
                complete = false;
            }
        };
        if let Some(primary) = field(&row, "PrivateIpAddress") {
            add_ip(Some(primary));
        }
        for (path, key) in [
            ("/PrivateIpSets/PrivateIpSet", "PrivateIpAddress"),
            ("/Ipv6Sets/Ipv6Set", "Ipv6Address"),
        ] {
            if let Some(list) = row.pointer(path) {
                match list.as_array() {
                    Some(items) => {
                        for item in items {
                            add_ip(field(item, key));
                        }
                    }
                    None => {
                        add_ip(None);
                    }
                }
            }
        }
        if ips.is_empty() || field(&row, "VpcId").is_none() {
            complete = false;
        }
        let instance =
            field(&row, "InstanceId").or_else(|| field(&row["Attachment"], "InstanceId"));
        records.push(DiscoveredResource {cloud_resource_id:id.into(),resource_name:field(&row,"NetworkInterfaceName").unwrap_or(id).into(),
            resource_type:"eni".into(),region:Some(region.into()),tags:tags_from_ecs_tag_list(&row["Tags"]),
            meta:json!({"private_ips":ips,"vpc_id":field(&row,"VpcId"),"instance_id":instance,"status":field(&row,"Status")})});
    }
    (records, complete)
}

pub(super) fn add_backend_issues(
    issues: &mut Vec<String>,
    lbs: &[DiscoveredResource],
    region: &str,
) {
    for lb in lbs {
        let inventory = &lb.meta["lb_backend_inventory"];
        if inventory["complete"].as_bool() == Some(false) {
            let details = inventory["issues"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            issues.push(format!(
                "{} backend inventory ({region}/{}): {details}",
                inventory["product"].as_str().unwrap_or("LB"),
                lb.cloud_resource_id
            ));
        }
    }
}

impl AliyunAdapter {
    pub(super) async fn load_balancer_inventory(
        &self,
        region: &str,
        endpoint: &str,
        product: &str,
    ) -> (Vec<DiscoveredResource>, bool) {
        let version = if product == "alb" {
            ALB_VERSION
        } else {
            NLB_VERSION
        };
        let parser = if product == "alb" {
            parse_alb_instances
        } else {
            parse_nlb_instances
        };
        if !self.lb_backend_discovery {
            return match self
                .discover_load_balancers(endpoint, version, region, parser)
                .await
            {
                Ok(lbs) => (lbs, true),
                Err(err) => {
                    tracing::warn!(region,product,error=%err,"Aliyun load balancer listing failed");
                    (Vec::new(), false)
                }
            };
        }
        let rpc = RegionalRpc {
            adapter: self,
            region,
            endpoint,
            version,
        };
        let result = rows(
            &rpc,
            "ListLoadBalancers",
            Params::new(),
            "/LoadBalancers",
            true,
        )
        .await;
        let mut complete = result.issue.is_none();
        let mut ids = HashSet::new();
        let valid: Vec<_> = result
            .values
            .into_iter()
            .filter(|row| {
                let ok = field(row, "LoadBalancerId").is_some_and(|s| ids.insert(s.to_owned()))
                    && field(row, "RegionId").is_none_or(|r| r == region);
                complete &= ok;
                ok
            })
            .collect();
        let lbs = parser(&json!({"LoadBalancers":valid}), region);
        (
            self.detailed_modern(region, endpoint, product, lbs).await,
            complete,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};

    struct Reply {
        action: &'static str,
        required: Vec<(&'static str, &'static str)>,
        response: Option<Value>,
    }
    fn reply(
        action: &'static str,
        required: Vec<(&'static str, &'static str)>,
        response: Value,
    ) -> Reply {
        Reply {
            action,
            required,
            response: Some(response),
        }
    }
    struct Fake(RefCell<VecDeque<Reply>>);
    impl Fake {
        fn new(replies: Vec<Reply>) -> Self {
            Self(RefCell::new(replies.into()))
        }
    }
    impl ReadRpc for Fake {
        async fn read(&self, action: &str, query: Params) -> AppResult<Value> {
            let mut replies = self.0.borrow_mut();
            let reply = replies.pop_front().expect("unexpected RPC call");
            assert_eq!(action, reply.action);
            for (key, value) in reply.required {
                assert_eq!(
                    query.get(key).map(String::as_str),
                    Some(value),
                    "wrong {action} parameter {key}"
                );
            }
            reply
                .response
                .ok_or_else(|| AppError::Cloud("denied".into()))
        }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                assert!(self.0.get_mut().is_empty(), "unused RPC fixtures");
            }
        }
    }
    #[test]
    fn discovery_is_explicitly_enabled_per_account() {
        let creds = json!({"access_key_id":"fixture","access_key_secret":"fixture"});
        for (config, expected) in [
            (json!({}), false),
            (json!({"lb_backend_discovery":"true"}), false),
            (json!({"lb_backend_discovery":true}), true),
        ] {
            assert_eq!(
                AliyunAdapter::from_credentials(&creds, &config)
                    .unwrap()
                    .lb_backend_discovery,
                expected
            );
        }
    }
    #[tokio::test]
    async fn alb_uses_default_forward_rule_and_mirror_tuples_and_never_uses_unattached_group() {
        let group =
            |id: &str, related: Value| json!({"ServerGroupId":id,"RelatedLoadBalancerIds":related});
        let target = |g: &str| json!({"Servers":[{"ServerGroupId":g,"ServerType":"Ecs","ServerId":"i-a","Port":80,"Weight":0,"Status":"Available"}]});
        let rpc = Fake::new(vec![
            reply(
                "ListServerGroups",
                vec![],
                json!({"NextToken":"second","ServerGroups":[group("unused",json!([]))]}),
            ),
            reply(
                "ListServerGroups",
                vec![("NextToken", "second")],
                json!({"ServerGroups":[group("default",json!(["lb"])),group("mirrored",json!(["other","lb"])),group("rule",json!(["lb"]))]}),
            ),
            reply(
                "ListListeners",
                vec![("LoadBalancerIds.1", "lb")],
                json!({"Listeners":[{"LoadBalancerId":"lb","ListenerId":"ls","ListenerPort":80,"ListenerProtocol":"HTTP","ListenerStatus":"Running","DefaultActions":[{"Type":"ForwardGroup","ForwardGroupConfig":{"ServerGroupTuples":[{"ServerGroupId":"default"}]}}]}]}),
            ),
            reply(
                "ListRules",
                vec![("LoadBalancerIds.1", "lb")],
                json!({"Rules":[{"LoadBalancerId":"lb","ListenerId":"ls","RuleId":"rule-id","RuleStatus":"Available","RuleConditions":[{"Type":"Header","HeaderConfig":{"Key":"Authorization","Values":["private fixture"]}}],"RuleActions":[{"Type":"TrafficMirror","TrafficMirrorConfig":{"MirrorGroupConfig":{"ServerGroupTuples":[{"ServerGroupId":"mirrored"}]}}},{"Type":"ForwardGroup","ForwardGroupConfig":{"ServerGroupTuples":[{"ServerGroupId":"rule","Weight":0}]}}]},
            {"LoadBalancerId":"lb","ListenerId":"ls","RuleId":"redirect","RuleActions":[{"Type":"Redirect"}]}]}),
            ),
            reply(
                "ListServerGroupServers",
                vec![("ServerGroupId", "default")],
                target("default"),
            ),
            reply(
                "ListServerGroupServers",
                vec![("ServerGroupId", "mirrored")],
                target("mirrored"),
            ),
            reply(
                "ListServerGroupServers",
                vec![("ServerGroupId", "rule")],
                target("rule"),
            ),
        ]);
        let catalog = group_catalog(&rpc, "east").await;
        let result = modern_lb(&rpc, "east", "lb", true, &catalog).await;
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        assert_eq!(result.members.len(), 3);
        assert_eq!(result.members[0].bindings[0].kind, "listener");
        assert_eq!(result.members[1].bindings[0].kind, "mirror");
        let rule = &result.members[2].bindings[0];
        assert_eq!(
            (rule.weight, rule.kind, rule.condition_types.as_slice()),
            (Some(0), "rule", ["Header".to_owned()].as_slice())
        );
        assert_eq!(result.members[2].weight, Some(0));
        assert_eq!(rule.status.as_deref(), Some("Running"));
        assert!(!serde_json::to_string(rule)
            .unwrap()
            .contains("private fixture"));
    }
    #[tokio::test]
    async fn nlb_failed_pages_preserve_typed_members_and_do_not_authorize_retraction() {
        let rpc = Fake::new(vec![
            reply(
                "ListListeners",
                vec![],
                json!({"Listeners":[{"LoadBalancerId":"lb","ListenerId":"ls","ServerGroupId":"a"}]}),
            ),
            reply(
                "ListServerGroupServers",
                vec![("ServerGroupId", "a")],
                json!({"Servers":[{"ServerGroupId":"a","ServerType":"Eni","ServerId":"eni-a"},{"ServerGroupId":"a","ServerType":"Ip","ServerIp":"10.0.0.2"},{"ServerGroupId":"other","ServerType":"Ecs","ServerId":"i-foreign"}],"NextToken":"next"}),
            ),
            Reply {
                action: "ListServerGroupServers",
                required: vec![("NextToken", "next")],
                response: None,
            },
        ]);
        let result = modern_lb(&rpc, "east", "lb", false, &GroupCatalog::default()).await;
        assert!(!result.issues.is_empty());
        assert_eq!(
            result
                .members
                .iter()
                .map(|m| (m.target_type.as_str(), m.target_id.as_str()))
                .collect::<Vec<_>>(),
            [("eni", "eni-a"), ("ip", "10.0.0.2")]
        );
    }
    #[tokio::test]
    async fn regional_association_alone_remains_partial_and_orphans_are_excluded() {
        let rpc = Fake::new(vec![
            reply(
                "ListServerGroups",
                vec![],
                json!({"ServerGroups":[{"ServerGroupId":"g","RelatedLoadBalancerIds":["lb"]},{"ServerGroupId":"orphan"}]}),
            ),
            Reply {
                action: "ListListeners",
                required: vec![],
                response: None,
            },
            reply(
                "ListServerGroupServers",
                vec![("ServerGroupId", "g")],
                json!({"Servers":[{"ServerGroupId":"g","ServerType":"Ecs","ServerId":"i-a"}]}),
            ),
        ]);
        let result = modern_lb(
            &rpc,
            "east",
            "lb",
            false,
            &group_catalog(&rpc, "east").await,
        )
        .await;
        assert_eq!(result.members.len(), 1);
        assert_eq!(result.members[0].bindings[0].kind, "associated");
        assert!(!result.issues.is_empty());
    }
    #[tokio::test]
    async fn clb_default_virtual_rule_and_primary_secondary_require_a_bound_group() {
        let rpc = Fake::new(vec![
            reply(
                "DescribeLoadBalancerListeners",
                vec![("LoadBalancerId.1", "lb")],
                json!({"Listeners":[
                    {"LoadBalancerId":"lb","ListenerPort":90,"ListenerProtocol":"http","BackendServerPort":8080},
                    {"LoadBalancerId":"lb","ListenerPort":80,"ListenerProtocol":"http","BackendServerPort":80,"HTTPListenerConfig":{"ListenerForward":"on"}},
                    {"LoadBalancerId":"lb","ListenerPort":3306,"ListenerProtocol":"tcp","TCPListenerConfig":{"MasterSlaveServerGroupId":"ms"}}
                ]}),
            ),
            reply(
                "DescribeRules",
                vec![("ListenerPort", "90"), ("ListenerProtocol", "http")],
                json!({"Rules":{"Rule":[{"RuleId":"r","VServerGroupId":"v"}]}}),
            ),
            reply(
                "DescribeVServerGroups",
                vec![("IncludeRule", "true"), ("IncludeListener", "true")],
                json!({"VServerGroups":{"VServerGroup":[{"VServerGroupId":"unused"},{"VServerGroupId":"v","AssociatedObjects":{"Rules":{"Rule":[{"RuleId":"r"}]}}}]}}),
            ),
            reply(
                "DescribeMasterSlaveServerGroups",
                vec![("IncludeListener", "true")],
                json!({"MasterSlaveServerGroups":{"MasterSlaveServerGroup":[{"MasterSlaveServerGroupId":"ms"}]}}),
            ),
            reply(
                "DescribeMasterSlaveServerGroupAttribute",
                vec![("MasterSlaveServerGroupId", "ms")],
                json!({"MasterSlaveServerGroupId":"ms","LoadBalancerId":"lb","MasterSlaveBackendServers":{"MasterSlaveBackendServer":[{"Type":"ecs","ServerId":"i-standby","ServerType":"Slave","Port":3306}]}}),
            ),
            reply(
                "DescribeVServerGroupAttribute",
                vec![("VServerGroupId", "v")],
                json!({"VServerGroupId":"v","BackendServers":{"BackendServer":[{"Type":"eni","ServerId":"eni-a","Port":80,"Weight":100}]}}),
            ),
        ]);
        let detail = json!({"LoadBalancerId":"lb","BackendServers":{"BackendServer":[{"Type":"ecs","ServerId":"i-default","Weight":1}]}});
        let result = classic_lb(&rpc, "lb", Some(&detail)).await;
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        assert_eq!(result.members.len(), 3);
        assert_eq!(result.members[0].bindings.len(), 1);
        assert_eq!(result.members[0].bindings[0].backend_port, Some(8080));
        assert_eq!(result.members[1].role.as_deref(), Some("slave"));
        assert_eq!(result.members[2].bindings[0].rule_id.as_deref(), Some("r"));
    }
    #[tokio::test]
    async fn cursor_truncation_cycle_and_foreign_scope_do_not_certify_absence() {
        for bad in [
            json!({"Servers":[],"TotalCount":2}),
            json!({"Servers":[],"NextToken":false}),
            json!({"Servers":[{}],"NextToken":"second"}),
        ] {
            let rpc = Fake::new(vec![
                reply(
                    "ListServerGroupServers",
                    vec![],
                    json!({"Servers":[{"ServerId":"one"}],"NextToken":"second"}),
                ),
                reply("ListServerGroupServers", vec![("NextToken", "second")], bad),
            ]);
            let r = rows(
                &rpc,
                "ListServerGroupServers",
                Params::new(),
                "/Servers",
                true,
            )
            .await;
            assert!(r.issue.is_some());
            assert_eq!(r.values[0]["ServerId"], "one");
        }
    }
    #[tokio::test]
    async fn eni_inventory_collects_scoped_private_addresses_and_skips_foreign_rows() {
        let rpc = Fake::new(vec![
            reply(
                "DescribeNetworkInterfaces",
                vec![("MaxResults", "100")],
                json!({"TotalCount":0,"NextToken":"next","NetworkInterfaceSets":{"NetworkInterfaceSet":[{"RegionId":"east","NetworkInterfaceId":"eni-1","NetworkInterfaceName":"main","VpcId":"vpc-1","InstanceId":"i-1","PrivateIpAddress":"10.0.0.1","PrivateIpSets":{"PrivateIpSet":[{"PrivateIpAddress":"10.0.0.2"}]},"Ipv6Sets":{"Ipv6Set":[{"Ipv6Address":"fd00::1"}]}}]}}),
            ),
            reply(
                "DescribeNetworkInterfaces",
                vec![("NextToken", "next")],
                json!({"NetworkInterfaceSets":{"NetworkInterfaceSet":[{"RegionId":"foreign","NetworkInterfaceId":"eni-2"}]}}),
            ),
        ]);
        let (eni, complete) = collect_enis(&rpc, "east").await;
        assert!(!complete);
        assert_eq!(eni.len(), 1);
        assert_eq!(
            eni[0].meta["private_ips"],
            json!(["10.0.0.1", "10.0.0.2", "fd00::1"])
        );
        assert_eq!(eni[0].meta["instance_id"], "i-1");
    }
}
