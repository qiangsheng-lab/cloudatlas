WITH filtered AS MATERIALIZED (
    SELECT * FROM ci_source_records
    WHERE organization_id = $1 AND (state = 'pending' OR decision IS NOT NULL)
      AND ($2 = 'all' OR ($2 = 'pending') = (state = 'pending'))
), page AS (
    SELECT * FROM filtered ORDER BY observed_at DESC,id LIMIT $3 OFFSET $4
)
SELECT (SELECT count(*) FROM filtered),
    coalesce(jsonb_agg(jsonb_build_object(
        'id',r.id, 'ci_type_id',r.ci_type_id, 'source',r.source, 'external_id',r.external_id,
        'name',r.observation->>'name', 'reason',r.reason, 'observation',r.observation,
        'status',CASE WHEN r.state='pending' THEN 'pending' ELSE 'resolved' END,
        'version',r.version, 'decision',r.decision, 'chosen_ci_id',r.ci_id,
        'decided_by',r.decided_by, 'decided_at',r.decided_at,'decision_reason',r.decision_reason,
        'decision_history',coalesce((
            SELECT jsonb_agg(jsonb_build_object('action',h.action,'ci_id',h.ci_id,'reason',h.reason,
                'actor',h.actor,'created_at',h.created_at,'review',h.observation->'review') ORDER BY h.id DESC)
            FROM ci_source_history h WHERE h.record_id=r.id AND h.action IN ('link','create','ignore')
        ),'[]'),
        'candidates',coalesce((
            SELECT jsonb_agg(jsonb_build_object('id',c.id,'name',c.name,'cloud_account_id',c.cloud_account_id,
                'cloud_resource_id',c.cloud_resource_id) ORDER BY c.id)
            FROM cis c WHERE c.id=ANY(r.candidates) AND c.organization_id=$1 AND c.deleted_at IS NULL
        ),'[]')
    ) ORDER BY r.observed_at DESC,r.id),'[]')
FROM page r
