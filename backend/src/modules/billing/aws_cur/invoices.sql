SELECT jsonb_build_object(
  'report', (SELECT jsonb_build_object(
      'assembly_id',r.assembly_id,'manifest_key',r.manifest_key,'imported_at',r.imported_at,
      'shard_count',r.shard_count,'line_count',r.line_count,'covered_through',r.covered_through)
    FROM aws_cur_reports r WHERE (r.cloud_account_id,r.organization_id)=(a.id,a.organization_id) AND r.period_start=$2),
  'period_attempt', (SELECT jsonb_build_object('job_id',i.job_id,'status',
      CASE WHEN i.status='running' AND j.status::text IN ('failed','cancelled','partial','succeeded') THEN 'incomplete' ELSE i.status END,
      'started_at',i.started_at,'finished_at',i.finished_at,'error_message',i.error_message)
    FROM aws_cur_import_attempts i LEFT JOIN sync_jobs j ON (j.id,j.organization_id,j.cloud_account_id)=(i.job_id,i.organization_id,i.cloud_account_id)
    WHERE (i.cloud_account_id,i.organization_id)=(a.id,a.organization_id) AND i.period_start=$2),
  'latest_account_import', (SELECT jsonb_build_object('id',j.id,'status',j.status,'created_at',j.created_at)
    FROM sync_jobs j WHERE (j.cloud_account_id,j.organization_id)=(a.id,a.organization_id) AND j.job_kind='billing_import'
    ORDER BY j.created_at DESC,j.id DESC LIMIT 1),
  'invoices', coalesce((SELECT jsonb_agg(jsonb_build_object(
       'payer',v.payer_account_id,'invoice',nullif(v.invoice_id,''),'currency',v.currency,
       'billed_cost',v.billed_cost::text,'usage_cost',v.usage_cost::text,'line_count',v.line_count)
       ORDER BY v.payer_account_id,v.invoice_id,v.currency)
    FROM aws_cur_invoice_totals v
    WHERE (v.cloud_account_id,v.organization_id)=(a.id,a.organization_id) AND v.period_start=$2),'[]'::jsonb))
FROM cloud_accounts a WHERE a.id=$1 AND a.provider='aws' AND a.organization_id=$3
