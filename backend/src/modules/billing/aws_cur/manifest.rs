use crate::error::{AppError, AppResult};
use chrono::{DateTime, Datelike, Months, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
};

pub(super) fn invalid(msg: impl Into<String>) -> AppError {
    AppError::Cloud(format!("Incomplete AWS CUR: {}", msg.into()))
}

#[derive(Clone, Debug)]
pub(super) struct Object {
    pub key: String,
    pub etag: String,
    pub modified: DateTime<Utc>,
}

pub(super) trait Store {
    async fn list_manifests(&self, prefix: &str) -> AppResult<Vec<Object>>;
    async fn read(&self, key: &str, etag: Option<&str>) -> AppResult<(Object, tempfile::TempPath)>;
    async fn verify(&self, object: &Object) -> AppResult<()>;
}

pub(super) struct Bucket {
    pub client: aws_sdk_s3::Client,
    pub name: String,
}

impl Store for Bucket {
    async fn list_manifests(&self, prefix: &str) -> AppResult<Vec<Object>> {
        let mut found = Vec::new();
        let mut pages = self
            .client
            .list_objects_v2()
            .bucket(&self.name)
            .prefix(prefix)
            .into_paginator()
            .send();
        while let Some(page) = pages.next().await {
            for obj in page
                .map_err(|e| invalid(format!("S3 list: {e}")))?
                .contents()
            {
                let key = obj
                    .key()
                    .ok_or_else(|| invalid("S3 listing omitted a key"))?;
                if key.ends_with("-Manifest.json") {
                    found.push(Object {
                        key: key.into(),
                        etag: obj
                            .e_tag()
                            .ok_or_else(|| invalid("Manifest ETag unavailable"))?
                            .into(),
                        modified: Utc
                            .timestamp_opt(
                                obj.last_modified()
                                    .ok_or_else(|| invalid("Manifest timestamp unavailable"))?
                                    .secs(),
                                0,
                            )
                            .single()
                            .ok_or_else(|| invalid("Invalid manifest timestamp"))?,
                    });
                }
            }
        }
        Ok(found)
    }

    async fn read(&self, key: &str, etag: Option<&str>) -> AppResult<(Object, tempfile::TempPath)> {
        let object = self
            .client
            .get_object()
            .bucket(&self.name)
            .key(key)
            .set_if_match(etag.map(str::to_owned))
            .send()
            .await
            .map_err(|e| invalid(format!("Cannot read {key}: {e}")))?;
        let meta = Object {
            key: key.into(),
            etag: object
                .e_tag()
                .ok_or_else(|| invalid("Object ETag unavailable"))?
                .into(),
            modified: Utc
                .timestamp_opt(
                    object
                        .last_modified()
                        .ok_or_else(|| invalid("Object timestamp unavailable"))?
                        .secs(),
                    0,
                )
                .single()
                .ok_or_else(|| invalid("Invalid object timestamp"))?,
        };
        let (file, path) = tempfile::NamedTempFile::new()
            .map_err(|e| AppError::Internal(e.into()))?
            .into_parts();
        let mut file = tokio::fs::File::from_std(file);
        let expected_length = object.content_length();
        let n = tokio::io::copy(&mut object.body.into_async_read(), &mut file)
            .await
            .map_err(|e| AppError::Internal(e.into()))?;
        if expected_length.is_some_and(|length| length as u64 != n) {
            return Err(invalid(format!("Truncated S3 body: {key}")));
        }
        drop(file.into_std().await);
        Ok((meta, path))
    }
    async fn verify(&self, object: &Object) -> AppResult<()> {
        self.client
            .head_object()
            .bucket(&self.name)
            .key(&object.key)
            .if_match(&object.etag)
            .send()
            .await
            .map_err(|e| invalid(format!("Object changed during import: {}: {e}", object.key)))?;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    assembly_id: String,
    billing_period: Dates,
    report_keys: Vec<String>,
    bucket: String,
}
#[derive(Deserialize)]
struct Dates {
    start: String,
    end: String,
}

pub(super) fn timestamp(raw: &str) -> AppResult<DateTime<Utc>> {
    if let Ok(t) = DateTime::parse_from_rfc3339(raw) {
        return Ok(t.with_timezone(&Utc));
    }
    for format in ["%Y%m%dT%H%M%S%.fZ", "%Y-%m-%dT%H:%M:%S%.fZ"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(raw, format) {
            return Ok(t.and_utc());
        }
    }
    Err(invalid(format!("Invalid CUR timestamp {raw}")))
}

pub(super) struct Report {
    pub pointer: Object,
    pub assembly: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub manifest: Value,
    pub shards: Vec<(Object, tempfile::TempPath)>,
}

fn directory_month(directory: &str) -> Option<(&str, NaiveDate)> {
    let (parent, period) = directory.rsplit_once('/')?;
    if let Some((start, end)) = period.split_once('-') {
        let month = NaiveDate::parse_from_str(start, "%Y%m%d").ok()?;
        let last = NaiveDate::parse_from_str(end, "%Y%m%d").ok()?;
        let next = month.checked_add_months(Months::new(1))?;
        return (month.day() == 1 && (last == next || Some(last) == next.pred_opt()))
            .then_some((parent, month));
    }
    let m = period.strip_prefix("month=")?.parse().ok()?;
    let (root, year) = parent.rsplit_once('/')?;
    let y = year.strip_prefix("year=")?.parse().ok()?;
    Some((root, NaiveDate::from_ymd_opt(y, m, 1)?))
}

/// Read only current period pointers. The assembly copies are historical, even
/// when their assembly IDs sort after the current report.
pub(super) async fn download(
    store: &impl Store,
    bucket: &str,
    prefix: &str,
    report_name: Option<&str>,
    first: NaiveDate,
    last: NaiveDate,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> AppResult<Vec<Report>> {
    let first = first.with_day(1).unwrap_or(first);
    let mut selected = BTreeMap::new();
    let mut names = BTreeSet::new();
    for object in store.list_manifests(prefix).await? {
        let Some((directory, file)) = object.key.rsplit_once('/') else {
            continue;
        };
        let Some((root, start)) = directory_month(directory) else {
            continue;
        };
        if start < first || start > last {
            continue;
        }
        let name = file.trim_end_matches("-Manifest.json");
        if report_name.is_some_and(|expected| name != expected) {
            continue;
        }
        names.insert((root.to_owned(), name.to_owned()));
        if selected.insert(start, object).is_some() || names.len() > 1 {
            return Err(invalid("Multiple current reports in the S3 scope; select one CUR report_name or a narrower prefix"));
        }
    }
    let mut reports = Vec::new();
    let mut start = first;
    let mut count = 0;
    while start <= last {
        let end = start
            .checked_add_months(Months::new(1))
            .ok_or_else(|| invalid("Invalid CUR billing month"))?;
        let candidate = selected
            .remove(&start)
            .ok_or_else(|| invalid(format!("No current report manifest for {start}")))?;
        let (pointer, body) = store.read(&candidate.key, Some(&candidate.etag)).await?;
        let manifest: Value =
            serde_json::from_reader(File::open(&body).map_err(|e| AppError::Internal(e.into()))?)
                .map_err(|e| invalid(format!("{}: {e}", pointer.key)))?;
        let spec: Manifest = serde_json::from_value(manifest.clone())
            .map_err(|e| invalid(format!("{}: {e}", pointer.key)))?;
        if spec.bucket != bucket
            || spec.assembly_id.trim().is_empty()
            || spec.report_keys.is_empty()
            || timestamp(&spec.billing_period.start)?.naive_utc()
                != start.and_time(chrono::NaiveTime::MIN)
            || timestamp(&spec.billing_period.end)?.naive_utc()
                != end.and_time(chrono::NaiveTime::MIN)
        {
            return Err(invalid(format!(
                "Manifest identity or billing period mismatch: {}",
                pointer.key
            )));
        }
        let (directory, _) = pointer
            .key
            .rsplit_once('/')
            .ok_or_else(|| invalid("Invalid manifest location"))?;
        let mut seen = BTreeSet::new();
        let mut shards = Vec::new();
        for key in &spec.report_keys {
            let parent = key.rsplit_once('/').map(|(path, _)| path);
            if !(parent == Some(directory)
                || parent == Some(format!("{directory}/{}", spec.assembly_id).as_str()))
                || !(key.ends_with(".csv") || key.ends_with(".csv.gz") || key.ends_with(".csv.zip"))
                || !seen.insert(key)
            {
                return Err(invalid(format!(
                    "Duplicate, unsupported or out-of-period shard {key}"
                )));
            }
            if !progress(count, count + spec.report_keys.len() - shards.len()) {
                return Err(invalid("Import cancelled"));
            }
            let (meta, shard) = store.read(key, None).await?;
            if meta.modified > pointer.modified {
                return Err(invalid(format!("Shard newer than current manifest: {key}")));
            }
            shards.push((meta, shard));
            count += 1;
        }
        reports.push(Report {
            pointer,
            manifest,
            assembly: spec.assembly_id,
            start,
            end,
            shards,
        });
        start = end;
    }
    Ok(reports)
}
