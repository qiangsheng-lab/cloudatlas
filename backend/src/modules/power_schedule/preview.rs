use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{Acquire, PgConnection, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult};

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ResourceFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pool_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tags: Option<Map<String, Value>>,
}

fn parse_filter(value: &Value) -> AppResult<ResourceFilter> {
    // The original form stored its text directly in JSONB.
    let object = match value.as_str().map(str::trim) {
        Some("") => json!({}),
        Some(text) if text.starts_with("tag:") => {
            let (key, val) = text[4..]
                .split_once('=')
                .filter(|(k, _)| !k.trim().is_empty())
                .ok_or_else(|| AppError::Validation("Expected tag:key=value".into()))?;
            json!({"tags": { (key.trim()): val }})
        }
        Some(text) => serde_json::from_str(text)
            .map_err(|_| AppError::Validation("Expected a JSON filter or tag:key=value".into()))?,
        None => value.clone(),
    };
    let fields = object
        .as_object()
        .ok_or_else(|| AppError::Validation("Expected a filter object".into()))?;
    if fields.values().any(Value::is_null) {
        return Err(AppError::Validation(
            "Explicit filters require a value".into(),
        ));
    }
    let filter: ResourceFilter = serde_json::from_value(object)
        .map_err(|e| AppError::Validation(format!("Invalid resource filter: {e}")))?;
    if filter
        .resource_type
        .as_deref()
        .is_some_and(|s| s.trim().is_empty())
    {
        return Err(AppError::Validation("Resource type is empty".into()));
    }
    Ok(filter)
}

pub(super) fn normalized_filter(value: &Value) -> AppResult<Value> {
    Ok(json!(parse_filter(value)?))
}

pub(super) fn timezone(value: &str) -> AppResult<Tz> {
    value
        .parse()
        .map_err(|_| AppError::Validation("Unknown IANA timezone".into()))
}

pub(super) fn next_preview(expr: &str, tz: Tz, now: DateTime<Utc>) -> AppResult<DateTime<Utc>> {
    let local = now.with_timezone(&tz);
    // Five fields use Unix weekday numbering. Keep the established seconds-first
    // grammar and weekday numbering for schedules created through the legacy API.
    let next = if expr.split_whitespace().count() == 5 {
        expr.parse::<croner::Cron>()
            .ok()
            .and_then(|cron| cron.find_next_occurrence(&local, false).ok())
    } else {
        expr.parse::<cron::Schedule>()
            .ok()
            .and_then(|cron| cron.after(&local).next())
    };
    next.map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| AppError::Validation("Invalid cron or no future occurrence".into()))
}

async fn match_count(db: &mut PgConnection, org: Uuid, filter: &Value) -> AppResult<i64> {
    let filter = parse_filter(filter)?;
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM resources WHERE organization_id=$1 AND active
          AND ($2::uuid IS NULL OR pool_id=$2)
          AND ($3::text IS NULL OR resource_type::text=$3)
          AND ($4::jsonb IS NULL OR tags @> $4)",
    )
    .bind(org)
    .bind(filter.pool_id)
    .bind(filter.resource_type)
    .bind(filter.tags.map(Value::Object))
    .fetch_one(db)
    .await?)
}

pub(super) fn matched_status(count: i64) -> &'static str {
    if count == 0 {
        "no_matches"
    } else {
        "matched"
    }
}

pub(super) async fn on_demand(db: &PgPool, org: Uuid, schedule: Uuid) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    let filter = sqlx::query_scalar::<_, Value>(
        "SELECT resource_filter FROM power_schedules
        WHERE id=$1 AND organization_id=$2 FOR SHARE",
    )
    .bind(schedule)
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Schedule not found".into()))?;
    let count = match_count(&mut tx, org, &filter).await?;
    tx.commit().await?;
    Ok(
        json!({"mode":"preview","status":matched_status(count),"matched_resources":count,"observed_at":Utc::now()}),
    )
}

#[derive(sqlx::FromRow)]
struct Trigger {
    organization_id: Uuid,
    resource_filter: Value,
    timezone: String,
    cron_expression: String,
    next_run_at: Option<DateTime<Utc>>,
}

const DUE: &str = "s.is_active AND (t.next_run_at <= now() OR (t.next_run_at IS NULL AND t.preview_error IS DISTINCT FROM 'invalid_schedule'))";

pub(crate) async fn run_due(db: &PgPool) -> AppResult<()> {
    let sql = format!("SELECT t.id FROM power_schedule_triggers t JOIN power_schedules s ON s.id=t.schedule_id WHERE {DUE}");
    let ids = sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(&*sql))
        .fetch_all(db)
        .await?;
    for id in ids {
        if let Err(error) = preview_due_trigger(db, id).await {
            tracing::error!(trigger_id=%id, %error, "Could not record power schedule preview");
        }
    }
    Ok(())
}

async fn preview_due_trigger(db: &PgPool, id: Uuid) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let sql = format!(
        "SELECT s.organization_id,s.resource_filter,s.timezone,t.cron_expression,t.next_run_at
        FROM power_schedule_triggers t JOIN power_schedules s ON s.id=t.schedule_id
        WHERE t.id=$1 AND {DUE} FOR UPDATE OF s,t SKIP LOCKED"
    );
    let Some(trigger) = sqlx::query_as::<_, Trigger>(sqlx::AssertSqlSafe(&*sql))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(());
    };
    let now = Utc::now();
    let next =
        timezone(&trigger.timezone).and_then(|tz| next_preview(&trigger.cron_expression, tz, now));
    if let Ok(time) = next.as_ref() {
        if trigger.next_run_at.is_none() {
            sqlx::query("UPDATE power_schedule_triggers SET next_run_at=$2 WHERE id=$1")
                .bind(id)
                .bind(time)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(());
        }
    }
    let (count, error) = if next.is_err() {
        (None, Some("invalid_schedule"))
    } else {
        // A PostgreSQL error aborts the statement transaction. A savepoint lets
        // the outer transaction still persist a failed preview and its next due time.
        let mut attempt = tx.begin().await?;
        match match_count(
            &mut attempt,
            trigger.organization_id,
            &trigger.resource_filter,
        )
        .await
        {
            Ok(count) => {
                attempt.commit().await?;
                (Some(count), None)
            }
            Err(err) => {
                attempt.rollback().await?;
                tracing::warn!(trigger_id=%id,error=%err,"Power schedule preview failed");
                (
                    None,
                    Some(if matches!(err, AppError::Validation(_)) {
                        "invalid_filter"
                    } else {
                        "query_failed"
                    }),
                )
            }
        }
    };
    sqlx::query(
        "UPDATE power_schedule_triggers SET last_run_at=$2,next_run_at=$3,
        preview_status=$4,preview_matched=$5,preview_error=$6 WHERE id=$1",
    )
    .bind(id)
    .bind(now)
    .bind(next.ok())
    .bind(count.map(matched_status).unwrap_or("failed"))
    .bind(count)
    .bind(error)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_cron_observes_weekdays_and_schedule_timezone() {
        let now = "2026-11-27T15:00:00Z".parse::<DateTime<Utc>>().unwrap(); // Friday 23:00 in Shanghai
        let tz = timezone("Asia/Shanghai").unwrap();
        let expected = "2026-11-30T14:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(next_preview("0 22 * * 1-5", tz, now).unwrap(), expected);
        assert_eq!(
            next_preview("0 0 22 * * MON-FRI", tz, now).unwrap(),
            expected
        );
        assert!(next_preview("invalid", tz, now).is_err());
        assert!(timezone("unknown").is_err());
    }

    #[test]
    fn legacy_text_filters_do_not_broaden_the_preview() {
        assert_eq!(
            normalized_filter(&json!("tag:env=dev")).unwrap(),
            json!({"tags":{"env":"dev"}})
        );
        assert_eq!(normalized_filter(&json!("")).unwrap(), json!({}));
        for invalid in [
            json!("tag:env"),
            json!({"pool_id":null}),
            json!({"pool_id":"bad"}),
            json!({"region":"typo"}),
            json!({"tags":[]}),
        ] {
            assert!(parse_filter(&invalid).is_err());
        }
    }

    #[tokio::test]
    async fn scheduled_preview_persists_zero_and_query_failure_separately() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            return;
        };
        let db = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let org: Uuid = sqlx::query_scalar(
            "INSERT INTO organizations(name,slug) VALUES('preview',$1) RETURNING id",
        )
        .bind(Uuid::new_v4().to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        let account:Uuid=sqlx::query_scalar("INSERT INTO cloud_accounts(organization_id,name,provider,credentials_enc) VALUES($1,'preview','aws','fixture') RETURNING id")
            .bind(org).fetch_one(&db).await.unwrap();
        sqlx::query("INSERT INTO resources(organization_id,cloud_account_id,cloud_resource_id,resource_type,tags)
            VALUES($1,$2,'match','instance','{\"env\":\"dev\"}'),($1,$2,'other','instance','{\"env\":\"prod\"}')")
            .bind(org).bind(account).execute(&db).await.unwrap();
        let schedule:Uuid=sqlx::query_scalar("INSERT INTO power_schedules(organization_id,name,resource_filter) VALUES($1,'fixture',$2) RETURNING id")
            .bind(org).bind(json!("tag:env=dev")).fetch_one(&db).await.unwrap();
        let trigger:Uuid=sqlx::query_scalar("INSERT INTO power_schedule_triggers(schedule_id,cron_expression,action) VALUES($1,'0 22 * * 1-5','stop') RETURNING id")
            .bind(schedule).fetch_one(&db).await.unwrap();
        preview_due_trigger(&db, trigger).await.unwrap();
        let initialized:bool=sqlx::query_scalar("SELECT last_run_at IS NULL AND next_run_at>now() FROM power_schedule_triggers WHERE id=$1")
            .bind(trigger).fetch_one(&db).await.unwrap();
        assert!(initialized);
        for (filter, status, count, error) in [
            (json!("tag:env=dev"), "matched", Some(1_i64), None),
            (json!("tag:env=qa"), "no_matches", Some(0), None),
            (
                json!({"typo":"match all?"}),
                "failed",
                None,
                Some("invalid_filter"),
            ),
            (json!({}), "failed", None, Some("query_failed")),
        ] {
            sqlx::query("UPDATE power_schedules SET resource_filter=$2 WHERE id=$1")
                .bind(schedule)
                .bind(filter)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("UPDATE power_schedule_triggers SET next_run_at=now()-interval '1 minute' WHERE id=$1")
                .bind(trigger).execute(&db).await.unwrap();
            if error == Some("query_failed") {
                // Shadow inventory only on this private connection to exercise an actual SQL failure.
                sqlx::query("CREATE TEMP TABLE resources(id uuid)")
                    .execute(&db)
                    .await
                    .unwrap();
            }
            preview_due_trigger(&db, trigger).await.unwrap();
            let result:(String,Option<i64>,Option<String>,bool)=sqlx::query_as("SELECT preview_status,preview_matched,preview_error,next_run_at>last_run_at FROM power_schedule_triggers WHERE id=$1")
                .bind(trigger).fetch_one(&db).await.unwrap();
            assert_eq!(
                (result.0.as_str(), result.1, result.2.as_deref(), result.3),
                (status, count, error, true)
            );
        }
        sqlx::query("DELETE FROM organizations WHERE id=$1")
            .bind(org)
            .execute(&db)
            .await
            .unwrap();
    }
}
