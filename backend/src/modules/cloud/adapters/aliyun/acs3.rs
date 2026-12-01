//! Alibaba Cloud ACS3 signatures for metadata requests with an empty body.
use std::collections::BTreeMap;
use std::time::Duration;

use chrono::Utc;
use hmac::{digest::KeyInit, Hmac, Mac};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::AliyunAdapter;
use crate::error::{AppError, AppResult};

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const ALGORITHM: &str = "ACS3-HMAC-SHA256";

fn canonical_query(query: &BTreeMap<String, String>) -> String {
    query
        .iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                AliyunAdapter::rfc3986_encode(key),
                AliyunAdapter::rfc3986_encode(value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn authorization(
    adapter: &AliyunAdapter,
    method: &Method,
    path: &str,
    query: &str,
    headers: &BTreeMap<&str, &str>,
) -> AppResult<String> {
    let signed = headers.keys().copied().collect::<Vec<_>>().join(";");
    let canonical_headers = headers
        .iter()
        .map(|(key, value)| format!("{key}:{}\n", value.trim()))
        .collect::<String>();
    let request =
        format!("{method}\n{path}\n{query}\n{canonical_headers}\n{signed}\n{EMPTY_SHA256}");
    let to_sign = format!(
        "{ALGORITHM}\n{}",
        hex::encode(Sha256::digest(request.as_bytes()))
    );
    let mut mac = Hmac::<Sha256>::new_from_slice(adapter.access_key_secret.as_bytes())
        .map_err(|_| AppError::Cloud("Invalid Aliyun signing key".into()))?;
    mac.update(to_sign.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());
    Ok(format!(
        "{ALGORITHM} Credential={},SignedHeaders={signed},Signature={signature}",
        adapter.access_key_id
    ))
}

// Only surface provider codes and request IDs. Diagnostic messages may include IAM
// principals, SQL statements or the signing material used in a failed request.
fn public_id(value: Option<&Value>) -> Option<&str> {
    value?.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 100
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
    })
}

fn validate_response(action: &str, status: StatusCode, body: Value) -> AppResult<Value> {
    let code = public_id(
        body.get("ErrorCode")
            .or_else(|| body.get("Code"))
            .or_else(|| body.get("code")),
    );
    let success = body
        .get("Success")
        .or_else(|| body.get("success"))
        .and_then(Value::as_bool);
    let provider_error = success == Some(false)
        || (success.is_none()
            && code.is_some_and(|s| !matches!(s, "Success" | "OK" | "200" | "0" | "success")));
    if !status.is_success() || provider_error {
        let inactive = body
            .get("message")
            .or_else(|| body.get("Message"))
            .and_then(Value::as_str)
            == Some("MaxComputeNotActivated");
        let code = if inactive {
            "MaxComputeNotActivated"
        } else {
            code.unwrap_or("Unknown")
        };
        let id =
            public_id(body.get("RequestId").or_else(|| body.get("requestId"))).unwrap_or("unknown");
        return Err(AppError::Cloud(format!(
            "{action}: HTTP {status}, code {code}, request {id}"
        )));
    }
    Ok(body)
}

impl AliyunAdapter {
    pub(super) async fn extended_call(
        &self,
        endpoint: &str,
        method: Method,
        path: &str,
        action: &str,
        version: &str,
        query: &BTreeMap<String, String>,
    ) -> AppResult<Value> {
        if !endpoint.ends_with(".aliyuncs.com")
            || !endpoint
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
        {
            return Err(AppError::Cloud(
                "Invalid Alibaba Cloud inventory endpoint".into(),
            ));
        }
        let query = canonical_query(query);
        let mut url = format!("https://{endpoint}{path}");
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query);
        }
        let timestamp = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let nonce = Uuid::new_v4().to_string();
        let mut headers = BTreeMap::from([
            ("host", endpoint),
            ("x-acs-action", action),
            ("x-acs-content-sha256", EMPTY_SHA256),
            ("x-acs-date", timestamp.as_str()),
            ("x-acs-signature-nonce", nonce.as_str()),
            ("x-acs-version", version),
        ]);
        if let Some(token) = self.security_token.as_deref() {
            headers.insert("x-acs-security-token", token);
        }
        let auth = authorization(self, &method, path, &query, &headers)?;
        let mut req = self
            .http
            .request(method, url)
            .timeout(Duration::from_secs(15))
            .header("Authorization", auth)
            .header("Accept", "application/json");
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let response = req
            .send()
            .await
            .map_err(|e| AppError::Cloud(format!("{action}: {}", e.without_url())))?;
        let status = response.status();
        let body = response.json::<Value>().await.map_err(|_| {
            AppError::Cloud(format!("{action}: HTTP {status}, invalid JSON response"))
        })?;
        validate_response(action, status, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches_published_acs3_signature() {
        let adapter = AliyunAdapter::from_credentials(
            &json!({"access_key_id":"YourAccessKeyId","access_key_secret":"YourAccessKeySecret"}),
            &json!({}),
        )
        .unwrap();
        let headers = BTreeMap::from([
            ("host", "ecs.cn-shanghai.aliyuncs.com"),
            ("x-acs-action", "RunInstances"),
            ("x-acs-content-sha256", EMPTY_SHA256),
            ("x-acs-date", "2023-10-26T10:22:32Z"),
            ("x-acs-signature-nonce", "3156853299f313e23d1673dc12e1703d"),
            ("x-acs-version", "2014-05-26"),
        ]);
        let query =
            "ImageId=win2019_1809_x64_dtc_zh-cn_40G_alibase_20230811.vhd&RegionId=cn-shanghai";
        let auth = authorization(&adapter, &Method::POST, "/", query, &headers).unwrap();
        assert!(auth.ends_with(
            "Signature=06563a9e1b43f5dfe96b81484da74bceab24a1d853912eee15083a6f0f3283c0"
        ));
    }

    #[test]
    fn failed_response_only_exposes_diagnostic_identifiers() {
        let response = json!({"Success":false,"ErrorCode":"NoPermission","RequestId":"req-42","Message":"private diagnostic"});
        let err = validate_response("ListClusters", StatusCode::OK, response)
            .unwrap_err()
            .to_string();
        assert!(err.contains("NoPermission") && err.contains("req-42"));
        assert!(!err.contains("private diagnostic"));
    }
}
