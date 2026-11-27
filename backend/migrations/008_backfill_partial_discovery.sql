-- Keep job times, the original errors and all counters for audit and inbox reconciliation.
WITH corrected AS (
    UPDATE sync_jobs j SET status = 'partial'
    WHERE j.job_kind = 'discovery' AND j.status = 'failed' AND j.completed_at IS NOT NULL
      AND (j.resources_created > 0 OR j.resources_updated > 0)
      AND j.result @> '{"resources_failed":0}'::jsonb
      AND jsonb_typeof(j.result->'incomplete_sources') = 'array'
      AND j.result->'incomplete_sources'->>0 IS NOT NULL
      -- Older workers also put database errors from these stages into incomplete_sources
      -- without incrementing resources_failed. Keep ambiguous historical jobs as failed.
      AND NOT EXISTS (
          SELECT 1 FROM jsonb_array_elements_text(
              CASE WHEN jsonb_typeof(j.result->'incomplete_sources') = 'array'
                   THEN j.result->'incomplete_sources' ELSE '[]'::jsonb END
          ) AS s(source)
          WHERE source IN ('Kubernetes workloads', 'Kubernetes CI reconciliation')
             OR source LIKE 'ACK cluster inventory (%)' OR source LIKE 'ACK workloads (%)'
      )
    RETURNING j.id, j.organization_id, j.cloud_account_id, j.created_at, j.completed_at
)
UPDATE cloud_accounts a
SET last_sync_status = 'partial', last_sync_at = GREATEST(a.last_sync_at, j.completed_at)
FROM corrected j
WHERE a.id = j.cloud_account_id AND a.organization_id = j.organization_id
  AND a.last_sync_status = 'failed' AND a.deleted_at IS NULL
  AND NOT EXISTS (
      SELECT 1 FROM sync_jobs newer
      WHERE newer.cloud_account_id = a.id AND newer.job_kind = 'discovery'
        AND (newer.created_at, newer.id) > (j.created_at, j.id)
  );
