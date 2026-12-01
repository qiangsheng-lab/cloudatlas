import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { Table } from '@cloudflare/kumo/components/table'
import { useQuery } from '@tanstack/react-query'
import { isAxiosError } from 'axios'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { billingDateRange } from '../../lib/billingDates'

interface Invoice {
  payer: string | null
  invoice: string | null
  currency: string
  billed_cost: string
  usage_cost: string
  line_count: number
}
interface MonthlyEvidence {
  report: { assembly_id: string; manifest_key: string; imported_at: string; shard_count: number; line_count: number; covered_through: string | null } | null
  period_attempt: { status: 'running' | 'incomplete' | 'published'; started_at: string; error_message: string | null } | null
  latest_account_import: { id: string; status: string; created_at: string } | null
  invoices: Invoice[]
}

interface InvoiceScope {
  scopeId: string
  workspace?: boolean
  accountId: string
  initialMonth?: string
  revision?: string
}

export function CurInvoices({ scopeId, workspace, accountId, initialMonth, revision }: InvoiceScope) {
  const { t } = useTranslation()
  const base = workspace ? `/workspaces/${scopeId}/expenses` : `/orgs/${scopeId}/expenses/explorer`
  const [month, setMonth] = useState(() => initialMonth ?? billingDateRange(null).endDate.slice(0, 7))
  const [open, setOpen] = useState(false)
  const validMonth = /^\d{4}-(0[1-9]|1[0-2])$/.test(month)
  const query = useQuery({
    queryKey: ['expenses-cur-invoices', base, accountId, month, revision],
    enabled: open && validMonth,
    retry: false,
    queryFn: async ({ signal }) => (await api.get<{ data: MonthlyEvidence }>(base + '/cur-invoices', {
      params: { month, cloud_account_id: accountId }, signal,
    })).data.data,
  })
  const evidence = query.data
  const report = evidence?.report
  const job = evidence?.latest_account_import
  const attempt = evidence?.period_attempt
  return <details className="panel p-4 mb-6" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary className="cursor-pointer panel-title">{t('curInvoices.title')}</summary>
    {open && <div className="mt-3 space-y-3">
      <div className="flex flex-wrap items-end gap-3">
        <Input type="month" label={t('curInvoices.month')} value={month} onChange={e => setMonth(e.target.value)} />
        <Button disabled={!validMonth || query.isFetching} onClick={() => void query.refetch()}>{t('showback.refresh')}</Button>
      </div>
      {validMonth && <ReportQueryState query={query} errorMessage={isAxiosError(query.error) && query.error.response?.status === 403 ? t('curInvoices.denied') : undefined}>
        {job && <p className="text-sm">{t('curInvoices.latestAttempt')} · {new Date(job.created_at).toLocaleString()} · {t('jobs.status.' + job.status)}</p>}
        {attempt && <div role="status" className={attempt.status === 'incomplete' ? 'text-warning' : 'text-secondary'}>
          {t('curInvoices.' + attempt.status)} · {new Date(attempt.started_at).toLocaleString()}
          {attempt.error_message && <p className="break-words text-sm">{attempt.error_message}</p>}
        </div>}
        {report ? <>
          <div className="text-sm space-y-1"><p>{t('curInvoices.lastComplete')} · {report.assembly_id} · {new Date(report.imported_at).toLocaleString()}</p>
            <p className="text-secondary">{t('curInvoices.coverage', { shards: report.shard_count, lines: report.line_count, date: report.covered_through || '—' })}</p>
            <code className="break-all">{report.manifest_key}</code>
          </div>
          {evidence?.invoices.length ? <div className="table-scroll" role="region" aria-label={t('curInvoices.title')} tabIndex={0}>
            <Table><Table.Header><Table.Row>{['payer','invoice','currency','billed','usage','rows'].map(k => <Table.Head key={k}>{t('curInvoices.' + k)}</Table.Head>)}</Table.Row></Table.Header>
              <Table.Body>{evidence.invoices.map(row => <Table.Row key={JSON.stringify([row.payer,row.invoice,row.currency])}>
                <Table.Cell>{row.payer || '—'}</Table.Cell><Table.Cell>{row.invoice || t('curInvoices.pendingId')}</Table.Cell>
                <Table.Cell>{row.currency}</Table.Cell><Table.Cell>{row.billed_cost}</Table.Cell><Table.Cell>{row.usage_cost}</Table.Cell><Table.Cell>{row.line_count}</Table.Cell>
              </Table.Row>)}</Table.Body>
            </Table>
          </div> : <p>{t('curInvoices.emptyReport')}</p>}
          <p className="text-sm text-secondary">{t('curInvoices.basis')}</p>
        </> : <p>{t('curInvoices.unavailable')}</p>}
      </ReportQueryState>}
    </div>}
  </details>
}
