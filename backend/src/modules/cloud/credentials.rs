//! Credential shape validation + state helpers for cloud accounts.
//!
//! Mirrors the per-provider adapter contracts (adapters/aws.rs, aliyun.rs,
//! azure.rs, gcp.rs) so create/update fail fast with the same messages the
//! adapters use at test/sync time.

use serde_json::Value;

use crate::error::{AppError, AppResult};

/// True when `creds` is a non-empty JSON object — i.e. someone actually sent
/// credential material. `null`, `{}`, arrays and strings mean "no credentials".
pub fn credentials_have_content(creds: &Value) -> bool {
    matches!(creds, Value::Object(o) if !o.is_empty())
}

/// Validate the shape of a credentials value against the provider's adapter
/// contract. `null` / empty object → no-op (no credentials supplied).
/// Any other non-object value (e.g. a bare string like "__CLEAR__" outside
/// the update handler's sentinel arm) is rejected.
pub fn validate_credentials(provider: &str, creds: &Value) -> AppResult<()> {
    match creds {
        Value::Object(map) if map.is_empty() => Ok(()),
        Value::Object(map) => {
            let label = match provider {
                "aws" => "AWS",
                "alibaba" => "Alibaba",
                "azure" => "Azure",
                "gcp" => "GCP",
                _ => provider,
            };
            let required: &[&str] = match provider {
                "aws" => &["access_key_id", "secret_access_key"],
                "alibaba" => &["access_key_id", "access_key_secret"],
                "azure" => &["client_id", "client_secret", "tenant_id", "subscription_id"],
                "gcp" => &["access_token", "project_id"],
                _ => &[],
            };
            for key in required {
                match map.get(*key) {
                    Some(Value::String(s)) if !s.trim().is_empty() => {}
                    _ => {
                        return Err(AppError::Validation(format!(
                            "{label} credentials missing '{key}'"
                        )))
                    }
                }
            }
            Ok(())
        }
        Value::Null => Ok(()),
        _ => Err(AppError::Validation(
            "credentials must be a JSON object".into(),
        )),
    }
}

/// Derive the response flag `has_credentials` from the stored encrypted blob:
/// true when it decrypts to a non-empty JSON object. Decrypt failure (e.g. a
/// changed ENCRYPTION_KEY) reads as false rather than erroring.
pub fn encrypted_has_credentials(enc: &str, key: &[u8; 32]) -> bool {
    crate::crypto::decrypt(key, enc)
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .map(|v| credentials_have_content(&v))
        .unwrap_or(false)
}

/// A write-only credential can be identified without disclosing it to directory readers.
pub(crate) fn access_key_tail(provider: &str, creds: &Value) -> Option<String> {
    if provider != "alibaba" {
        return None;
    }
    let id = creds.get("access_key_id")?.as_str()?.trim();
    (id.len() > 4 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| id[id.len() - 4..].to_owned())
}

pub async fn backfill_summaries(db: &sqlx::PgPool, key_hex: &str) -> AppResult<()> {
    let key = crate::crypto::key_from_hex(key_hex)
        .ok_or_else(|| AppError::Validation("Invalid encryption key".into()))?;
    let mut last = uuid::Uuid::nil();
    loop {
        let rows:Vec<(uuid::Uuid,String,String)>=sqlx::query_as("SELECT id,provider::text,credentials_enc FROM cloud_accounts WHERE id>$1 AND deleted_at IS NULL AND credential_revision IS NULL ORDER BY id LIMIT 100")
            .bind(last).fetch_all(db).await?;
        if rows.is_empty() {
            break;
        }
        for (id, provider, enc) in rows {
            last = id;
            let creds = crate::crypto::decrypt(&key, &enc)
                .and_then(|plain| serde_json::from_slice::<Value>(&plain).ok());
            let status = match creds.as_ref() {
                Some(v) if credentials_have_content(v) => "configured",
                Some(_) => "empty",
                None => "unavailable",
            };
            let hint = creds.as_ref().and_then(|v| access_key_tail(&provider, v));
            sqlx::query("UPDATE cloud_accounts SET credential_status=$3,access_key_tail=$4,credential_revision=md5($2) WHERE id=$1 AND credentials_enc=$2 AND credential_revision IS NULL")
                .bind(id).bind(enc).bind(status).bind(hint).execute(db).await?;
        }
    }
    Ok(())
}
