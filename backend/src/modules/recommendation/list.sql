WITH filtered AS MATERIALIZED (
    SELECT n.id,n.organization_id,n.rec_type,n.status,n.title,n.description,n.current_monthly_cost,n.potential_savings,n.savings_percent,
           n.cloud_resource_id,s.account_id AS cloud_account_id,n.ci_id,n.details,n.dismissed_at,n.dismiss_reason,n.created_at,n.updated_at,
           r.id AS resource_uuid,r.name AS resource_name,r.resource_type,ca.name AS account_name,
           CASE
             WHEN n.rec_type::text IN ('abandoned_instance','abandoned_volume','abandoned_snapshot','abandoned_ip',
               'abandoned_lb','abandoned_s3_bucket','abandoned_image','abandoned_kinesis_stream','instance_for_shutdown',
               'instance_in_stopped_state','volumes_not_attached','idle_resource') THEN 'idle'
             WHEN n.rec_type::text IN ('rightsizing_instance','rightsizing_rds','rightsizing','instance_generation_upgrade') THEN 'rightsizing'
             WHEN n.rec_type::text IN ('s3_intelligent_tiering','old_snapshot','obsolete_snapshot_chain','snapshot_with_non_used_image') THEN 'storage'
             WHEN n.rec_type::text IN ('s3_public_bucket','insecure_security_group','inactive_iam_user','inactive_user',
               'inactive_console_user','security_group_unused','public_ip_unused') THEN 'security'
             WHEN n.rec_type::text IN ('reserved_instance','savings_plan','savings_plan_opportunity','commitment_opportunity',
               'instance_subscription','short_living_instance') THEN 'commitment'
             ELSE 'other'
           END AS category
    FROM recommendations n JOIN recommendation_subjects s ON s.recommendation_id=n.id
    LEFT JOIN resources r ON r.id=s.resource_id LEFT JOIN cloud_accounts ca ON (ca.organization_id,ca.id)=(n.organization_id,s.account_id)
    WHERE (($1::uuid IS NOT NULL AND n.organization_id=$1) OR ($1 IS NULL AND ca.id=ANY($2::uuid[])))
      AND ($3::text IS NULL OR n.status::text=$3) AND ($4::text IS NULL OR n.rec_type::text=$4)
      AND ($5::text IS NULL OR strpos(lower(concat_ws(' ',n.title,n.description,n.cloud_resource_id,r.name,r.service_name,r.resource_type::text,ca.name)),lower($5))>0)
      AND ($6::uuid IS NULL OR n.id=$6) AND ($9::text IS NULL OR r.resource_type::text=$9) AND ($10::uuid IS NULL OR s.resource_id=$10)
), totals AS (
    SELECT category,count(*) AS count,coalesce(sum(potential_savings),0) AS potential_savings,
           coalesce(sum(current_monthly_cost),0) AS current_monthly_cost,max(dismissed_at) AS latest_dismissed_at
    FROM filtered GROUP BY GROUPING SETS ((), (category))
), page AS (
    SELECT * FROM filtered WHERE $11::text='all' OR category=$11
    ORDER BY CASE WHEN status='dismissed' THEN dismissed_at END DESC NULLS LAST,
        CASE WHEN status<>'dismissed' THEN potential_savings END DESC NULLS LAST,updated_at DESC,id
    LIMIT $7 OFFSET $8
)
SELECT (SELECT jsonb_object_agg(coalesce(category,'all'),to_jsonb(totals)-'category') FROM totals),
       COALESCE(jsonb_agg(to_jsonb(page)-'category' ORDER BY CASE WHEN status='dismissed' THEN dismissed_at END DESC NULLS LAST,
       CASE WHEN status<>'dismissed' THEN potential_savings END DESC NULLS LAST,updated_at DESC,id),'[]') FROM page
