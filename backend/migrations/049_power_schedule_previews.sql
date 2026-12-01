-- Historical timestamps have no matching evidence; keep their outcome unknown.
ALTER TABLE power_schedule_triggers
    ADD COLUMN preview_status text,
    ADD COLUMN preview_matched bigint,
    ADD COLUMN preview_error text,
    ADD CONSTRAINT power_preview_outcome CHECK (
        (preview_status IS NULL AND preview_matched IS NULL AND preview_error IS NULL) OR
        (preview_status IS NOT NULL AND (
            (preview_status = 'matched' AND preview_matched IS NOT NULL AND preview_matched > 0 AND preview_error IS NULL) OR
            (preview_status = 'no_matches' AND preview_matched IS NOT NULL AND preview_matched = 0 AND preview_error IS NULL) OR
            (preview_status = 'failed' AND preview_matched IS NULL AND preview_error IS NOT NULL)
        ))
    );

-- Old timestamps were computed in UTC even for non-UTC schedules.
UPDATE power_schedule_triggers t SET next_run_at=NULL
FROM power_schedules s WHERE s.id=t.schedule_id AND s.timezone<>'UTC';
