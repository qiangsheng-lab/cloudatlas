-- Preserve the original findings and dismissal evidence while withdrawing estimates
-- generated from fixed discount rates. Applied or verified history remains intact.
UPDATE recommendations
SET status='obsolete', updated_at=now(),
    details=details || '{"obsolete_reason":"unverified_commitment_rate"}'::jsonb
WHERE status IN ('active','dismissed') AND (
    (rec_type='reserved_instance' AND savings_percent=40 AND details ?& ARRAY['avg_daily_cost','days_active']
        AND description='Instance runs continuously — a 1-year Reserved Instance could save up to 40%')
 OR (rec_type='savings_plan_opportunity' AND savings_percent=35 AND details ?& ARRAY['avg_daily_cost','days_consistent']
        AND description='Instance runs consistently — a Compute Savings Plan could save up to 35%')
 OR (rec_type='instance_subscription' AND savings_percent=30 AND details->>'provider'='alibaba' AND details ? 'payment_type'
        AND description='Pay-as-you-go instance with steady usage — a subscription is ~30% cheaper')
);
