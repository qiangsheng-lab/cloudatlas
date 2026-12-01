use super::*;
use serde_json::Map;
use sqlx::PgPool;
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize, Serialize, Clone, PartialEq, utoipa::ToSchema)]
pub struct HostPoolTarget {
    stage: String,
    directory_id: Option<Uuid>,
    business_id: Option<Uuid>,
    deployment_id: Option<Uuid>,
}
#[derive(Deserialize, Serialize, utoipa::ToSchema)]
pub struct HostPoolMove {
    ci_ids: Vec<Uuid>,
    action: String,
    target: HostPoolTarget,
    #[serde(default)]
    replace_existing: bool,
}
impl HostPoolMove {
    fn validate(&self) -> AppResult<()> {
        if self.ci_ids.is_empty()
            || self.ci_ids.len() > 200
            || self.ci_ids.iter().collect::<HashSet<_>>().len() != self.ci_ids.len()
        {
            return Err(problem("Select 1–200 distinct host CIs"));
        }
        let t = &self.target;
        let valid = match t.stage.as_str() {
            "public" => t.business_id.is_none() && t.deployment_id.is_none(),
            "idle" => {
                t.business_id.is_some() && t.directory_id.is_none() && t.deployment_id.is_none()
            }
            "deployed" => {
                t.deployment_id.is_some() && t.directory_id.is_none() && t.business_id.is_none()
            }
            _ => false,
        };
        if !valid
            || !matches!(self.action.as_str(), "move" | "reapply")
            || (self.action == "reapply" && t.stage != "deployed")
        {
            return Err(problem("Invalid host operation or destination"));
        }
        Ok(())
    }
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct HostPoolApply {
    operation_id: Uuid,
}

struct Plan {
    snapshot: Value,
    summary: Value,
    meta: Value,
    unique: Vec<(Uuid, String, Vec<String>)>,
}

async fn destination(db: &mut PgConnection, org: Uuid, t: &HostPoolTarget) -> AppResult<Value> {
    let sql=format!("{CONTEXT} SELECT CASE $2::text
     WHEN 'public' THEN CASE WHEN $3::uuid IS NULL THEN jsonb_build_object('stage','public') ELSE
       (SELECT jsonb_build_object('stage','public','directory_id',d.id,'name',d.name) FROM cmdb_host_directories d WHERE d.organization_id=$1 AND d.id=$3) END
     WHEN 'idle' THEN (SELECT jsonb_build_object('stage','idle','business_id',b.id,'name',b.name) FROM biz b WHERE b.id=$4)
     WHEN 'deployed' THEN (SELECT jsonb_build_object('stage','deployed','business_id',m.business_id,'deployment_id',m.id,'name',m.name,'template_id',m.template_id)
       FROM modules m JOIN biz b ON b.id=m.business_id WHERE m.id=$5) END");
    sqlx::query_scalar::<_, Option<Value>>(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(&t.stage)
        .bind(t.directory_id)
        .bind(t.business_id)
        .bind(t.deployment_id)
        .fetch_one(db)
        .await?
        .ok_or_else(missing)
}

fn uuid(data: &Value, key: &str) -> Option<Uuid> {
    data[key].as_str().and_then(|s| Uuid::parse_str(s).ok())
}
fn add_conflict(
    conflicts: &mut Vec<Value>,
    code: &str,
    field: Option<&str>,
    message: Option<&str>,
) {
    conflicts.push(json!({"code":code,"field":field,"detail":message}));
}

async fn plan(
    db: &mut PgConnection,
    org: Uuid,
    id: Uuid,
    b: &HostPoolMove,
    to: &Value,
) -> AppResult<Plan> {
    let sql=format!("{CONTEXT} SELECT to_jsonb(h),coalesce((SELECT jsonb_agg(jsonb_build_object('id',sc.id,'deployment_id',d.id,'name',coalesce(nullif(d.display_name,''),d.name),'role',sc.role) ORDER BY d.id)
      FROM service_cis sc JOIN services d ON d.id=sc.service_id AND d.organization_id=$1
      WHERE sc.ci_id=h.id AND (d.deleted_at IS NULL OR sc.id=h.managed_binding_id)),'[]'),
      coalesce((SELECT jsonb_agg(to_jsonb(r)-'organization_id' ORDER BY r.id) FROM cmdb_host_attribute_rules r
       WHERE r.organization_id=$1 AND r.ci_type_id=h.ci_type_id AND (r.deployment_id=$3 OR r.template_id=$4)),'[]')
      FROM hosts h WHERE h.id=$2");
    let row: Option<(Value, Value, Value)> = sqlx::query_as(sqlx::AssertSqlSafe(&*sql))
        .bind(org)
        .bind(id)
        .bind(uuid(to, "deployment_id"))
        .bind(uuid(to, "template_id"))
        .fetch_optional(&mut *db)
        .await?;
    let Some((host, bindings, rules)) = row else {
        let summary = json!({"ci_id":id,"conflicts":[{"code":"unavailable"}],"changes":[]});
        return Ok(Plan {
            snapshot: Value::Null,
            meta: Value::Null,
            summary,
            unique: vec![],
        });
    };
    let rules = rules.as_array().cloned().unwrap_or_default();
    let mut conflicts = Vec::new();
    let old = host["stage"].as_str().unwrap_or("legacy");
    let new = b.target.stage.as_str();
    let membership = bindings
        .as_array()
        .into_iter()
        .flatten()
        .any(|v| v["deployment_id"] == to["deployment_id"]);
    if b.action == "reapply" {
        if !(membership || (old == "deployed" && host["deployment_id"] == to["deployment_id"]))
            || (old == "deployed" && host["deployment_id"] != to["deployment_id"])
        {
            add_conflict(&mut conflicts, "not_member", None, None);
        }
    } else if new == "deployed" {
        if !matches!(old, "idle" | "deployed") {
            add_conflict(&mut conflicts, "idle_first", None, None);
        } else if host["business_id"] != to["business_id"] {
            add_conflict(&mut conflicts, "move_business_first", None, None);
        }
    }
    let mut desired: BTreeMap<String, Vec<(Value, Value)>> = BTreeMap::new();
    for rule in &rules {
        for (key, value) in rule["attributes"].as_object().into_iter().flatten() {
            desired
                .entry(key.clone())
                .or_default()
                .push((json!({"rule_id":rule["id"],"revision":rule["revision"],"template_id":rule["template_id"],"deployment_id":rule["deployment_id"]}), value.clone()));
        }
    }
    let model = uuid(&host, "ci_type_id").ok_or_else(missing)?;
    // Never rewrite an old non-object meta unless a real rule is being applied and its data is valid.
    let old_meta = host["meta"].clone();
    let mut meta = old_meta.clone();
    let mut changes = Vec::new();
    let mut unique = Vec::new();
    if !desired.is_empty() {
        if meta.is_null() {
            meta = Value::Object(Map::new());
        }
        let defs = validation::load_attr_defs_on(db, model).await?;
        if !meta.is_object() {
            add_conflict(&mut conflicts, "invalid_meta", None, None);
        } else {
            for (key, values) in desired {
                let value = &values[0].1;
                let alternatives = values
                    .iter()
                    .map(|(rule, value)| {
                        let mut source = rule.clone();
                        source["value"] = value.clone();
                        source
                    })
                    .collect::<Vec<_>>();
                let disputed = values.iter().any(|v| v.1 != *value);
                let after = (!disputed).then_some(value);
                changes.push(json!({"field":key,"before":old_meta.get(&key),"after":after,"sources":alternatives}));
                if !defs.iter().any(|d| d.name == key) {
                    add_conflict(&mut conflicts, "unknown_attribute", Some(&key), None);
                    continue;
                }
                if disputed {
                    add_conflict(&mut conflicts, "rule_conflict", Some(&key), None);
                    continue;
                }
                if !b.replace_existing
                    && !old_meta[&key].is_null()
                    && !old_meta[&key].as_str().is_some_and(|s| s.trim().is_empty())
                    && old_meta[&key] != *value
                {
                    add_conflict(&mut conflicts, "existing_value", Some(&key), None);
                }
                meta[&key] = value.clone();
            }
            if meta != old_meta {
                if let Err(errors) = validation::validate_meta_update(&defs, &old_meta, &meta) {
                    for e in errors {
                        add_conflict(
                            &mut conflicts,
                            "validation",
                            Some(&e.attribute),
                            Some(&e.message),
                        );
                    }
                }
                match validation::check_unique_constraints_on(db, org, model, &meta, Some(id)).await
                {
                    Err(AppError::Structured(_, _, msg, _)) => {
                        add_conflict(&mut conflicts, "unique", None, Some(&msg))
                    }
                    Err(e) => return Err(e),
                    Ok(()) => {}
                }
                for con in validation::load_unique_constraints_on(db, org, model).await? {
                    let keys: Option<Vec<String>> = con
                        .attr_names
                        .iter()
                        .map(|k| match &meta[k] {
                            Value::String(s) => Some(s.clone()),
                            Value::Bool(n) => Some(n.to_string()),
                            Value::Number(n) => Some(n.to_string()),
                            _ => None,
                        })
                        .collect();
                    if let Some(keys) = keys {
                        unique.push((model, con.name, keys));
                    }
                }
            }
        }
    }
    let before = json!({"stage":host["stage"],"directory_id":host["directory_id"],"business_id":host["business_id"],"deployment_id":host["deployment_id"]});
    let removing = host.get("managed_binding_id").filter(|v| {
        !v.is_null() && b.action == "move" && host["deployment_id"] != to["deployment_id"]
    });
    let retained = bindings
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| removing != Some(&v["id"]) || v["role"] != "host_pool")
        .collect::<Vec<_>>();
    let result = json!({"ci_id":id,"name":host["name"],"before":before,"target":to,"changes":changes,"conflicts":conflicts,
        "retained_bindings":retained,"adds_binding":b.action=="move"&&new=="deployed"&&!membership,
        "removes_binding":removing.is_some_and(|i|bindings.as_array().into_iter().flatten().any(|v|&v["id"]==i && v["role"]=="host_pool"))});
    Ok(Plan {
        snapshot: json!({"host":host,"bindings":bindings,"rules":rules,"destination":to}),
        summary: result,
        meta,
        unique,
    })
}

#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/host-pool/preview",params(("org_id"=Uuid,Path,description="Environment")),request_body=HostPoolMove,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Preview each host's operational membership, attribute changes and conflicts")))]
pub async fn preview(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<HostPoolMove>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    write_access(&s, org, actor).await?;
    b.validate()?;
    let mut tx = s.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    let dest = destination(&mut tx, org, &b.target).await?;
    let mut plans = Vec::new();
    let mut signatures: BTreeMap<(Uuid, String, Vec<String>), usize> = BTreeMap::new();
    for id in &b.ci_ids {
        let p = plan(&mut tx, org, *id, &b, &dest).await?;
        if p.summary["conflicts"]
            .as_array()
            .is_some_and(|v| v.is_empty())
        {
            for sig in &p.unique {
                *signatures.entry(sig.clone()).or_default() += 1;
            }
        }
        plans.push(p);
    }
    let id = Uuid::new_v4();
    let mut rows = Vec::new();
    sqlx::query("DELETE FROM cmdb_host_moves WHERE created_at<now()-interval '7 days'")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO cmdb_host_moves(id,organization_id,user_id,request) VALUES($1,$2,$3,$4)",
    )
    .bind(id)
    .bind(org)
    .bind(actor)
    .bind(json!(b))
    .execute(&mut *tx)
    .await?;
    for mut p in plans {
        let ci = uuid(&p.summary, "ci_id").ok_or_else(missing)?;
        if p.unique
            .iter()
            .any(|k| signatures.get(k).copied().unwrap_or_default() > 1)
        {
            if let Some(cs) = p.summary["conflicts"].as_array_mut() {
                cs.push(json!({"code":"batch_unique"}));
            }
        }
        let blocked = p.summary["conflicts"]
            .as_array()
            .filter(|v| !v.is_empty())
            .map(|v| json!({"ci_id":ci,"status":"rejected","conflicts":v}));
        sqlx::query("INSERT INTO cmdb_host_move_items(operation_id,ci_id,snapshot,result) VALUES($1,$2,$3,$4)").bind(id).bind(ci).bind(p.snapshot).bind(blocked).execute(&mut *tx).await?;
        rows.push(p.summary);
    }
    tx.commit().await?;
    Ok(Json(json!({"data":{"operation_id":id,"items":rows}})))
}

async fn apply_one(
    db: &PgPool,
    org: Uuid,
    actor: Uuid,
    op: Uuid,
    ci: Uuid,
    b: &HostPoolMove,
) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE")
        .execute(&mut *tx)
        .await?;
    let (snapshot,previous,expired):(Value,Option<Value>,bool)=sqlx::query_as("SELECT i.snapshot,i.result,o.created_at<now()-interval '30 minutes' FROM cmdb_host_moves o JOIN cmdb_host_move_items i ON o.id=i.operation_id WHERE o.organization_id=$1 AND o.user_id=$2 AND o.id=$3 AND i.ci_id=$4 FOR UPDATE OF i")
      .bind(org).bind(actor).bind(op).bind(ci).fetch_one(&mut *tx).await?;
    if let Some(v) = previous {
        return Ok(v);
    }
    sqlx::query("SELECT id FROM cis WHERE organization_id=$1 AND id=$2 FOR UPDATE")
        .bind(org)
        .bind(ci)
        .fetch_optional(&mut *tx)
        .await?;
    let dest = destination(&mut tx, org, &b.target).await;
    let mut result = json!({"ci_id":ci,"status":"conflict","reason":"stale"});
    if expired {
        result["reason"] = json!("expired");
    } else if let Ok(ref dest) = dest {
        let p = plan(&mut tx, org, ci, b, dest).await?;
        if p.snapshot == snapshot
            && p.summary["conflicts"]
                .as_array()
                .is_some_and(|v| v.is_empty())
        {
            let h = &p.snapshot["host"];
            let stage = b.target.stage.as_str();
            let move_needed = b.action == "move"
                && (h["stage"] != stage
                    || h["directory_id"] != dest["directory_id"]
                    || h["business_id"] != dest["business_id"]
                    || h["deployment_id"] != dest["deployment_id"]
                    || (stage == "deployed" && p.summary["adds_binding"] == true));
            let changed = p.meta != h["meta"];
            if move_needed {
                if p.summary["removes_binding"] == true {
                    sqlx::query(
                        "DELETE FROM service_cis WHERE id=$1 AND ci_id=$2 AND role='host_pool'",
                    )
                    .bind(uuid(h, "managed_binding_id"))
                    .bind(ci)
                    .execute(&mut *tx)
                    .await?;
                }
                let binding = if p.summary["adds_binding"] == true {
                    sqlx::query_scalar::<_,Uuid>("INSERT INTO service_cis(service_id,ci_id,role) VALUES($1,$2,'host_pool') RETURNING id").bind(b.target.deployment_id).bind(ci).fetch_one(&mut *tx).await?.into()
                } else if stage == "deployed" && dest["deployment_id"] == h["deployment_id"] {
                    uuid(h, "managed_binding_id")
                } else {
                    None
                };
                sqlx::query("INSERT INTO cmdb_host_placements(ci_id,organization_id,stage,directory_id,business_id,deployment_id,managed_binding_id) VALUES($1,$2,$3,$4,$5,$6,$7)
                  ON CONFLICT(ci_id) DO UPDATE SET stage=excluded.stage,directory_id=excluded.directory_id,business_id=excluded.business_id,deployment_id=excluded.deployment_id,managed_binding_id=excluded.managed_binding_id,version=cmdb_host_placements.version+1")
                  .bind(ci).bind(org).bind(stage).bind(uuid(dest,"directory_id")).bind(uuid(dest,"business_id")).bind(b.target.deployment_id).bind(binding).execute(&mut *tx).await?;
            }
            if changed {
                sqlx::query("UPDATE cis SET meta=$3 WHERE organization_id=$1 AND id=$2 AND deleted_at IS NULL").bind(org).bind(ci).bind(&p.meta).execute(&mut *tx).await?;
            }
            if move_needed || changed {
                audit(
                    &mut tx,
                    org,
                    actor,
                    AuditTarget {
                        kind: "host_placement",
                        id: ci,
                        ci: Some(ci),
                        name: h["name"].as_str().unwrap_or(""),
                    },
                    if b.action == "reapply" {
                        "host_attributes"
                    } else {
                        "host_move"
                    },
                    json!({"operation_id":op,"ci_id":ci,"name":h["name"],"before":p.summary["before"],"after":if b.action=="reapply"{p.summary["before"].clone()}else{dest.clone()},"rule_target":dest,"changes":p.summary["changes"]}),
                )
                .await?;
            }
            result =
                json!({"ci_id":ci,"status":if changed||move_needed{"applied"}else{"unchanged"}});
        } else if p.snapshot == snapshot {
            result["conflicts"] = p.summary["conflicts"].clone();
        }
    } else if let Err(err) = dest {
        if !matches!(err, AppError::NotFound(_)) {
            return Err(err);
        }
    }
    sqlx::query("UPDATE cmdb_host_move_items SET result=$3 WHERE operation_id=$1 AND ci_id=$2")
        .bind(op)
        .bind(ci)
        .bind(&result)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(result)
}
#[utoipa::path(post,path="/api/v1/orgs/{org_id}/cmdb/host-pool/apply",params(("org_id"=Uuid,Path,description="Environment")),request_body=HostPoolApply,tag="cmdb",security(("bearer_auth"=[])),responses((status=200,description="Apply reviewed operations per host, atomically and idempotently")))]
pub async fn apply(
    State(s): State<AppState>,
    Extension(c): Extension<Claims>,
    Path(org): Path<Uuid>,
    Json(b): Json<HostPoolApply>,
) -> AppResult<Json<Value>> {
    let actor = c.user_id()?;
    write_access(&s, org, actor).await?;
    let request: Value = sqlx::query_scalar(
        "SELECT request FROM cmdb_host_moves WHERE organization_id=$1 AND user_id=$2 AND id=$3",
    )
    .bind(org)
    .bind(actor)
    .bind(b.operation_id)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(missing)?;
    let q: HostPoolMove =
        serde_json::from_value(request).map_err(|e| AppError::Internal(e.into()))?;
    let mut rows = Vec::new();
    for ci in &q.ci_ids {
        let mut tries = 0;
        loop {
            match apply_one(&s.db, org, actor, b.operation_id, *ci, &q).await {
                Ok(v) => {
                    rows.push(v);
                    break;
                }
                Err(AppError::Database(e))
                    if tries < 3
                        && e.as_database_error()
                            .and_then(|e| e.code())
                            .is_some_and(|code| {
                                matches!(code.as_ref(), "40001" | "40P01" | "23505" | "23503")
                            }) =>
                {
                    tries += 1
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(Json(
        json!({"data":{"operation_id":b.operation_id,"items":rows}}),
    ))
}
