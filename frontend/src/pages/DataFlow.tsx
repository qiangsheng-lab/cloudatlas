import { Table } from '@cloudflare/kumo/components/table'
import { Button, LinkButton } from '@cloudflare/kumo/components/button'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import { providerLabel } from '../lib/providers'
import { Activity, ArrowUpRight, BookOpen, RefreshCw } from 'lucide-react'
import api from '../lib/api'
import { fmtMoney } from '../lib/format'
import { useOrgStore } from '../store/orgStore'
import DataFlowDiagram from '../components/DataFlowDiagram'
import type { DataFlowJob, DataFlowReport } from '../types'
import { useFinancialContext } from '../features/workspace/financialAccounts'

function JobState({ job, to }: { job: DataFlowJob | null; to: string }) {
  const { t, i18n } = useTranslation()
  const tones: Record<string, string> = { failed: 'text-danger', partial: 'text-warning', succeeded: 'text-success' }
  const tone = tones[job?.status ?? ''] ?? 'text-muted'
  return <div className="text-xs">
    <Link to={to} className={`font-medium hover:underline ${tone}`}>{job ? t(`jobs.status.${job.status}`) : t('flow.notRun')}</Link>
    {job && <p className="mt-1 text-muted">{new Date(job.completed_at ?? job.created_at).toLocaleString(i18n.language)}</p>}
    {job?.error_message && <details className="mt-1 max-w-xs">
      <summary className={`cursor-pointer ${tone}`}>{t('jobs.discoveryDetails')}</summary>
      <p className="break-words text-secondary">{job.error_message}</p>
    </details>}
  </div>
}

export default function DataFlow() {
  const { t, i18n } = useTranslation()
  const orgId = useOrgStore((state) => state.currentOrg?.id)
  const workspace = useFinancialContext()
  const scopeId = workspace?.id ?? orgId
  const { data, isPending, isError, isFetching, refetch } = useQuery<DataFlowReport>({
    queryKey: [workspace ? 'ws-data-flow' : 'data-flow', scopeId], enabled: !!scopeId,
    queryFn: async () => (await api.get<{ data: DataFlowReport }>(`/${workspace ? 'workspaces' : 'orgs'}/${scopeId}/data-flow`)).data.data,
    refetchInterval: 15000,
  })
  if (!scopeId) return <div className="empty-state panel">{t('showback.noOrg')}</div>
  const accounts = data?.accounts ?? []
  const totals = accounts.reduce((sum, account) => ({
    resources: sum.resources + account.resources, linked: sum.linked + account.linked_resources,
    unmatched: sum.unmatched + (account.unmatched_rows ?? 0),
    mismatched: sum.mismatched + (account.currency_mismatch_rows ?? 0),
    failed: sum.failed + Number(account.discovery_job?.status === 'failed') + Number(account.billing_job?.status === 'failed'),
  }), { resources: 0, linked: 0, unmatched: 0, mismatched: 0, failed: 0 })
  const gaps = new Map<string, number>()
  for (const a of accounts) {
    if (a.unallocated_cost === null) continue
    const currency = a.currency ?? data?.currency ?? 'USD'
    gaps.set(currency, (gaps.get(currency) ?? 0) + a.unallocated_cost)
  }
  const partial = accounts.some(a => a.total_cost === null)
  const currencyLabel = Array.from(gaps.keys()).join(' / ')
  const metrics = [
    { label: 'flow.coverage', value: totals.resources ? `${(100 * totals.linked / totals.resources).toFixed(1)}%` : '—', detail: t('flow.linkedCount', { linked: totals.linked, total: totals.resources }) },
    { label: 'flow.unmatched', value: gaps.size ? totals.unmatched.toLocaleString() : '—', detail: t(partial ? 'ws.visibleExpenses' : 'flow.unmatchedHint') },
    { label: 'flow.unallocated', value: Array.from(gaps, ([unit, value]) => fmtMoney(value, unit)).join(' / ') || '—', detail: t(partial ? 'ws.visibleExpenses' : 'flow.period') },
    { label: 'flow.failed', value: totals.failed.toString(), detail: t('flow.failedHint') },
  ]
  return <div className="space-y-6">
    <div className="page-header"><div><h1 className="page-title">{t('flow.title')}</h1><p className="page-description">{t('flow.subtitle')}</p></div><div className="flex flex-wrap gap-2">
      <LinkButton href="/help?article=data-flow" variant="secondary"><BookOpen size={16} />{t('help.title')}</LinkButton>
      <Button onClick={() => refetch()} disabled={isFetching}><RefreshCw size={16} />{t('showback.refresh')}</Button>
    </div></div>
    {isError && <div role="alert" className="rounded-xl border border-danger/25 bg-danger/10 p-4 text-sm text-danger">{t('flow.error')}</div>}
    {data && totals.mismatched > 0 && <div role="alert" className="rounded-xl border border-warning/25 bg-warning/10 p-4 text-sm text-warning">{t('flow.currencyWarning', { count: totals.mismatched, currency: currencyLabel })} <Link to="/help?article=finops" className="underline">{t('help.title')}</Link></div>}
    <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">{metrics.map((metric) => <section key={metric.label} className="panel p-5"><h2 className="text-sm text-secondary">{t(metric.label)}</h2>{isPending ? <div className="skeleton my-3 h-8 w-24" /> : <p className="my-2 text-2xl font-semibold text-primary">{data ? metric.value : '—'}</p>}<p className="text-xs leading-5 text-muted">{metric.detail}</p></section>)}</div>
    <section className="panel p-5"><div className="panel-heading"><div><h2 className="panel-title">{t('flow.pipeline')}</h2><p className="panel-caption">{t('flow.pipelineHint')}</p></div><Activity size={20} className="text-accent" aria-hidden="true" /></div><DataFlowDiagram /></section>
    <section className="panel overflow-hidden">
      <div className="panel-heading p-5"><div><h2 className="panel-title">{t('flow.accounts')}</h2><p className="panel-caption">{data ? t('flow.asOf', { time: new Date(data.as_of).toLocaleString(i18n.language) }) : t('flow.period')}</p></div><Link className="text-link text-sm" to="/cloud-accounts">{t('nav.cloudAccounts')} <ArrowUpRight size={14} className="inline" /></Link></div>
      {isPending ? <div className="space-y-3 p-5" role="status" aria-label={t('common.loading')}><div className="skeleton h-12" /><div className="skeleton h-12" /></div> : accounts.length === 0 && !isError ? <div className="empty-state"><p>{t('flow.empty')}</p><LinkButton href="/cloud-accounts" variant="primary" className="mt-4">{t('nav.cloudAccounts')}</LinkButton></div> : <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}>
        <Table className="min-w-[1080px] text-left">
          <Table.Header variant="compact"><Table.Row className="border-y border-edge bg-subtle text-xs text-muted">{['account', 'inventory', 'billing', 'costs', 'discovery', 'import'].map((key) => <th key={key} scope="col" className="px-5 py-3 font-medium">{t(`flow.column.${key}`)}</th>)}</Table.Row></Table.Header>
          <Table.Body>{accounts.map((account) => <Table.Row key={account.id} className="border-b border-edge last:border-0">
            <Table.Cell className="px-5 py-4 align-top"><p className="font-semibold text-primary">{account.name}</p><p className="mt-1 text-xs text-muted">{providerLabel(account.provider, t)}{!account.is_active && ` · ${t('flow.disabled')}`}</p></Table.Cell>
            <Table.Cell className="px-5 py-4 align-top"><Link to={workspace ? '/cmdb?cloud_account_id='+account.id : '/cmdb'} className="text-link">{t('flow.cisCount', { count: account.cis })}</Link><p className="mt-1 text-xs text-muted">{t('flow.linkedCount', { linked: account.linked_resources, total: account.resources })}</p></Table.Cell>
            <Table.Cell className="px-5 py-4 align-top"><p>{t('flow.rows', { raw: account.raw_rows, daily: account.expense_rows })}</p><p className="mt-1 text-xs text-muted">{t('flow.latestBill', { date: account.latest_expense_date ?? '—' })}</p></Table.Cell>
            <Table.Cell className="px-5 py-4 align-top">{account.total_cost === null ? <span className="text-muted">{t('ws.expenseAccessRequired')}</span> : <>
              <p className="font-medium text-primary">{fmtMoney(account.total_cost, account.currency ?? data?.currency)}</p>
              <p className={`mt-1 text-xs ${account.unmatched_rows ? 'text-warning' : 'text-muted'}`}>{t('flow.unmatchedCost', { cost: fmtMoney(account.unmatched_cost!, account.currency ?? data?.currency) })}</p>
              <p className="mt-1 text-xs text-muted">{t('flow.poolGap', { cost: fmtMoney(account.unallocated_cost!, account.currency ?? data?.currency) })}</p></>}
            </Table.Cell>
            <Table.Cell className="px-5 py-4 align-top"><JobState job={account.discovery_job} to="/cloud-accounts" /></Table.Cell>
            <Table.Cell className="px-5 py-4 align-top"><JobState job={account.billing_job} to={workspace ? '/billing-import?account='+account.id : '/billing-import'} /></Table.Cell>
          </Table.Row>)}</Table.Body>
        </Table>
      </div>}
      <p className="border-t border-edge px-5 py-4 text-xs leading-5 text-muted">{t('flow.scope')}</p>
    </section>
  </div>
}
