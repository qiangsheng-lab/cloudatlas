-- Keep every emitted notification and its read marker. Only the inbox projection
-- groups repeated scheduled discovery problems into one visible incident.
ALTER TABLE notifications
    ADD COLUMN sync_job_id UUID REFERENCES sync_jobs(id) ON DELETE SET NULL,
    ADD COLUMN sync_incident_key TEXT;
CREATE UNIQUE INDEX idx_notifications_sync_job ON notifications(sync_job_id)
    WHERE sync_job_id IS NOT NULL;
CREATE INDEX idx_notifications_incident ON notifications(organization_id, sync_incident_key, created_at)
    WHERE sync_incident_key IS NOT NULL;
CREATE INDEX idx_discovery_terminal_history ON sync_jobs(organization_id, cloud_account_id, completed_at DESC, id DESC)
    WHERE job_kind = 'discovery' AND status IN ('succeeded','partial','failed');

-- A provider request identifier changes on every scan. Keep the API, region,
-- status and provider error code, and ignore source ordering and duplicate diagnostics.
CREATE FUNCTION sync_inbox_problem(j sync_jobs) RETURNS TEXT
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN j.status IN ('partial','failed') THEN
        md5(jsonb_build_array(j.status, j.result->>'resources_failed',
            CASE WHEN jsonb_typeof(j.result->'incomplete_sources') = 'array'
                   AND j.result->'incomplete_sources' <> '[]'::jsonb THEN
                (SELECT jsonb_agg(DISTINCT reason ORDER BY reason) FROM (
                    SELECT regexp_replace(source, ', request [[:alnum:]_.:-]+$', '', 'i') AS reason
                    FROM jsonb_array_elements_text(j.result->'incomplete_sources') source
                ) normalized)
            ELSE to_jsonb(regexp_replace(coalesce(j.error_message,''), ', request [[:alnum:]_.:-]+$', '', 'i')) END)::text)
    END
$$;

-- Only attach legacy rows when the original emitter's title, body, account,
-- organization, time and one-to-one correspondence all agree.
WITH candidates AS (
    SELECT n.id AS notification_id, j.id AS job_id,
           count(*) OVER (PARTITION BY n.id) AS job_matches,
           count(*) OVER (PARTITION BY j.id) AS notification_matches
    FROM notifications n
    JOIN sync_jobs j ON j.organization_id = n.organization_id AND j.job_kind = 'discovery'
      AND j.status IN ('partial','failed')
      AND j.completed_at BETWEEN n.created_at - INTERVAL '1 minute' AND n.created_at
    JOIN cloud_accounts a ON a.id = j.cloud_account_id AND a.organization_id = j.organization_id
    WHERE n.user_id IS NULL AND n.kind = 'sync' AND n.title = '资源同步失败'
      AND n.body = a.name || ': ' || left(coalesce(j.error_message,'unknown error'),200)
            || CASE WHEN char_length(coalesce(j.error_message,'')) > 200 THEN '…' ELSE '' END
)
UPDATE notifications n SET sync_job_id = c.job_id
FROM candidates c WHERE n.id = c.notification_id AND c.job_matches = 1 AND c.notification_matches = 1;

UPDATE notifications n SET title='资源同步部分完成',
    body=format('%s: 已保存 %s 项资源（新增 %s，更新 %s），%s 个采集范围未完成。详见云账号同步记录。',
        a.name, j.resources_created+j.resources_updated, j.resources_created, j.resources_updated,
        jsonb_array_length(j.result->'incomplete_sources'))
FROM sync_jobs j JOIN cloud_accounts a ON a.id=j.cloud_account_id
WHERE n.sync_job_id=j.id AND j.status='partial';

-- Compute historical transitions in one pass, including quiet scheduler
-- successes and manual runs. A recurrence after recovery starts a new incident.
WITH history AS (
    SELECT j.id,j.organization_id,j.cloud_account_id,j.completed_at,j.triggered_by,sync_inbox_problem(j) problem
    FROM sync_jobs j WHERE j.job_kind='discovery' AND j.completed_at IS NOT NULL
        AND j.status IN ('succeeded','partial','failed')
), transitions AS (
    SELECT h.*,lag(id) OVER timeline AS previous_id,lag(problem) OVER timeline AS previous_problem
    FROM history h WINDOW timeline AS (PARTITION BY organization_id,cloud_account_id ORDER BY completed_at,id)
), numbered AS (
    SELECT t.*,count(*) FILTER (WHERE problem IS DISTINCT FROM previous_problem)
        OVER (PARTITION BY organization_id,cloud_account_id ORDER BY completed_at,id) AS episode
    FROM transitions t
), episodes AS (
    SELECT id,cloud_account_id,problem,triggered_by,first_value(previous_id) OVER
        (PARTITION BY organization_id,cloud_account_id,episode ORDER BY completed_at,id) AS boundary
    FROM numbered
)
UPDATE notifications n SET sync_incident_key=concat_ws(':',e.cloud_account_id,e.problem,e.boundary)
FROM episodes e WHERE n.sync_job_id=e.id AND e.triggered_by='scheduler' AND e.problem IS NOT NULL;

CREATE FUNCTION sync_inbox_incident(j sync_jobs) RETURNS TEXT
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN j.job_kind='discovery' AND j.triggered_by='scheduler'
           AND j.status IN ('partial','failed') THEN (
        WITH current_problem AS (SELECT sync_inbox_problem(j) AS key),
        boundary AS (
            SELECT prev.id,n.sync_incident_key,sync_inbox_problem(prev) AS problem
            FROM sync_jobs prev LEFT JOIN notifications n ON n.sync_job_id=prev.id
            CROSS JOIN current_problem cp
            WHERE prev.organization_id=j.organization_id AND prev.cloud_account_id=j.cloud_account_id
              AND prev.job_kind='discovery' AND prev.status IN ('succeeded','partial','failed')
              AND (prev.completed_at,prev.id)<(j.completed_at,j.id)
              AND (n.sync_incident_key IS NOT NULL OR sync_inbox_problem(prev) IS DISTINCT FROM cp.key)
            ORDER BY prev.completed_at DESC,prev.id DESC LIMIT 1
        )
        SELECT CASE WHEN b.problem=cp.key AND b.sync_incident_key IS NOT NULL THEN b.sync_incident_key
                    ELSE concat_ws(':',j.cloud_account_id,cp.key,b.id) END
        FROM current_problem cp LEFT JOIN boundary b ON true
    ) END
$$;

CREATE VIEW notification_inbox AS
SELECT DISTINCT ON (n.organization_id,n.user_id,coalesce(n.sync_incident_key,n.id::text))
    n.organization_id,n.user_id,n.id,n.kind,n.title,n.body,j.status::text AS job_status,
    max(n.read_at) OVER episode AS read_at,min(n.created_at) OVER episode AS created_at,
    n.created_at AS last_seen_at,count(*) OVER episode AS occurrences
FROM notifications n LEFT JOIN sync_jobs j ON j.id=n.sync_job_id
WINDOW episode AS (PARTITION BY n.organization_id,n.user_id,coalesce(n.sync_incident_key,n.id::text))
ORDER BY n.organization_id,n.user_id,coalesce(n.sync_incident_key,n.id::text),n.created_at DESC,n.id DESC;
