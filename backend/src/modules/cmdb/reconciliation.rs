//! Resolve source observations before changing CIs. Model locks serialize competing
//! imports (including CSV and reviewer decisions); row locks protect concurrent CI edits.
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{PgConnection, PgPool};

use uuid::Uuid;

use super::validation;
mod api;
pub use api::*;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Observation {
    pub name: String,
    pub meta: Value,
    pub ci_id: Option<Uuid>,
    pub cloud_account_id: Option<Uuid>,
    pub cloud_resource_id: Option<String>,
    pub cloud_provider: Option<String>,
    pub cloud_region: Option<String>,
    pub display_name: Option<String>,
    pub skip_existing: bool,
}

pub(super) struct SourceObject {
    pub org: Uuid,
    pub model: Uuid,
    pub source: String,
    pub external_id: String,
    pub observed: Observation,
}

#[derive(sqlx::FromRow)]
struct Record {
    id: Uuid,
    ci_id: Option<Uuid>,
    state: String,
    version: i64,
    observation: Value,
    candidates: Vec<Uuid>,
    reason: Option<String>,
    decision: Option<String>,
    decided_by: Option<Uuid>,
    decision_reason: Option<String>,
}

const RECORD: &str = "SELECT id,ci_id,state,version,observation,candidates,reason,decision,decided_by,decision_reason
    FROM ci_source_records WHERE organization_id=$1 AND ci_type_id=$2 AND source=$3 AND external_id=$4";

pub(super) struct Outcome {
    pub status: &'static str,
    pub ci_id: Option<Uuid>,
    pub review_id: Option<Uuid>,
    pub reason: Option<&'static str>,
}

fn invalid(message: &str) -> AppError {
    AppError::Validation(message.into())
}
fn conflict(message: &str) -> AppError {
    AppError::Conflict(message.into())
}

pub(super) fn valid_source_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

async fn lock_model(db: &mut PgConnection, org: Uuid, model: Uuid) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text,0))")
        .bind(format!("ci-import:{org}:{model}"))
        .execute(&mut *db)
        .await?;
    ensure_model(db, org, model).await
}

async fn ensure_model(db: &mut PgConnection, org: Uuid, model: Uuid) -> AppResult<()> {
    let visible:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM ci_types WHERE id=$1 AND (organization_id=$2 OR organization_id IS NULL) AND deleted_at IS NULL)")
        .bind(model).bind(org).fetch_one(db).await?;
    if !visible {
        return Err(AppError::NotFound("CI type not found".into()));
    }
    Ok(())
}

pub(super) async fn manual_write(
    db: &PgPool,
    org: Uuid,
    model: Uuid,
) -> AppResult<sqlx::Transaction<'_, sqlx::Postgres>> {
    let mut tx = db.begin().await?;
    lock_model(&mut tx, org, model).await?;
    sqlx::query("SELECT set_config('cloudatlas.manual_ci_edit','on',true)")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

struct Matches {
    ids: Vec<Uuid>,
    reason: Option<&'static str>,
    strong: bool,
}

async fn identify(
    db: &mut PgConnection,
    item: &SourceObject,
    old: Option<&Record>,
) -> AppResult<Matches> {
    let o = &item.observed;
    if (o.cloud_account_id.is_some() && o.cloud_resource_id.is_none())
        || (o.cloud_account_id.is_none() && o.cloud_resource_id.is_some() && o.ci_id.is_none())
    {
        return Err(invalid(
            "Provide both cloud_account_id and cloud_resource_id",
        ));
    }
    if let Some(account) = o.cloud_account_id {
        let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM cloud_accounts WHERE id=$1 AND organization_id=$2 AND deleted_at IS NULL)")
            .bind(account).bind(item.org).fetch_one(&mut *db).await?;
        if !allowed {
            return Err(invalid("Cloud account unavailable in this environment"));
        }
    }
    let constraints = validation::load_unique_constraints_on(db, item.org, item.model).await?;
    let mut patterns = Vec::new();
    for rule in constraints {
        let mut pattern = Map::new();
        for key in &rule.attr_names {
            if let Some(v) = o
                .meta
                .get(key)
                .filter(|v| v.is_string() || v.is_number() || v.is_boolean())
            {
                pattern.insert(key.clone(), v.clone());
            }
        }
        if !pattern.is_empty() && pattern.len() == rule.attr_names.len() {
            patterns.push(Value::Object(pattern))
        }
    }
    let bound = old.and_then(|r| r.ci_id);
    let mut ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM cis WHERE organization_id=$1 AND ci_type_id=$2 AND deleted_at IS NULL
        AND (id=$3 OR id=$4 OR (cloud_account_id=$5 AND cloud_resource_id=$6)) ORDER BY id",
    )
    .bind(item.org)
    .bind(item.model)
    .bind(bound)
    .bind(o.ci_id)
    .bind(o.cloud_account_id)
    .bind(&o.cloud_resource_id)
    .fetch_all(&mut *db)
    .await?;
    if !patterns.is_empty() {
        let matched:Vec<Uuid>=sqlx::query_scalar("SELECT c.id FROM cis c WHERE c.organization_id=$1 AND c.ci_type_id=$2 AND c.deleted_at IS NULL
            AND EXISTS(SELECT FROM jsonb_array_elements($3) pattern WHERE NOT EXISTS(
                SELECT FROM jsonb_each_text(pattern) k WHERE (c.meta->>k.key) IS DISTINCT FROM k.value))")
            .bind(item.org).bind(item.model).bind(json!(patterns)).fetch_all(&mut *db).await?;
        ids.extend(matched);
        ids.sort();
        ids.dedup();
    }
    if o.ci_id.is_some_and(|id| !ids.contains(&id)) {
        return Err(invalid(
            "Explicit CI not found in this organization and type",
        ));
    }
    if old.is_some_and(|r| r.state == "linked" && r.ci_id.is_none())
        || bound.is_some_and(|id| !ids.contains(&id))
    {
        return Ok(Matches {
            ids,
            reason: Some("inactive_binding"),
            strong: true,
        });
    }
    // A receipt hash for an anonymous CSV row deduplicates exact retries, but
    // cannot disambiguate namesakes introduced after that receipt was created.
    let anonymous_retry = item.source.starts_with("csv:")
        && item.external_id.starts_with("row:")
        && patterns.is_empty();
    if let Some(record) =
        old.filter(|r| anonymous_retry && r.ci_id.is_some() && r.decision.is_none())
    {
        let others:Vec<Uuid>=sqlx::query_scalar("SELECT id FROM cis WHERE organization_id=$1 AND ci_type_id=$2 AND deleted_at IS NULL AND name=$3 AND id<>$4")
            .bind(item.org).bind(item.model).bind(&o.name).bind(record.ci_id).fetch_all(&mut *db).await?;
        if !others.is_empty() {
            ids.extend(others);
            ids.sort();
            ids.dedup();
            return Ok(Matches {
                ids,
                reason: Some("name_match"),
                strong: false,
            });
        }
    }
    if !ids.is_empty() {
        let ambiguous = ids.len() > 1;
        return Ok(Matches {
            ids,
            reason: ambiguous.then_some("ambiguous_identity"),
            strong: true,
        });
    }
    let legacy: Vec<Uuid> = if item.source.starts_with("external:") {
        sqlx::query_scalar("SELECT c.id FROM cis c WHERE c.organization_id=$1 AND c.ci_type_id=$2 AND c.deleted_at IS NULL AND c.meta->>'external_id'=$3
            AND NOT EXISTS(SELECT FROM ci_source_records s WHERE s.ci_id=c.id AND s.source LIKE 'external:%' AND s.state='linked') ORDER BY c.id")
            .bind(item.org).bind(item.model).bind(&item.external_id).fetch_all(&mut *db).await?
    } else {
        vec![]
    };
    // A different verified cloud key or complete unique key distinguishes namesakes.
    if legacy.is_empty() && (o.cloud_account_id.is_some() || !patterns.is_empty()) {
        return Ok(Matches {
            ids,
            reason: None,
            strong: false,
        });
    }
    ids=sqlx::query_scalar("SELECT id FROM cis WHERE organization_id=$1 AND ci_type_id=$2 AND deleted_at IS NULL AND name=$3 ORDER BY id")
        .bind(item.org).bind(item.model).bind(&o.name).fetch_all(db).await?;
    let reason = if !legacy.is_empty() {
        Some("legacy_external_id")
    } else if !ids.is_empty() {
        Some("name_match")
    } else {
        None
    };
    ids.extend(legacy);
    ids.sort();
    ids.dedup();
    Ok(Matches {
        ids,
        reason,
        strong: false,
    })
}

#[derive(sqlx::FromRow)]
struct Target {
    name: String,
    meta: Value,
    display_name: Option<String>,
    cloud_region: Option<String>,
    cloud_account_id: Option<Uuid>,
    cloud_resource_id: Option<String>,
}
impl Target {
    fn fields(&self) -> Map<String, Value> {
        let mut result = self.meta.as_object().cloned().unwrap_or_default();
        result.insert("$name".into(), json!(self.name));
        result.insert("$cloud_region".into(), json!(self.cloud_region));
        result.insert("$display_name".into(), json!(self.display_name));
        result
    }
}

async fn apply(
    db: &mut PgConnection,
    item: &SourceObject,
    id: Option<Uuid>,
    actor: Option<Uuid>,
    dry: bool,
) -> AppResult<Outcome> {
    let o = &item.observed;
    let target = if let Some(id) = id {
        // Dry runs use the transaction snapshot; real imports lock before inspecting provenance.
        if !dry {
            sqlx::query("SELECT id FROM cis WHERE organization_id=$1 AND ci_type_id=$2 AND id=$3 AND deleted_at IS NULL FOR UPDATE")
                .bind(item.org).bind(item.model).bind(id).fetch_optional(&mut *db).await?;
        }
        Some(sqlx::query_as::<_,Target>("SELECT name,meta,display_name,cloud_region,cloud_account_id,cloud_resource_id FROM cis
            WHERE organization_id=$1 AND ci_type_id=$2 AND id=$3 AND deleted_at IS NULL")
            .bind(item.org).bind(item.model).bind(id).fetch_optional(&mut *db).await?.ok_or_else(|| conflict("CI changed; refresh the candidates"))?)
    } else {
        None
    };
    if let Some(t) = &target {
        if (o.cloud_account_id.is_some() && t.cloud_account_id != o.cloud_account_id)
            || (o.cloud_resource_id.is_some() && t.cloud_resource_id != o.cloud_resource_id)
        {
            return Err(conflict(
                "Imported cloud identity differs from the matched CI",
            ));
        }
        if o.skip_existing {
            return Ok(Outcome {
                status: "skipped",
                ci_id: id,
                reason: None,
                review_id: None,
            });
        }
    }
    let policy:Value=sqlx::query_scalar("SELECT coalesce((SELECT fields FROM ci_field_authorities WHERE organization_id=$1 AND ci_type_id=$2),'{}')")
        .bind(item.org).bind(item.model).fetch_one(&mut *db).await?;
    let owners: std::collections::HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        "SELECT field,source FROM ci_field_provenance WHERE ci_id=$1",
    )
    .bind(id)
    .fetch_all(&mut *db)
    .await?
    .into_iter()
    .collect();
    let existing = target.as_ref().map(Target::fields).unwrap_or_default();
    let mut applied = Map::new();
    let mut incoming = o
        .meta
        .as_object()
        .cloned()
        .ok_or_else(|| invalid("Source attributes must be an object"))?;
    if incoming.keys().any(|k| k.starts_with('$')) {
        return Err(invalid("Attribute keys beginning with $ are reserved"));
    }
    incoming.insert("$name".into(), json!(&o.name));
    if let Some(v) = &o.cloud_region {
        incoming.insert("$cloud_region".into(), json!(v));
    }
    if let Some(v) = &o.display_name {
        incoming.insert("$display_name".into(), json!(v));
    }
    for (key, val) in incoming {
        let owner = owners.get(&key).map(String::as_str);
        let rule = policy.get(&key).and_then(Value::as_str);
        // An explicit model policy supersedes past writers. Without a policy,
        // only the prior source may replace its value; local/manual edits stay.
        let allowed = match rule {
            Some(s) => s == item.source,
            None => {
                owner == Some(item.source.as_str())
                    || (owner.is_none() && existing.get(&key).is_none_or(Value::is_null))
            }
        };
        if allowed {
            applied.insert(key, val);
        }
    }
    let mut result = existing.clone();
    result.extend(applied.clone());
    let name = result
        .remove("$name")
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or_else(|| invalid("The authority policy requires a CI name from another source"))?;
    let display = result.remove("$display_name").unwrap_or_default();
    let region = result.remove("$cloud_region").unwrap_or_default();
    let meta = Value::Object(result);
    let defs = validation::load_attr_defs_on(db, item.model).await?;
    let checked = match &target {
        Some(t) => validation::validate_meta_update(&defs, &t.meta, &meta),
        None => validation::validate_meta(&defs, &meta),
    };
    checked.map_err(validation::validation_error)?;
    validation::check_unique_constraints_on(db, item.org, item.model, &meta, id).await?;
    let changed = target.as_ref().is_none_or(|t| {
        t.meta != meta
            || t.name != name
            || t.display_name.as_deref() != display.as_str()
            || t.cloud_region.as_deref() != region.as_str()
    });
    let status = if id.is_none() {
        "created"
    } else if changed {
        "updated"
    } else {
        "unchanged"
    };
    if dry {
        return Ok(Outcome {
            status,
            ci_id: id,
            reason: None,
            review_id: None,
        });
    }
    let id=match id {
        Some(id)=>{
            if changed {
                sqlx::query("SELECT set_config('cloudatlas.reconciliation_write','on',true)").execute(&mut *db).await?;
                sqlx::query("UPDATE cis SET name=$2,meta=$3,display_name=$4,cloud_region=$5,updated_at=now() WHERE id=$1")
                    .bind(id).bind(&name).bind(&meta).bind(display.as_str()).bind(region.as_str()).execute(&mut *db).await?;
            }
            id
        }
        None=>sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name,meta,display_name,cloud_region,cloud_provider,cloud_account_id,cloud_resource_id,lifecycle_state,discovered_at)
             VALUES($1,$2,$3,$4,$5,$6,$7::text::cloud_provider,$8,$9,'active',now()) RETURNING id")
             .bind(item.org).bind(item.model).bind(&name).bind(&meta).bind(display.as_str()).bind(region.as_str())
             .bind(&o.cloud_provider).bind(o.cloud_account_id).bind(&o.cloud_resource_id).fetch_one(&mut *db).await?,
    };
    if !applied.is_empty() {
        sqlx::query("INSERT INTO ci_field_provenance(ci_id,field,source,value) SELECT $1,key,$2,value FROM jsonb_each($3)
            ON CONFLICT(ci_id,field) DO UPDATE SET source=excluded.source,value=excluded.value
            WHERE (ci_field_provenance.source,ci_field_provenance.value) IS DISTINCT FROM (excluded.source,excluded.value)")
            .bind(id).bind(&item.source).bind(Value::Object(applied)).execute(&mut *db).await?;
    }
    if changed {
        sqlx::query("INSERT INTO ci_audit_logs(ci_id,organization_id,user_id,operation,source,field_changes) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(id).bind(item.org).bind(actor).bind(if target.is_some(){"update"}else{"create"})
            .bind(if item.source.starts_with("csv:"){"bulk_import"}else{"external_sync"})
            .bind(json!({"source":item.source,"external_id":item.external_id,"before":existing,"after":meta})).execute(&mut *db).await?;
    }
    Ok(Outcome {
        status,
        ci_id: Some(id),
        reason: None,
        review_id: None,
    })
}

/// Update the latest observation and append immutable evidence on substantive changes.
/// Polling the same record keeps its review version and history stable.
async fn save_record(
    db: &mut PgConnection,
    item: &SourceObject,
    old: Option<&Record>,
    out: &Outcome,
    candidates: &[Uuid],
    decision: Option<(&str, &str)>,
    actor: Option<Uuid>,
) -> AppResult<Uuid> {
    let state = match out.status {
        "pending" => "pending",
        "ignored" => "ignored",
        _ => "linked",
    };
    let observation = json!(item.observed);
    let changed = old.is_none_or(|r| {
        r.state != state
            || r.ci_id != out.ci_id
            || r.observation != observation
            || r.candidates != candidates
            || r.reason.as_deref() != out.reason
    }) || decision.is_some();
    let id = old.map(|r| r.id).unwrap_or_else(Uuid::new_v4);
    let keep_decision = old.is_some_and(|r| r.state == state && r.ci_id == out.ci_id);
    sqlx::query("INSERT INTO ci_source_records(id,organization_id,ci_type_id,source,external_id,ci_id,state,reason,candidates,observation,decision,decision_reason,decided_by,decided_at)
      VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,CASE WHEN $11::text IS NULL THEN NULL ELSE $13::uuid END,CASE WHEN $11::text IS NOT NULL THEN now() END)
      ON CONFLICT(id) DO UPDATE SET ci_id=excluded.ci_id,state=excluded.state,reason=excluded.reason,candidates=excluded.candidates,
      observation=excluded.observation,observed_at=now(),version=ci_source_records.version+CASE WHEN $14 THEN 1 ELSE 0 END,
      decision=CASE WHEN $15 THEN ci_source_records.decision ELSE excluded.decision END,
      decision_reason=CASE WHEN $15 THEN ci_source_records.decision_reason ELSE excluded.decision_reason END,
      decided_by=CASE WHEN $15 THEN ci_source_records.decided_by ELSE excluded.decided_by END,
      decided_at=CASE WHEN $15 THEN ci_source_records.decided_at ELSE excluded.decided_at END")
      .bind(id).bind(item.org).bind(item.model).bind(&item.source).bind(&item.external_id).bind(out.ci_id).bind(state)
      .bind(out.reason).bind(candidates).bind(&observation).bind(decision.map(|d|d.0)).bind(decision.map(|d|d.1))
      .bind(actor).bind(changed).bind(keep_decision && decision.is_none()).execute(&mut *db).await?;
    if changed || matches!(out.status, "created" | "updated") {
        let mut historical = observation;
        if out.status == "pending" {
            historical["review"] = json!({"reason":out.reason,"candidates":candidates});
        } else if let Some(previous) = old.filter(|_| decision.is_some()) {
            historical["review"] = json!({"reason":previous.reason,"candidates":previous.candidates,"previous_ci_id":previous.ci_id});
        }
        sqlx::query("INSERT INTO ci_source_history(record_id,ci_id,action,observation,actor,reason) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(id).bind(out.ci_id).bind(decision.map(|d|d.0).unwrap_or(out.status)).bind(&historical)
            .bind(actor).bind(decision.map(|d|d.1).or(out.reason)).execute(db).await?;
    }
    Ok(id)
}

pub(super) async fn ingest(
    db: &PgPool,
    item: &SourceObject,
    dry: bool,
    actor: Option<Uuid>,
) -> AppResult<Outcome> {
    if item.external_id.trim().is_empty()
        || item.external_id.len() > 1024
        || item.observed.name.trim().is_empty()
    {
        return Err(invalid(
            "A nonempty source object ID and CI name are required",
        ));
    }
    let mut tx = db.begin().await?;
    if dry {
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        ensure_model(&mut tx, item.org, item.model).await?;
    } else {
        lock_model(&mut tx, item.org, item.model).await?;
    }
    let old = sqlx::query_as::<_, Record>(RECORD)
        .bind(item.org)
        .bind(item.model)
        .bind(&item.source)
        .bind(&item.external_id)
        .fetch_optional(&mut *tx)
        .await?;
    if old
        .as_ref()
        .is_some_and(|r| r.state == "ignored" && r.observation == json!(item.observed))
    {
        if !dry {
            sqlx::query("UPDATE ci_source_records SET observed_at=now() WHERE id=$1")
                .bind(old.as_ref().map(|r| r.id))
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        return Ok(Outcome {
            status: "ignored",
            ci_id: None,
            review_id: old.map(|r| r.id),
            reason: None,
        });
    }
    let matches = identify(&mut tx, item, old.as_ref()).await?;
    let reason = matches.reason.or_else(|| {
        old.as_ref()
            .filter(|r| r.state == "pending")
            .map(|_| "review_required")
    });
    let mut out = if let Some(reason) = reason {
        Outcome {
            status: "pending",
            ci_id: old.as_ref().and_then(|r| r.ci_id),
            review_id: None,
            reason: Some(reason),
        }
    } else {
        apply(&mut tx, item, matches.ids.first().copied(), actor, dry).await?
    };
    if !dry {
        let candidates = if out.status == "pending" {
            matches.ids.as_slice()
        } else {
            &[]
        };
        let id = save_record(&mut tx, item, old.as_ref(), &out, candidates, None, actor).await?;
        if out.status == "pending" {
            out.review_id = Some(id)
        }
        tx.commit().await?;
    }
    Ok(out)
}
