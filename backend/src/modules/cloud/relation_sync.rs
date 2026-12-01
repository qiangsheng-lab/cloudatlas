//! Resolve provider identifiers after CI upserts. Only observations from this
//! discovery response confirm a relationship; persisted metadata can be stale.
use super::adapters::DiscoveredResource;
use crate::error::AppResult;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct RegionCoverage {
    pub region: String,
    pub snapshots_complete: bool,
    pub disks_complete: bool,
    pub instances_complete: bool,
    pub vpcs_complete: bool,
    pub enis_complete: bool,
    pub rds_complete: bool,
    pub clbs_complete: bool,
    pub backends_complete: bool,
    pub alb_complete: bool,
    pub nlb_complete: bool,
}

fn disk_targets(meta: &Value) -> Result<Vec<String>, &'static str> {
    let mut targets = BTreeSet::new();
    if let Some(id) = meta["instance_id"].as_str().filter(|s| !s.is_empty()) {
        targets.insert(id.to_owned());
    }
    if !meta["mount_instances"].is_null() {
        let mounts = meta["mount_instances"]
            .get("MountInstance")
            .unwrap_or(&meta["mount_instances"])
            .as_array()
            .ok_or("field_missing")?;
        for mount in mounts {
            let id = mount["InstanceId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("field_missing")?;
            targets.insert(id.to_owned());
        }
    } else if meta["multi_attach"].as_bool() == Some(true)
        || meta["multi_attach"].as_str() == Some("Enabled")
    {
        return Err("field_missing");
    }
    let explicit_detachment = meta["state"].as_str() == Some("Available")
        && (meta["instance_id"].as_str() == Some("") || !meta["mount_instances"].is_null());
    if targets.is_empty() && !explicit_detachment {
        return Err("field_missing");
    }
    Ok(targets.into_iter().collect())
}

fn single_reference(meta: &Value, key: &str) -> Result<Vec<String>, &'static str> {
    meta[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| vec![s.to_owned()])
        .ok_or("field_missing")
}

#[derive(Clone, Copy)]
pub(crate) struct ReconciliationRun {
    pub org: Uuid,
    pub account: Uuid,
    pub run: Uuid,
    pub generation: i64,
}

pub(crate) async fn reconcile_region(
    db: &PgPool,
    ReconciliationRun {
        org,
        account,
        run,
        generation,
    }: ReconciliationRun,
    coverage: &RegionCoverage,
    resources: &[DiscoveredResource],
    writes_complete: bool,
) -> AppResult<()> {
    // Coverage keys remain distinct even when multiple providers expose the same CI type.
    // Extended products expose positive VpcId observations but currently no per-listing
    // completeness contract: absence there cannot expire an existing witness.
    for (rule, kind, subtype, source_type, association, target_type, complete) in [
        (
            "snapshot_source_disk",
            "snapshot",
            "",
            "cloud_snapshot",
            "backed_by",
            "cloud_volume",
            coverage.snapshots_complete && coverage.disks_complete,
        ),
        (
            "disk_attachment",
            "volume",
            "",
            "cloud_volume",
            "backed_by",
            "cloud_instance",
            coverage.disks_complete && coverage.instances_complete,
        ),
        (
            "ecs_vpc",
            "instance",
            "",
            "cloud_instance",
            "belong_to",
            "cloud_vpc",
            coverage.instances_complete && coverage.vpcs_complete,
        ),
        (
            "rds_vpc",
            "rds_instance",
            "",
            "cloud_rds",
            "belong_to",
            "cloud_vpc",
            coverage.rds_complete && coverage.vpcs_complete,
        ),
        (
            "clb_vpc",
            "load_balancer",
            "clb",
            "cloud_lb",
            "belong_to",
            "cloud_vpc",
            coverage.clbs_complete && coverage.vpcs_complete,
        ),
        (
            "alb_vpc",
            "load_balancer",
            "alb",
            "cloud_lb",
            "belong_to",
            "cloud_vpc",
            coverage.alb_complete && coverage.vpcs_complete,
        ),
        (
            "nlb_vpc",
            "load_balancer",
            "nlb",
            "cloud_lb",
            "belong_to",
            "cloud_vpc",
            coverage.nlb_complete && coverage.vpcs_complete,
        ),
        (
            "mse_cluster_vpc",
            "mse_cluster",
            "",
            "mse_cluster",
            "belong_to",
            "cloud_vpc",
            false,
        ),
        (
            "mse_gateway_vpc",
            "mse_gateway",
            "",
            "mse_gateway",
            "belong_to",
            "cloud_vpc",
            false,
        ),
        (
            "redis_vpc",
            "redis_instance",
            "",
            "redis_instance",
            "belong_to",
            "cloud_vpc",
            false,
        ),
        (
            "clb_default_ecs_backends",
            "load_balancer",
            "clb",
            "cloud_lb",
            "registered_backend",
            "cloud_instance",
            coverage.clbs_complete && coverage.backends_complete && coverage.instances_complete,
        ),
    ] {
        let mut observations = Vec::new();
        for row in resources.iter().filter(|r| {
            r.resource_type == kind
                && r.region.as_deref() == Some(&coverage.region)
                && (subtype.is_empty() || r.meta["lb_type"].as_str() == Some(subtype))
        }) {
            let targets = match rule {
                "disk_attachment" => disk_targets(&row.meta),
                "snapshot_source_disk" => single_reference(&row.meta, "source_disk_id"),
                "clb_default_ecs_backends" => {
                    if row.meta["backend_coverage"] != "clb_default_group" {
                        observations.push(json!({"source_resource_id":row.cloud_resource_id,"target_resource_id":"","reason":"incomplete_registration"}));
                    }
                    Ok(row.meta["registered_ecs_ids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|id| id.as_str().map(str::to_owned))
                        .collect())
                }
                _ if row.meta["network_type"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("classic")) =>
                {
                    Ok(vec![])
                }
                _ => single_reference(&row.meta, "vpc_id"),
            };
            match targets {
                Ok(ids)=>{let multi=ids.len()>1; for id in ids {
                    observations.push(json!({"source_resource_id":row.cloud_resource_id,"target_resource_id":id,"multi":multi}));
                }},
                Err(reason)=>observations.push(json!({"source_resource_id":row.cloud_resource_id,"target_resource_id":"","reason":reason})),
            }
        }
        let key = format!("aliyun/{account}/{}/{rule}", coverage.region);
        sqlx::query(r#"WITH model AS (
          SELECT d.id,d.src_ci_type_id,d.dst_ci_type_id,d.cardinality FROM ci_object_associations d
          JOIN ci_types s ON s.id=d.src_ci_type_id AND s.organization_id IS NULL AND s.name=$8
          JOIN ci_types t ON t.id=d.dst_ci_type_id AND t.organization_id IS NULL AND t.name=$9
          JOIN ci_association_kinds k ON k.id=d.association_kind_id AND k.organization_id IS NULL AND k.name=$12
          WHERE d.organization_id IS NULL
        ), matched AS (
          SELECT i.source_resource_id,i.target_resource_id,m.id AS definition_id,s.id AS src_ci_id,t.id AS dst_ci_id,
                 CASE WHEN m.id IS NULL THEN 'model_missing'
                      WHEN i.reason IS NOT NULL THEN i.reason WHEN s.id IS NULL THEN 'source_missing'
                      WHEN i.multi AND m.cardinality IN ('one_to_one','many_to_one') THEN 'multi_attach_model'
                      WHEN t.id IS NULL THEN 'target_missing' WHEN t.deleted_at IS NOT NULL OR t.lifecycle_state::text IN ('retired','terminated') THEN 'target_deleted' END AS reason
          FROM jsonb_to_recordset($10) AS i(source_resource_id text,target_resource_id text,reason text,multi bool)
          LEFT JOIN model m ON true
          LEFT JOIN cis s ON s.organization_id=$1 AND s.cloud_account_id=$2 AND s.ci_type_id=m.src_ci_type_id
             AND s.cloud_region=$5 AND s.cloud_resource_id=i.source_resource_id AND s.deleted_at IS NULL
          LEFT JOIN cis t ON t.organization_id=$1 AND t.cloud_account_id=$2 AND t.ci_type_id=m.dst_ci_type_id
             AND t.cloud_region=$5 AND t.cloud_resource_id=i.target_resource_id
        ) SELECT ci_reconcile_relations($1,$2,$3,$4,$5,$6,$7,$11,coalesce(jsonb_agg(to_jsonb(matched)),'[]'))
          FROM matched"#)
        .bind(org).bind(account).bind(key).bind(rule).bind(&coverage.region).bind(run).bind(generation)
        .bind(source_type).bind(target_type).bind(json!(observations)).bind(writes_complete&&complete).bind(association).execute(db).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_missing_empty_single_and_multiple_attachments() {
        assert!(disk_targets(&json!({"state":"Available"})).is_err());
        assert!(disk_targets(&json!({"state":"Available","instance_id":""}))
            .unwrap()
            .is_empty());
        assert_eq!(
            disk_targets(&json!({"instance_id":"i-a"})).unwrap(),
            ["i-a"]
        );
        assert_eq!(disk_targets(&json!({"instance_id":"i-a","mount_instances":{"MountInstance":[{"InstanceId":"i-b"},{"InstanceId":"i-a"}]}})).unwrap(), ["i-a","i-b"]);
        assert!(disk_targets(&json!({"instance_id":"i-a","multi_attach":"Enabled"})).is_err());
    }

    #[tokio::test]
    async fn postgres_snapshot_evidence_reconciliation() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            return;
        };
        let db = PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let org = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations(id,name,slug) VALUES ($1,'Evidence QA',$2)")
            .bind(org)
            .bind(org.to_string())
            .execute(&db)
            .await
            .unwrap();
        let account: Uuid = sqlx::query_scalar(
            "INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc)
            VALUES ($1,'evidence QA','mock','fixture') RETURNING id",
        )
        .bind(org)
        .fetch_one(&db)
        .await
        .unwrap();
        let foreign: Uuid = sqlx::query_scalar(
            "INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc)
            VALUES ($1,'unrelated account','mock','fixture') RETURNING id",
        )
        .bind(org)
        .fetch_one(&db)
        .await
        .unwrap();
        async fn asset(db: &PgPool, org: Uuid, account: Uuid, kind: &str, key: &str) -> Uuid {
            sqlx::query_scalar("INSERT INTO cis(organization_id,cloud_account_id,ci_type_id,name,cloud_resource_id,cloud_region)
            SELECT $1,$2,id,$4,$4,'east' FROM ci_types WHERE organization_id IS NULL AND name=$3 RETURNING id")
            .bind(org).bind(account).bind(kind).bind(key).fetch_one(db).await.unwrap()
        }
        let src = asset(&db, org, account, "cloud_snapshot", "s1").await;
        asset(&db, org, foreign, "cloud_volume", "d1").await;
        let coverage = RegionCoverage {
            region: "east".into(),
            snapshots_complete: true,
            disks_complete: true,
            instances_complete: true,
            ..RegionCoverage::default()
        };
        let snapshot = |target: &str| DiscoveredResource {
            cloud_resource_id: "s1".into(),
            resource_name: "Snap".into(),
            resource_type: "snapshot".into(),
            region: Some("east".into()),
            tags: json!({}),
            meta: json!({"source_disk_id":target}),
        };
        async fn edges(db: &PgPool, org: Uuid) -> i64 {
            sqlx::query_scalar(
                "SELECT count(*) FROM ci_instance_associations WHERE organization_id=$1",
            )
            .bind(org)
            .fetch_one(db)
            .await
            .unwrap()
        }
        let gen = |n| n as i64;
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: gen(1),
            },
            &coverage,
            &[snapshot("d1")],
            true,
        )
        .await
        .unwrap();
        assert_eq!(edges(&db, org).await, 0);
        let reason: String =
            sqlx::query_scalar("SELECT reason FROM ci_relation_pending WHERE organization_id=$1")
                .bind(org)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(reason, "target_missing");
        let d1 = asset(&db, org, account, "cloud_volume", "d1").await;
        let d2 = asset(&db, org, account, "cloud_volume", "d2").await;
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: gen(2),
            },
            &coverage,
            &[snapshot("d1")],
            true,
        )
        .await
        .unwrap();
        let (edge,def):(Uuid,Uuid)=sqlx::query_as("SELECT id,object_association_id FROM ci_instance_associations WHERE organization_id=$1 AND dst_ci_id=$2")
            .bind(org).bind(d1).fetch_one(&db).await.unwrap();
        let actor: Uuid = sqlx::query_scalar("SELECT id FROM users LIMIT 1")
            .fetch_one(&db)
            .await
            .unwrap();
        let manual = |target: Uuid| {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT ci_observe_relation($1,$2,$3,$4,'manual','manual',NULL,NULL,$5,'{}')",
            )
            .bind(org)
            .bind(def)
            .bind(src)
            .bind(target)
            .bind(actor)
            .fetch_one(&db)
        };
        assert_eq!(manual(d1).await.unwrap(), edge);
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: gen(3),
            },
            &coverage,
            &[snapshot("d2")],
            true,
        )
        .await
        .unwrap();
        assert_eq!(edges(&db, org).await, 1);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM ci_relation_evidence WHERE edge_id=$1"
            )
            .bind(edge)
            .fetch_one(&db)
            .await
            .unwrap(),
            2
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT reason FROM ci_relation_pending WHERE organization_id=$1"
            )
            .bind(org)
            .fetch_one(&db)
            .await
            .unwrap(),
            "cardinality_conflict"
        );
        let withdrew: bool = sqlx::query_scalar("SELECT ci_withdraw_relation($1,$2,'manual',$3)")
            .bind(org)
            .bind(edge)
            .bind(actor)
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(withdrew);
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: gen(4),
            },
            &coverage,
            &[snapshot("d2")],
            true,
        )
        .await
        .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, Uuid>(
                "SELECT dst_ci_id FROM ci_instance_associations WHERE organization_id=$1"
            )
            .bind(org)
            .fetch_one(&db)
            .await
            .unwrap(),
            d2
        );
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: gen(5),
            },
            &coverage,
            &[],
            false,
        )
        .await
        .unwrap();
        let status:String=sqlx::query_scalar("SELECT w.status FROM ci_relation_evidence w JOIN ci_instance_associations e ON e.id=w.edge_id WHERE e.organization_id=$1").bind(org).fetch_one(&db).await.unwrap();
        assert_eq!(status, "review");
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: gen(3),
            },
            &coverage,
            &[],
            true,
        )
        .await
        .unwrap();
        assert_eq!(edges(&db, org).await, 1);
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: gen(6),
            },
            &coverage,
            &[],
            true,
        )
        .await
        .unwrap();
        assert_eq!(edges(&db, org).await, 0);
        let (first, second) = tokio::join!(manual(d1), manual(d2));
        assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
        let duplicate_target = if first.is_ok() { d1 } else { d2 };
        assert!(manual(duplicate_target).await.is_ok());
        assert_eq!(edges(&db, org).await, 1);
        // Two kinds of real cloud endpoint. A CLB default ECS registration does not
        // imply that an ALB in the same VPC routes to the same backend.
        let vpc = asset(&db, org, account, "cloud_vpc", "vpc-east").await;
        let instance = asset(&db, org, account, "cloud_instance", "i-east").await;
        let clb = asset(&db, org, account, "cloud_lb", "clb-east").await;
        let alb = asset(&db, org, account, "cloud_lb", "alb-east").await;
        let resource = |kind: &str, id: &str, meta: Value| DiscoveredResource {
            resource_type: kind.into(),
            cloud_resource_id: id.into(),
            region: Some("east".into()),
            resource_name: id.into(),
            meta,
            tags: json!({}),
        };
        let inputs = vec![
            resource("instance", "i-east", json!({"vpc_id":"vpc-east"})),
            resource(
                "load_balancer",
                "clb-east",
                json!({"lb_type":"clb","backend_coverage":"clb_default_group","vpc_id":"vpc-east","registered_ecs_ids":["i-east"]}),
            ),
            resource(
                "load_balancer",
                "alb-east",
                json!({"lb_type":"alb","backend_coverage":"unconfirmed_registered_backends","registered_ecs_ids":["i-east"],"vpc_id":"vpc-east"}),
            ),
        ];
        let complete = RegionCoverage {
            vpcs_complete: true,
            clbs_complete: true,
            alb_complete: true,
            backends_complete: true,
            ..coverage
        };
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: 7,
            },
            &complete,
            &inputs,
            true,
        )
        .await
        .unwrap();
        let vpc_src:Vec<Uuid>=sqlx::query_scalar("SELECT src_ci_id FROM ci_instance_associations WHERE organization_id=$1 AND dst_ci_id=$2")
            .bind(org).bind(vpc).fetch_all(&db).await.unwrap();
        assert!(vpc_src.contains(&instance) && vpc_src.contains(&clb) && vpc_src.contains(&alb));
        assert_eq!(vpc_src.len(), 3);
        let registered:Vec<Uuid>=sqlx::query_scalar("SELECT src_ci_id FROM ci_instance_associations WHERE organization_id=$1 AND dst_ci_id=$2")
            .bind(org).bind(instance).fetch_all(&db).await.unwrap();
        assert_eq!(registered, [clb]);
        let partial = RegionCoverage {
            backends_complete: false,
            ..complete
        };
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: 8,
            },
            &partial,
            &[],
            true,
        )
        .await
        .unwrap();
        let count=sqlx::query_scalar::<_,i64>("SELECT count(*) FROM ci_instance_associations WHERE organization_id=$1 AND dst_ci_id=$2")
            .bind(org).bind(instance).fetch_one(&db).await.unwrap();
        assert_eq!(count, 1);
        let authoritative = RegionCoverage {
            backends_complete: true,
            ..partial
        };
        reconcile_region(
            &db,
            ReconciliationRun {
                org,
                account,
                run: Uuid::new_v4(),
                generation: 9,
            },
            &authoritative,
            &[],
            true,
        )
        .await
        .unwrap();
        assert_eq!(edges(&db, org).await, 1); // independent manual snapshot evidence
    }
}
