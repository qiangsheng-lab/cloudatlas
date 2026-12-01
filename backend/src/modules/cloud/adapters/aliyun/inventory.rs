//! Read-only product inventories. The public endpoint map is a vendored snapshot of
//! https://api.aliyun.com/meta/v1/products/{product}/endpoints.json (2026-11-25).
//! Only published regions are queried, including product-specific endpoint aliases.
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use futures_util::{stream::FuturesUnordered, StreamExt};
use reqwest::Method;
use serde_json::{json, Map, Value};

use super::{AliyunAdapter, AppError, AppResult, DiscoveredResource};

type Endpoints = BTreeMap<String, BTreeMap<String, String>>;

struct Listing {
    product: &'static str,
    version: &'static str,
    action: &'static str,
    kind: &'static str,
    items: &'static str,
    total: Option<&'static str>,
    id: &'static str,
    names: &'static [&'static str],
    fields: &'static [(&'static str, &'static str)],
}

const INVENTORIES: &[Listing] = &[
    Listing {
        product: "Mse",
        version: "2019-05-31",
        action: "ListClusters",
        kind: "mse_cluster",
        items: "/Data",
        total: Some("/TotalCount"),
        id: "InstanceId",
        names: &["ClusterAliasName", "ClusterName"],
        fields: &[
            ("ClusterType", "engine"),
            ("InitStatus", "status"),
            ("AppVersion", "engine_version"),
            ("VpcId", "vpc_id"),
        ],
    },
    Listing {
        product: "Mse",
        version: "2019-05-31",
        action: "ListGateway",
        kind: "mse_gateway",
        items: "/Data/Result",
        total: Some("/Data/TotalSize"),
        id: "GatewayUniqueId",
        names: &["Name"],
        fields: &[
            ("Status", "status"),
            ("GatewayType", "gateway_type"),
            ("GatewayVersion", "gateway_version"),
            ("VpcId", "vpc_id"),
        ],
    },
    Listing {
        product: "Mse",
        version: "2019-05-31",
        action: "ListNamespaces",
        kind: "mse_namespace",
        items: "/Data/Result",
        total: Some("/Data/TotalSize"),
        id: "Namespace",
        names: &["Namespace"],
        fields: &[("Namespace", "namespace"), ("Version", "version")],
    },
    Listing {
        product: "Mse",
        version: "2019-05-31",
        action: "GetApplicationList",
        kind: "mse_application",
        items: "/Data/Result",
        total: Some("/Data/TotalSize"),
        id: "AppId",
        names: &["AppName"],
        fields: &[
            ("Status", "status"),
            ("Namespace", "namespace"),
            ("Language", "language"),
        ],
    },
    Listing {
        product: "R-kvstore",
        version: "2015-01-01",
        action: "DescribeInstances",
        kind: "redis_instance",
        items: "/Instances/KVStoreInstance",
        total: Some("/TotalCount"),
        id: "InstanceId",
        names: &["InstanceName"],
        fields: &[
            ("InstanceType", "engine"),
            ("EngineVersion", "engine_version"),
            ("InstanceClass", "instance_class"),
            ("InstanceStatus", "status"),
            ("ZoneId", "zone_id"),
            ("VpcId", "vpc_id"),
        ],
    },
    Listing {
        product: "Dds",
        version: "2015-12-01",
        action: "DescribeDBInstances",
        kind: "mongodb_instance",
        items: "/DBInstances/DBInstance",
        total: Some("/TotalCount"),
        id: "DBInstanceId",
        names: &["DBInstanceDescription"],
        fields: &[
            ("Engine", "engine"),
            ("EngineVersion", "engine_version"),
            ("DBInstanceClass", "instance_class"),
            ("DBInstanceStatus", "status"),
            ("ZoneId", "zone_id"),
        ],
    },
    Listing {
        product: "NAS",
        version: "2017-06-26",
        action: "DescribeFileSystems",
        kind: "nas_filesystem",
        items: "/FileSystems/FileSystem",
        total: Some("/TotalCount"),
        id: "FileSystemId",
        names: &["Description"],
        fields: &[
            ("FileSystemType", "file_system_type"),
            ("ProtocolType", "protocol_type"),
            ("StorageType", "storage_type"),
            ("Status", "status"),
            ("ZoneId", "zone_id"),
        ],
    },
    Listing {
        product: "QuickBI-Public",
        version: "2022-01-01",
        action: "QueryOrganizationWorkspaceList",
        kind: "quickbi_workspace",
        items: "/Result/Data",
        total: Some("/Result/TotalNum"),
        id: "WorkspaceId",
        names: &["WorkspaceName"],
        fields: &[("OrganizationId", "organization_id")],
    },
    Listing {
        product: "MaxCompute",
        version: "2022-01-04",
        action: "ListProjects",
        kind: "maxcompute_project",
        items: "/data/projects",
        total: None,
        id: "name",
        names: &["name"],
        fields: &[
            ("status", "status"),
            ("type", "project_type"),
            ("defaultQuota", "default_quota"),
        ],
    },
];

const PAGE_SIZE: usize = 30;

impl Listing {
    fn page_query(
        &self,
        region: &str,
        page: usize,
        marker: Option<&str>,
    ) -> BTreeMap<String, String> {
        if self.product == "MaxCompute" {
            let mut query = BTreeMap::from([
                ("region".into(), region.into()),
                ("listSystemCatalog".into(), "false".into()),
                ("maxItem".into(), PAGE_SIZE.to_string()),
            ]);
            if let Some(token) = marker {
                query.insert("marker".into(), token.into());
            }
            return query;
        }
        let page_key = match self.action {
            "QueryOrganizationWorkspaceList" | "ListClusters" => "PageNum",
            _ => "PageNumber",
        };
        let mut query = BTreeMap::from([
            (page_key.into(), page.to_string()),
            ("PageSize".into(), PAGE_SIZE.to_string()),
        ]);
        match self.action {
            "GetApplicationList" | "ListNamespaces" => {
                query.insert("Region".into(), region.into());
            }
            "ListClusters" | "DescribeInstances" | "DescribeDBInstances" => {
                query.insert("RegionId".into(), region.into());
            }
            _ => {}
        }
        query
    }

    fn resource(
        &self,
        row: &Value,
        region: &str,
        namespace: Option<&str>,
    ) -> AppResult<DiscoveredResource> {
        if self.kind == "maxcompute_project"
            && row["regionId"].as_str().is_some_and(|r| r != region)
        {
            return Err(AppError::Cloud(
                "ListProjects returned a project outside the requested region".into(),
            ));
        }
        let id = row[self.id]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| AppError::Cloud(format!("{} item lacks {}", self.action, self.id)))?;
        let name = self
            .names
            .iter()
            .find_map(|k| row[*k].as_str().filter(|s| !s.is_empty()))
            .unwrap_or(id);
        let esc = AliyunAdapter::rfc3986_encode;
        let resource_id = match self.kind {
            "mse_namespace" | "maxcompute_project" => {
                format!("{}/{}/{}", self.kind, esc(region), esc(id))
            }
            "mse_application" => format!(
                "mse_application/{}/{}/{}",
                esc(region),
                esc(row["Namespace"].as_str().or(namespace).unwrap_or("default")),
                esc(id)
            ),
            "quickbi_workspace" => {
                let org = row["OrganizationId"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        AppError::Cloud("Quick BI workspace lacks OrganizationId".into())
                    })?;
                format!("quickbi_workspace/{}/{}", esc(org), esc(id))
            }
            _ => id.to_owned(),
        };
        let mut meta = json!({"native_id":id});
        for &(field, key) in self.fields {
            match &row[field] {
                Value::String(value) => meta[key] = json!(value),
                Value::Number(value) => meta[key] = json!(value.to_string()),
                _ => {}
            }
        }
        if self.kind == "mse_application" && meta["namespace"].is_null() {
            meta["namespace"] = json!(namespace.unwrap_or("default"));
        }
        let mut tags = Map::new();
        let provider_tags = &row["Tags"];
        if let Some(entries) = provider_tags
            .as_array()
            .or_else(|| provider_tags["Tag"].as_array())
        {
            for entry in entries {
                let key = entry["Key"].as_str().or_else(|| entry["TagKey"].as_str());
                let value = entry["Value"]
                    .as_str()
                    .or_else(|| entry["TagValue"].as_str());
                if let (Some(key), Some(value)) = (key, value) {
                    tags.insert(key.to_owned(), json!(value));
                }
            }
        }
        Ok(DiscoveredResource {
            cloud_resource_id: resource_id,
            resource_name: name.to_owned(),
            resource_type: self.kind.into(),
            region: Some(region.into()),
            tags: Value::Object(tags),
            meta,
        })
    }

    fn parse_page(
        &self,
        body: &Value,
        region: &str,
        namespace: Option<&str>,
    ) -> AppResult<(Vec<DiscoveredResource>, Option<usize>)> {
        let total = self
            .total
            .and_then(|path| body.pointer(path))
            .filter(|v| !v.is_null())
            .map(|n| {
                n.as_u64()
                    .and_then(|count| usize::try_from(count).ok())
                    .or_else(|| n.as_str()?.parse().ok())
                    .ok_or_else(|| {
                        AppError::Cloud(format!("{} returned an invalid total", self.action))
                    })
            })
            .transpose()?;
        let mut list = body.pointer(self.items);
        if matches!(self.kind, "mse_namespace" | "mse_application")
            && list.and_then(Value::as_array).is_none_or(Vec::is_empty)
            && body.pointer("/Data/Results").is_some_and(Value::is_array)
        {
            list = body.pointer("/Data/Results");
        }
        let rows = match list {
            Some(Value::Array(rows)) => rows.as_slice(),
            None | Some(Value::Null) if total == Some(0) => &[],
            _ => {
                return Err(AppError::Cloud(format!(
                    "{} response lacks a valid list",
                    self.action
                )))
            }
        };
        let resources = rows
            .iter()
            .map(|row| self.resource(row, region, namespace))
            .collect::<AppResult<_>>()?;
        Ok((resources, total))
    }
}

struct Scope {
    listing: &'static Listing,
    region: String,
    endpoint: String,
    namespace: Option<String>,
}

fn next_project_marker(body: &Value, current: Option<&str>) -> Option<String> {
    // Some older endpoints return only marker. A marker echo is not a next page.
    if let Some(token) = body
        .pointer("/data/NextToken")
        .or_else(|| body.pointer("/data/nextToken"))
    {
        return token.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    }
    body.pointer("/data/marker")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && Some(*s) != current)
        .map(str::to_owned)
}

impl AliyunAdapter {
    async fn collect_listing(
        &self,
        spec: &Listing,
        region: &str,
        endpoint: &str,
        namespace: Option<&str>,
    ) -> AppResult<Vec<DiscoveredResource>> {
        let mut resources = Vec::new();
        let mut ids = HashSet::new();
        let mut markers = HashSet::new();
        let mut marker = None;
        let project = spec.product == "MaxCompute";
        let path = if project { "/api/v1/projects" } else { "/" };
        let method = if spec.product == "QuickBI-Public" {
            Method::POST
        } else {
            Method::GET
        };
        for page in 1..=10000 {
            let mut query = spec.page_query(region, page, marker.as_deref());
            if let Some(ns) = namespace {
                query.insert("Namespace".into(), ns.into());
            }
            let body = self
                .extended_call(
                    endpoint,
                    method.clone(),
                    path,
                    spec.action,
                    spec.version,
                    &query,
                )
                .await?;
            let (batch, total) = spec.parse_page(&body, region, namespace)?;
            let page_len = batch.len();
            for record in batch {
                if !ids.insert(record.cloud_resource_id.clone()) {
                    return Err(AppError::Cloud(format!(
                        "{} repeated an item during pagination",
                        spec.action
                    )));
                }
                resources.push(record);
            }
            if project {
                marker = next_project_marker(&body, marker.as_deref());
                let Some(next) = &marker else {
                    return Ok(resources);
                };
                if !markers.insert(next.clone()) {
                    return Err(AppError::Cloud(
                        "ListProjects repeated a pagination token".into(),
                    ));
                }
            } else if total == Some(resources.len()) || (total.is_none() && page_len == 0) {
                return Ok(resources);
            } else if page_len == 0 || total.is_some_and(|count| resources.len() > count) {
                return Err(AppError::Cloud(format!(
                    "{} page disagrees with advertised total",
                    spec.action
                )));
            }
        }
        Err(AppError::Cloud(format!(
            "{} exceeded pagination limit",
            spec.action
        )))
    }

    async fn query_scope(&self, scope: Scope) -> (Scope, AppResult<Vec<DiscoveredResource>>) {
        let result = self
            .collect_listing(
                scope.listing,
                &scope.region,
                &scope.endpoint,
                scope.namespace.as_deref(),
            )
            .await;
        (scope, result)
    }

    pub(super) async fn discover_extended(
        &self,
        regions: &[String],
    ) -> (Vec<DiscoveredResource>, Vec<String>) {
        let endpoints: Endpoints = match serde_json::from_str(include_str!("public_endpoints.json"))
        {
            Ok(map) => map,
            Err(e) => {
                return (
                    Vec::new(),
                    vec![format!("Extended inventory endpoint catalog: {e}")],
                )
            }
        };
        let mut scopes = VecDeque::new();
        let regions: BTreeSet<_> = regions.iter().map(String::as_str).collect();
        for region in regions {
            for spec in INVENTORIES {
                if let Some(endpoint) = endpoints.get(spec.product).and_then(|m| m.get(region)) {
                    scopes.push_back(Scope {
                        listing: spec,
                        region: region.to_owned(),
                        endpoint: endpoint.clone(),
                        namespace: None,
                    });
                }
            }
        }
        let mut pending = FuturesUnordered::new();
        let mut records = BTreeMap::new();
        let mut issues = Vec::new();
        let apps = INVENTORIES
            .iter()
            .find(|spec| spec.kind == "mse_application");
        loop {
            while pending.len() < 4 {
                let Some(scope) = scopes.pop_front() else {
                    break;
                };
                pending.push(self.query_scope(scope));
            }
            let Some((scope, result)) = pending.next().await else {
                break;
            };
            match result {
                Ok(batch) => {
                    for item in batch {
                        // A region's unfiltered governance endpoint can return only default-space apps.
                        if scope.listing.kind == "mse_namespace" {
                            if let (Some(apps), Some(ns)) = (
                                apps,
                                item.meta["namespace"]
                                    .as_str()
                                    .filter(|s| !s.is_empty() && *s != "default"),
                            ) {
                                scopes.push_back(Scope {
                                    listing: apps,
                                    region: scope.region.clone(),
                                    endpoint: scope.endpoint.clone(),
                                    namespace: Some(ns.to_owned()),
                                });
                            }
                        }
                        records
                            .entry(item.cloud_resource_id.clone())
                            .or_insert(item);
                    }
                }
                Err(error) => {
                    tracing::warn!(source=scope.listing.action, region=%scope.region, %error, "Aliyun extended inventory scope failed");
                    let location = match scope.namespace {
                        Some(ns) => format!("{}/{ns}", scope.region),
                        None => scope.region,
                    };
                    issues.push(format!("{} ({location}): {error}", scope.listing.action));
                }
            }
        }
        issues.sort();
        (records.into_values().collect(), issues)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(kind: &str) -> &Listing {
        INVENTORIES.iter().find(|s| s.kind == kind).unwrap()
    }

    #[test]
    fn listed_instances_preserve_provider_identity_and_only_inventory_metadata() {
        let spec = listing("redis_instance");
        let body = json!({"TotalCount":1,"Instances":{"KVStoreInstance":[{
            "InstanceId":"r-test","InstanceName":"cache","InstanceType":"Redis","EngineVersion":"7.0",
            "Tags":{"Tag":[{"Key":"owner","Value":"ops"}]},"ConnectionDomain":"internal","Config":"unused"
        }]}});
        let (rows, total) = spec.parse_page(&body, "cn-test", None).unwrap();
        assert_eq!(total, Some(1));
        assert_eq!(rows[0].cloud_resource_id, "r-test");
        assert_eq!(rows[0].resource_name, "cache");
        assert_eq!(rows[0].tags, json!({"owner":"ops"}));
        assert_eq!(
            rows[0].meta,
            json!({"native_id":"r-test","engine":"Redis","engine_version":"7.0"})
        );
    }

    #[test]
    fn parses_mse_aliases_and_namespaces_scope_governed_apps() {
        let ns = listing("mse_namespace")
            .parse_page(
                &json!({"Data":{"Result":[],"Results":[{"Namespace":"team/a"}],"TotalSize":1}}),
                "cn-test",
                None,
            )
            .unwrap()
            .0;
        assert_eq!(ns[0].cloud_resource_id, "mse_namespace/cn-test/team%2Fa");
        let spec = listing("mse_application");
        let row = json!({"AppId":"app:shared","AppName":"worker"});
        let first = spec.resource(&row, "cn-test", Some("one")).unwrap();
        let other = spec.resource(&row, "cn-test", Some("two")).unwrap();
        assert_ne!(first.cloud_resource_id, other.cloud_resource_id);
        assert_eq!(first.meta["namespace"], "one");
    }

    #[test]
    fn projects_and_workspaces_have_scope_aware_keys() {
        let spec = listing("maxcompute_project");
        let p = json!({"name":"shared","type":"managed","properties":{"unknown":"unused"}});
        assert_ne!(
            spec.resource(&p, "r1", None).unwrap().cloud_resource_id,
            spec.resource(&p, "r2", None).unwrap().cloud_resource_id
        );
        assert_eq!(
            spec.resource(&p, "r1", None).unwrap().meta,
            json!({"native_id":"shared","project_type":"managed"})
        );
        let q = listing("quickbi_workspace");
        assert!(q
            .resource(&json!({"WorkspaceId":"id"}), "r1", None)
            .is_err());
        let rec = q
            .resource(
                &json!({"WorkspaceId":"id","OrganizationId":"org-x","WorkspaceName":"BI"}),
                "r1",
                None,
            )
            .unwrap();
        assert_eq!(rec.cloud_resource_id, "quickbi_workspace/org-x/id");
    }

    #[test]
    fn missing_total_or_nonempty_list_cannot_become_a_successful_empty_scope() {
        let spec = listing("nas_filesystem");
        assert!(spec
            .parse_page(&json!({"Message":"access denied"}), "cn-test", None)
            .is_err());
        assert!(spec
            .parse_page(&json!({"TotalCount":2}), "cn-test", None)
            .is_err());
        assert!(spec
            .parse_page(
                &json!({"TotalCount":0,"FileSystems":{"FileSystem":"invalid"}}),
                "cn-test",
                None
            )
            .is_err());
        assert!(spec
            .parse_page(&json!({"TotalCount":0}), "cn-test", None)
            .unwrap()
            .0
            .is_empty());
    }

    #[test]
    fn maxcompute_prefers_next_token_to_the_current_marker() {
        assert_eq!(
            next_project_marker(
                &json!({"data":{"marker":"current","NextToken":"next"}}),
                Some("current")
            )
            .as_deref(),
            Some("next")
        );
        assert!(next_project_marker(
            &json!({"data":{"marker":"current","NextToken":""}}),
            Some("current")
        )
        .is_none());
        assert!(
            next_project_marker(&json!({"data":{"marker":"current"}}), Some("current")).is_none()
        );
        assert_eq!(
            next_project_marker(&json!({"data":{"marker":"legacy-next"}}), None).as_deref(),
            Some("legacy-next")
        );
        let q = listing("maxcompute_project").page_query("cn-test", 2, Some("next"));
        assert_eq!(q["marker"], "next");
        assert_eq!(q["region"], "cn-test");
        assert_eq!(q["listSystemCatalog"], "false");
    }

    #[test]
    fn public_endpoint_catalog_covers_each_scanner_and_excludes_unpublished_regions() {
        let catalog: Endpoints =
            serde_json::from_str(include_str!("public_endpoints.json")).unwrap();
        for s in INVENTORIES {
            assert!(catalog[s.product].contains_key("cn-hongkong"));
            assert!(!catalog[s.product].contains_key("some-other-region"));
            for host in catalog[s.product].values() {
                assert!(host.ends_with(".aliyuncs.com"));
                assert!(host.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'-' | b'.')));
            }
        }
        assert_eq!(
            catalog["R-kvstore"]["cn-hangzhou"],
            "r-kvstore.aliyuncs.com"
        );
        assert!(!catalog["QuickBI-Public"].contains_key("us-west-1"));
    }
}
