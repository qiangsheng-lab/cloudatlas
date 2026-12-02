//! Read the same account-scoped billing and catalog evidence for inventory and findings.
use crate::error::AppResult;
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

pub(crate) enum Subject {
    Inventory { history: bool },
    Finding,
}

pub(crate) async fn enrich(
    db: &mut PgConnection,
    rows: &mut [Value],
    subject: Subject,
    currency: &str,
) -> AppResult<()> {
    let (id_field, lifetime, history) = match subject {
        Subject::Inventory { history } => ("id", true, history),
        Subject::Finding => ("resource_uuid", false, false),
    };
    let ids: Vec<Option<Uuid>> = rows
        .iter()
        .map(|r| r[id_field].as_str().and_then(|s| s.parse().ok()))
        .collect();
    let present: Vec<_> = ids.iter().flatten().copied().collect();
    if present.is_empty() {
        return Ok(());
    }
    let facts: HashMap<Uuid, Value> = sqlx::query_as(include_str!("attribution.sql"))
        .bind(&present)
        .bind(currency)
        .bind(lifetime)
        .bind(history)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect();
    for (row, id) in rows.iter_mut().zip(ids) {
        if let Some(fact) = id.and_then(|id| facts.get(&id)) {
            if let (Some(object), Some(fields)) = (row.as_object_mut(), fact.as_object()) {
                object.extend(fields.clone());
            }
        }
    }
    Ok(())
}
