import { retainQueryData } from '../lib/retainQueryData'
import { UpdatingResults } from '../components/shared/UpdatingResults'
import { Table } from '@cloudflare/kumo/components/table'
import { SelectField } from '../components/shared/SelectField'
import { chartPalette, chartAxis, chartTooltipStyle } from '../lib/chartTheme'
import { fmtMoney } from '../lib/format'
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  BarChart, Bar, XAxis, YAxis, Tooltip, ResponsiveContainer, Cell,
} from 'recharts'
import api, { paginatedGet } from '../lib/api'
import { usePagination } from '../lib/hooks/usePagination'
import PaginationBar from '../components/PaginationBar'
import { ReportQueryState } from '../components/shared/ReportQueryState'
import { useOrgStore } from '../store/orgStore'
import { useTranslation } from 'react-i18next'
import { providerLabel } from '../lib/providers'
import { useFinancialContext } from '../features/workspace/financialAccounts'
import type { Paginated } from '../types'

type MetricsStatus = 'available' | 'empty' | 'forbidden' | 'unauthorized' | 'not_found' | 'unavailable'
interface Cluster {
  id: string; name: string; account_name?: string | null; region?: string; provider?: string
  node_count?: number; namespaces: string[]; pod_metrics_status?: MetricsStatus | null; pod_metrics_checked_at?: string | null
}
const metricsMessages: Partial<Record<MetricsStatus, string>> = {
  forbidden: 'k8sRightsizing.metricsForbidden',
  unauthorized: 'k8sRightsizing.metricsUnauthorized',
  not_found: 'k8sRightsizing.metricsNotFound',
  unavailable: 'k8sRightsizing.metricsUnavailable',
  empty: 'k8sRightsizing.metricsEmpty',
}
interface Workload {
  id: string
  cluster_id: string
  cluster_name: string
  namespace: string
  workload_name: string
  workload_type: string
  cpu_request_m?: number
  mem_request_mi?: number
  cpu_p95_m?: number
  mem_p95_mi?: number
  cpu_rec_m?: number
  mem_rec_mi?: number
  currency?: string
  currency_unavailable?: boolean
  potential_savings?: number | null
  observation_days: number
}

interface CurrencyTotal {
  currency: string
  total_cost: number | null
  total_savings: number | null
  missing_rate_count: number
}

interface Summary {
  cluster_count: number
  workload_count: number
  evaluated_workload_count?: number
  currency_totals?: CurrencyTotal[]
  cluster_totals: Record<string, {
    currency?: string
    workload_count: number
    evaluated_workload_count?: number
    total_savings: number | null
    missing_rate_count?: number
  }>
  top_namespaces: { currency: string; namespace: string; cluster_id: string; potential_savings: number }[]
}

async function loadClusters(base: string, signal: AbortSignal) {
  const path = base + '/clusters'
  const { data: first } = await api.get<Paginated<Cluster>>(path, { signal })
  const clusters = [...first.data]
  for (let page = 2; page <= first.meta.total_pages; page++) {
    const { data } = await api.get<Paginated<Cluster>>(path, {
      params: { page, per_page: first.meta.per_page }, signal,
    })
    clusters.push(...data.data)
  }
  return clusters.sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id))
}

function pct(rec?: number, req?: number) {
  if (!rec || !req || req === 0) return null
  const p = Math.round((1 - rec / req) * 100)
  return p > 0 ? `-${p}%` : `+${Math.abs(p)}%`
}

const COLORS = chartPalette

function RequestedSize({ request, recommended, unit, pending }: { request?: number; recommended?: number; unit: string; pending: string }) {
  if (request == null && recommended == null) return <>—</>
  return <span className="text-xs">
    {request == null ? '—' : request + unit}<span className="text-muted"> → </span>
    {recommended == null ? <span className="text-muted">{pending}</span> : <span className="text-success">{recommended}{unit} {pct(recommended, request)}</span>}
  </span>
}

function EstimateAmount({ amount, currency, missingRate, empty = '—' }: {
  amount?: number | null
  currency?: string
  missingRate?: boolean
  empty?: string
}) {
  const { t } = useTranslation()
  if (missingRate && currency) return <span className="text-secondary">{t('k8sRightsizing.currencyUnavailable', { currency })}</span>
  if (amount == null) return <span className="text-muted">{empty}</span>
  if (!currency) return <span className="text-muted">{t('k8sRightsizing.currencyAmountsUnavailable')}</span>
  return <>{fmtMoney(amount, currency)} <small className="font-normal text-muted">{currency}</small></>
}

function CurrencySavings({ total }: { total: CurrencyTotal }) {
  const { t } = useTranslation()
  const { currency, total_cost: cost, total_savings: savings, missing_rate_count: missing } = total
  return (
    <div className="col-span-2 rounded-xl border border-strong bg-surface p-5">
      <h3 className="text-xs font-medium text-secondary">
        {t(missing > 0 && savings != null ? 'k8sRightsizing.convertedSavingsPerMo' : 'k8sRightsizing.potentialSavingsPerMo')} · {currency}
      </h3>
      <p className="mt-1 text-lg font-semibold">
        {savings != null ? fmtMoney(savings, currency)
          : missing > 0 ? t('k8sRightsizing.currencyUnavailable', { currency })
          : '—'}
      </p>
      {missing > 0 && <p className="mt-1 text-xs text-secondary">{t('k8sRightsizing.currencyMissingCount', { count: missing })}</p>}
      {cost != null && (
        <p className="mt-1 text-xs text-muted">
          {missing === 0 && cost > 0 && savings != null && (
            <span className="me-2 font-semibold text-accent">{t('k8sRightsizing.savingsOpportunity')} {Math.round(savings / cost * 100)}%</span>
          )}
          {t(missing > 0 ? 'k8sRightsizing.ofConvertedCostPerMo' : 'k8sRightsizing.ofTotalPerMo', { amount: fmtMoney(cost, currency) })}
        </p>
      )}
    </div>
  )
}

const K8S_COLUMN_KEYS: Record<string, string> = {
  Workload: 'k8sRightsizing.colWorkload',
  Namespace: 'k8sRightsizing.colNamespace',
  Cluster: 'k8sRightsizing.colCluster',
  'CPU Req→Rec': 'k8sRightsizing.colCpuReqRec',
  'Mem Req→Rec': 'k8sRightsizing.colMemReqRec',
  'Savings/mo': 'k8sRightsizing.colSavingsPerMo',
  'P95 CPU': 'k8sRightsizing.colP95Cpu',
  'P95 Mem': 'k8sRightsizing.colP95Mem',
}

export default function K8sRightsizing() {
  const orgId = useOrgStore(state => state.currentOrg?.id ?? '')
  const workspace = useFinancialContext()
  const base = workspace ? `/workspaces/${workspace.id}/k8s` : orgId ? `/orgs/${orgId}/k8s` : ''
  const revision = workspace?.visibilityRevision ?? ''
  return <WorkspaceRightsizing key={base + revision} base={base} revision={revision} />
}

function WorkspaceRightsizing({ base, revision }: { base: string; revision: string }) {
  const { t, i18n } = useTranslation()
  const [clusterChoice, setClusterChoice] = useState('')
  const [namespaceChoice, setNamespaceChoice] = useState('')
  const [view, setView] = useState<'table' | 'summary'>('summary')

  const clustersQuery = useQuery({
    queryKey: ['k8s-clusters', base, revision],
    queryFn: ({ signal }) => loadClusters(base, signal),
    enabled: !!base,
  })
  const clusterList = clustersQuery.data ?? []
  const cluster = clusterList.find(c => c.id === clusterChoice)
  const scopeClusters = cluster ? [cluster] : clusterList
  const namespaces = Array.from(new Set(scopeClusters.flatMap(c => c.namespaces))).sort()
  const namespace = namespaces.includes(namespaceChoice) ? namespaceChoice : ''
  const visibleClusters = scopeClusters.filter(c => !namespace || c.namespaces.includes(namespace))
  const filters = { cluster_id: cluster?.id, namespace: namespace || undefined, currency_mode: 'organization' }
  const summaryQuery = useQuery<Summary>({
    queryKey: ['k8s-summary', base, revision, cluster?.id, namespace],
    placeholderData: retainQueryData(['k8s-summary', base, revision, cluster?.id]),
    queryFn: ({ signal }) => api.get<Summary>(base + '/summary', { params: filters, signal }).then(r => r.data),
    enabled: !!base,
  })
  const workloads = usePagination<Workload>(
    ['k8s-workloads', base, revision, cluster?.id, namespace],
    (page, perPage, signal) => paginatedGet<Workload>(base + '/workloads', { ...filters, page, per_page: perPage }, signal),
    { retainWithin: ['k8s-workloads', base, revision, cluster?.id], enabled: !!base && view === 'table' },
  )
  const sum = summaryQuery.data
  const currencyTotals = sum?.currency_totals ?? []
  const estimatesAvailable = (sum?.evaluated_workload_count ?? 0) > 0
  const pending = t('k8sRightsizing.pendingEvaluation')
  const metricsIssue = cluster?.pod_metrics_status ? metricsMessages[cluster.pod_metrics_status] : undefined
  const reason = metricsIssue || (cluster && sum && sum.workload_count > 0 && !estimatesAvailable ? 'k8sRightsizing.waitingSamples' : undefined)

  const chartGroups = currencyTotals.map(({ currency }) => ({
    currency,
    namespaces: sum?.top_namespaces.filter(entry => entry.currency === currency) ?? [],
  })).filter(group => group.namespaces.length > 0)
  const hasConvertedAmounts = currencyTotals.some(total => total.total_savings != null)
  const missingRates = currencyTotals.some(total => total.missing_rate_count > 0)
  const chartEmptyMessage = !sum?.workload_count ? 'k8sRightsizing.noData'
    : !estimatesAvailable ? 'k8sRightsizing.waitingSamples'
    : !hasConvertedAmounts ? 'k8sRightsizing.noConvertedAmounts'
    : missingRates ? 'k8sRightsizing.noConvertedSavings' : 'k8sRightsizing.noSavings'

  return (
    <div className="space-y-6">
      <div className="page-heading">
        <h1 className="page-title">{t('k8sRightsizing.title')}</h1>
        <p className="text-sm text-secondary mt-1">{t('k8sRightsizing.subtitle')}</p>
      </div>

      <div className="filter-bar">
        <div className="grid w-full min-w-0 max-w-full gap-3 sm:w-[28rem] sm:grid-cols-2">
          <SelectField
            id="rightsizing-cluster"
            name="rightsizing-cluster"
            label={t('k8sRightsizing.colCluster')}
            value={cluster?.id ?? ''}
            disabled={!clusterList.length}
            onValueChange={id => {
              setClusterChoice(id)
              const next = clusterList.find(c => c.id === id)
              if (next && !next.namespaces.includes(namespace)) setNamespaceChoice('')
            }}
            items={[
              { value: "", label: t('k8sRightsizing.allClusters') },
              ...clusterList.map(c => ({ value: c.id, label: [c.name, c.account_name].filter(Boolean).join(' · ') })),
            ]}
          />
          <SelectField
            id="rightsizing-namespace"
            name="rightsizing-namespace"
            label={t('k8sRightsizing.colNamespace')}
            value={namespace}
            onValueChange={setNamespaceChoice}
            disabled={!namespaces.length}
            items={[
              { value: "", label: t('k8sRightsizing.allNamespaces') },
              ...namespaces.map(ns => ({ value: ns, label: ns })),
            ]}
          />
        </div>
        {(cluster || namespace) && (
          <button type="button" className="text-link min-h-9 self-end" onClick={() => {
            setClusterChoice('')
            setNamespaceChoice('')
          }}>{t('k8sRightsizing.resetFilters')}</button>
        )}
        <div className="segmented-control ml-auto self-end" role="group" aria-label={t('k8sRightsizing.viewMode')}>
          {(['summary', 'table'] as const).map(v => (
            <button type="button" key={v} onClick={() => setView(v)} className="segment" aria-pressed={view === v}>
              {v === 'summary' ? t('k8sRightsizing.viewSummary') : t('k8sRightsizing.viewTable')}
            </button>
          ))}
        </div>
      </div>
      {clustersQuery.isError && <ReportQueryState query={clustersQuery}>{null}</ReportQueryState>}
      {reason && (
        <p role="status" className="rounded-lg border border-edge bg-subtle p-3 text-sm text-secondary">
          {t(reason)} {cluster?.pod_metrics_checked_at && <small className="text-muted">{t('k8sRightsizing.checkedAt', {
            time: new Date(cluster.pod_metrics_checked_at).toLocaleString(i18n.language),
          })}</small>}
        </p>
      )}

      <ReportQueryState query={summaryQuery} showUpdates>
        {sum && (
          <div className="grid grid-cols-2 md:grid-cols-4 gap-4">
            <div className="bg-surface rounded-xl border border-strong p-5">
              <p className="text-xs text-secondary uppercase tracking-wider">{t('k8sRightsizing.clusters')}</p>
              <p className="text-2xl font-semibold text-primary mt-1">{sum.cluster_count}</p>
            </div>
            <div className="bg-surface rounded-xl border border-strong p-5">
              <p className="text-xs text-secondary uppercase tracking-wider">{t('k8sRightsizing.workloads')}</p>
              <p className="text-2xl font-semibold text-primary mt-1">{sum.workload_count}</p>
              {sum.evaluated_workload_count != null && <p className="text-xs text-muted">{t('k8sRightsizing.evaluated', { count: sum.evaluated_workload_count })}</p>}
            </div>
            {currencyTotals.map(total => <CurrencySavings key={total.currency} total={total} />)}
            {estimatesAvailable && !sum.currency_totals && (
              <p role="status" className="col-span-2 text-sm text-secondary">{t('k8sRightsizing.currencyAmountsUnavailable')}</p>
            )}
          </div>
        )}
      </ReportQueryState>

      {view === 'summary' && sum && !summaryQuery.isError && (
        <UpdatingResults updating={summaryQuery.isPlaceholderData}>
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
          {/* Top over-allocated namespaces */}
          <div className="bg-surface rounded-xl border border-strong p-5">
            <h3 className="text-sm font-semibold text-secondary mb-4">{t('k8sRightsizing.topNamespaces')}</h3>
            {chartGroups.length === 0 ? (
              <p className="py-10 text-center text-sm text-muted">{t(chartEmptyMessage)}</p>
            ) : chartGroups.map(({ currency, namespaces }) => (
              <figure key={currency}>
                <figcaption className="text-xs font-medium text-secondary">{t('k8sRightsizing.estimateCurrency', { currency })}</figcaption>
                <ResponsiveContainer width="100%" height={280}>
                  <BarChart data={namespaces} layout="vertical" margin={{ left: 8, right: 16 }}>
                    <XAxis {...chartAxis} type="number" tickFormatter={(amount: number) => fmtMoney(amount, currency)} tick={{ fill: 'rgb(var(--text-muted))', fontSize: 11 }} />
                    <YAxis {...chartAxis} type="category" dataKey="namespace" width={100}
                      tickFormatter={(name: string) => name.length > 16 ? name.slice(0, 16) + '…' : name}
                      tick={{ fill: 'rgb(var(--text-secondary))', fontSize: 11 }} />
                    <Tooltip
                      contentStyle={chartTooltipStyle}
                      formatter={(amount: number) => [fmtMoney(amount, currency), t('k8sRightsizing.potentialSavings')]}
                    />
                    <Bar isAnimationActive={false} maxBarSize={32} dataKey="potential_savings" radius={[0, 4, 4, 0]}>
                      {namespaces.map(({ cluster_id, namespace }, index) => (
                        <Cell key={cluster_id + '/' + namespace} fill={COLORS[index % COLORS.length]} />
                      ))}
                    </Bar>
                  </BarChart>
                </ResponsiveContainer>
              </figure>
            ))}
          </div>

          {/* Cluster cards */}
          <div className="space-y-3">
            <h3 className="text-sm font-semibold text-secondary">{t('k8sRightsizing.clusters')}</h3>
            {clustersQuery.isPending ? (
              <div className="skeleton h-20" />
            ) : visibleClusters.length === 0 && !clustersQuery.isError ? (
              <p className="text-muted text-sm">{t('k8sRightsizing.noClusters')}</p>
            ) : visibleClusters.map(c => {
              const totals = sum.cluster_totals[c.id]
              const issue = c.pod_metrics_status ? metricsMessages[c.pod_metrics_status] : undefined
              return (
              <div key={c.id} className="bg-subtle rounded-xl border border-strong p-4 flex items-center justify-between">
                <div>
                  <p className="font-medium text-primary">{c.name}</p>
                  <p className="text-xs text-secondary mt-0.5">{[c.account_name, t('k8sRightsizing.clusterMeta', { provider: providerLabel(c.provider, t), region: c.region ?? '?', nodes: c.node_count ?? 0 })].filter(Boolean).join(' · ')}</p>
                  <p className="text-xs text-muted">{t('k8sRightsizing.workloadsTracked', { count: totals?.workload_count ?? 0 })}
                    {totals?.evaluated_workload_count != null && ' · ' + t('k8sRightsizing.evaluated', { count: totals.evaluated_workload_count })}</p>
                  {!cluster && issue && <p className="text-xs text-secondary">{t(issue)}</p>}
                </div>
                <div className="shrink-0 text-right">
                  <p className="font-semibold text-sm"><EstimateAmount
                    amount={totals?.total_savings}
                    currency={totals?.currency}
                    missingRate={!!totals?.missing_rate_count}
                    empty={totals?.workload_count ? pending : '—'}
                  /></p>
                  <p className="text-xs text-muted">{t('k8sRightsizing.savingsOpportunityHint')}</p>
                </div>
              </div>
            )})}
          </div>
        </div>
        </UpdatingResults>
      )}

      {view === 'table' && (
        <ReportQueryState query={workloads.query}>
          <div className="bg-surface rounded-xl border border-strong overflow-x-auto">
            <UpdatingResults updating={workloads.query.isPlaceholderData}><div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
              <Table.Header variant="compact"><Table.Row className="border-b border-strong">
                {['Workload', 'Namespace', 'Cluster', 'CPU Req→Rec', 'Mem Req→Rec', 'Savings/mo', 'P95 CPU', 'P95 Mem'].map(h => (
                  <Table.Head key={h} className="px-4 py-3 text-left whitespace-nowrap">{t(K8S_COLUMN_KEYS[h])}</Table.Head>
                ))}
              </Table.Row></Table.Header>
              <Table.Body className="divide-y divide-edge">
                {workloads.rows.length === 0 ? (
                  <Table.Row><Table.Cell colSpan={8} className="px-4 py-10 text-center text-muted">{t('k8sRightsizing.noWorkloads')}</Table.Cell></Table.Row>
                ) : workloads.rows.map(w => (
                  <Table.Row key={w.id} className="hover:bg-subtle">
                    <Table.Cell className="px-4 py-3">
                      <p className="font-medium text-primary">{w.workload_name}</p>
                      <p className="text-xs text-muted">{w.workload_type}</p>
                    </Table.Cell>
                    <Table.Cell className="px-4 py-3 text-secondary font-mono text-xs">{w.namespace}</Table.Cell>
                    <Table.Cell className="px-4 py-3 text-secondary text-xs">{w.cluster_name}</Table.Cell>
                    <Table.Cell className="px-4 py-3">
                      <RequestedSize request={w.cpu_request_m} recommended={w.cpu_rec_m} unit="m" pending={pending} />
                    </Table.Cell>
                    <Table.Cell className="px-4 py-3">
                      <RequestedSize request={w.mem_request_mi} recommended={w.mem_rec_mi} unit="Mi" pending={pending} />
                    </Table.Cell>
                    <Table.Cell className="px-4 py-3">
                      <span className="text-success font-semibold">
                        <EstimateAmount amount={w.potential_savings} currency={w.currency} missingRate={w.currency_unavailable} />
                      </span>
                    </Table.Cell>
                    <Table.Cell className="px-4 py-3 text-secondary text-xs">{w.cpu_p95_m != null ? `${Math.round(w.cpu_p95_m)}m` : '—'}</Table.Cell>
                    <Table.Cell className="px-4 py-3 text-secondary text-xs">{w.mem_p95_mi != null ? `${Math.round(w.mem_p95_mi)}Mi` : '—'}</Table.Cell>
                  </Table.Row>
                ))}
              </Table.Body>
            </Table></div></UpdatingResults>
            {workloads.total > 0 && (
              <PaginationBar page={workloads.query.data?.meta.page ?? workloads.page} perPage={workloads.query.data?.meta.per_page ?? workloads.perPage} total={workloads.total}
                totalPages={workloads.totalPages} onPageChange={workloads.setPage} onPerPageChange={workloads.setPerPage} />
            )}
          </div>
        </ReportQueryState>
      )}
    </div>
  )
}
