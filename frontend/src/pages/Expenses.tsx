import { CommitmentReport, type CommitmentReportData } from '../features/expenses/CommitmentReport'
import { Input } from '@cloudflare/kumo/components/input'
import { PageTabs } from '../components/shared/PageTabs'
import { Table } from '@cloudflare/kumo/components/table'
import { Button } from '@cloudflare/kumo/components/button'
import { SelectField } from '../components/shared/SelectField'
import { useSearchParams } from 'react-router-dom'
import { UpdatingResults } from '../components/shared/UpdatingResults'
import { ExpensePeriodPicker, isValidExpensePeriod } from '../features/expenses/ExpensePeriodPicker'
import { retainQueryData } from '../lib/retainQueryData'
import { cloudServiceLabel } from '../lib/objectStorage'
import { NativeDialog } from '../components/shared/NativeDialog'
import { chartColors, chartPalette, chartAxis, chartGrid, chartTooltipStyle } from '../lib/chartTheme'
import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import api, { paginatedGet } from '../lib/api'
import { fmtMoney as formatMoney, fmtMoneyShort as formatMoneyShort, useOrgCurrency } from '../lib/format'
import { CurInvoices } from '../features/expenses/CurInvoices'
import { billingDateRange } from '../lib/billingDates'
import { usePagination } from '../lib/hooks/usePagination'
import PaginationBar from '../components/PaginationBar'
import {
  AreaChart,
  Area,
  BarChart,
  Bar,
  PieChart,
  Pie,
  Cell,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
  ResponsiveContainer,
  Legend,
  ComposedChart,
  Line,
  ReferenceLine,
} from 'recharts'
import { useOrgStore } from '../store/orgStore'
import { useTranslation } from 'react-i18next'
import type { Expense } from '../types'
import { reportingCurrency, useFinancialAccounts, useFinancialContext, type FinancialAccount } from '../features/workspace/financialAccounts'
import { ReportQueryState } from '../components/shared/ReportQueryState'

interface ExpenseFacets { services: string[]; regions: string[]; types: string[] }

type ExpenseFilters = {
  cloud_account_id?: string
  currency: string
  service_name?: string
  cloud_region?: string
  resource_type?: string
  q?: string
}

const DATE_RANGES = [
  { label: '7d', days: 7 },
  { label: '30d', days: 30 },
  { label: '90d', days: 90 },
  { label: 'MTD', days: null },
]

const ANALYSIS_TABS = [
  'Overview', 'By Service', 'By Region', 'By Cloud', 'By Pool',
  'Trend', 'Top Resources', 'Forecast', 'Anomalies', 'RI Coverage', 'By Tag',
]

const PIE_COLORS = chartPalette

interface AggItem { name: string; total_cost: number }
interface TrendPoint { date: string; cost: number }
interface TopResource {
  cloud_account_id?: string
  cloud_resource_id: string
  resource_name?: string
  resource_type: string
  total_cost: number
  pool_name?: string
}
interface AnomalyEntry {
  cloud_account_id?: string
  date: string
  cloud_resource_id: string
  resource_name?: string
  resource_type: string
  cost: number
  mean_cost: number
  z_score: number
  deviation_pct: number
}
interface TagKey { tag_key: string; total_cost: number; values: { tag_value: string; cost: number; pct: number }[] }
interface ResourceHistoryPoint { date: string; cost: number }

function aggregateByGranularity(points: Array<{ date: string; cost: number }>, granularity: 'daily' | 'weekly' | 'monthly') {
  const map = new Map<string, number>()
  for (const e of points) {
    const d = new Date(e.date)
    const year = d.getUTCFullYear()
    const month = String(d.getUTCMonth() + 1).padStart(2, '0')
    const day = String(d.getUTCDate()).padStart(2, '0')
    let key = `${year}-${month}-${day}`
    if (granularity === 'monthly') key = `${year}-${month}`
    else if (granularity === 'weekly') {
      const jan1 = new Date(Date.UTC(year, 0, 1))
      const week = Math.ceil((((d.getTime() - jan1.getTime()) / 86400000) + jan1.getUTCDay() + 1) / 7)
      key = `${year}-W${String(week).padStart(2, '0')}`
    }
    map.set(key, (map.get(key) ?? 0) + e.cost)
  }
  return Array.from(map.entries()).sort(([a], [b]) => a.localeCompare(b))
    .map(([date, cost]) => ({ date, cost: +cost.toFixed(2) }))
}

function normalizeAgg(item: Record<string, unknown>): AggItem {
  const name = String(item.name ?? item.service_name ?? item.region ?? item.account_name ?? item.pool_name ?? 'Unknown')
  const total = Number(item.total_cost ?? item.cost ?? 0)
  return { name, total_cost: Number.isFinite(total) ? total : 0 }
}

function previousPeriod(startDate: string, endDate: string) {
  const start = new Date(`${startDate}T00:00:00Z`)
  const end = new Date(`${endDate}T00:00:00Z`)
  const spanDays = Math.max(1, Math.round((end.getTime() - start.getTime()) / 86400000) + 1)
  const prevEnd = new Date(start.getTime() - 86400000)
  const prevStart = new Date(prevEnd.getTime() - (spanDays - 1) * 86400000)
  return {
    prevStartDate: prevStart.toISOString().slice(0, 10),
    prevEndDate: prevEnd.toISOString().slice(0, 10),
  }
}

const tooltipStyle = chartTooltipStyle
const axisTickStyle = { fill: 'rgb(var(--text-muted))', fontSize: 11 }

const META_FIELD_LABELS: Record<string, string> = {
  resource_type: 'expenses.fieldResourceType',
  cloud_region: 'expenses.fieldCloudRegion',
  service_name: 'expenses.fieldServiceName',
  pool_name: 'expenses.fieldPoolName',
}

const ANALYSIS_TAB_KEYS: Record<string, string> = {
  Overview: 'expenses.tabOverview',
  'By Service': 'expenses.tabByService',
  'By Region': 'expenses.tabByRegion',
  'By Cloud': 'expenses.tabByCloud',
  'By Pool': 'expenses.tabByPool',
  Trend: 'expenses.tabTrend',
  'Top Resources': 'expenses.tabTopResources',
  Forecast: 'expenses.tabForecast',
  Anomalies: 'expenses.tabAnomalies',
  'RI Coverage': 'commitments.title',
  'By Tag': 'expenses.tabByTag',
}

// ─── Resource Drill-Down Panel ─────────────────────────────────────────────────

function ResourceHistoryPanel({
  base, reportScope, accountId, currency, filters,
  resourceId,
  startDate,
  endDate,
  onClose,
}: {
  base: string; reportScope: readonly unknown[]; accountId?: string; currency: string; filters: ExpenseFilters
  resourceId: string
  startDate: string
  endDate: string
  onClose: () => void
}) {
  const { t } = useTranslation()
  const fmtMoney = (value: number) => formatMoney(value, currency)
  const fmtMoneyShort = (value: number) => formatMoneyShort(value, currency)
  const { data, isLoading, isError } = useQuery<{
    resource?: {
      resource_name?: string
      resource_type?: string
      cloud_region?: string
      service_name?: string
      pool_name?: string
      tags?: Record<string, string>
    }
    daily: ResourceHistoryPoint[]
    summary: { current_cost: number; prev_cost: number; delta_pct: number; period_days: number }
  }>({
    queryKey: [...reportScope, 'history', filters, accountId, resourceId, startDate, endDate],
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get(
        `${base}/resources/${encodeURIComponent(resourceId)}/history`,
        { signal, params: { ...filters, start_date: startDate, end_date: endDate, cloud_account_id: accountId } },
      )
      return res
    },
  })

  return (
    <NativeDialog className="justify-end" label={(data?.resource?.resource_name as string) ?? resourceId} onClose={onClose}>

      <div className="drawer-panel max-w-[500px]">
        <div className="flex items-center justify-between px-5 py-4 border-b border-edge">
          <div>
            <p className="text-sm font-semibold text-primary truncate max-w-[360px]">
              {(data?.resource?.resource_name as string) ?? resourceId}
            </p>
            <p className="text-xs text-muted mt-0.5 truncate max-w-[360px]">{resourceId}</p>
          </div>
          <Button variant="ghost" shape="square" onClick={onClose} aria-label={t('common.close')}>×</Button>
        </div>

        {isError ? <p role="alert">{t('expenses.loadFailed')}</p> : isLoading ? (
          <div className="flex-1 flex items-center justify-center text-muted text-sm">{t('common.loading')}</div>
        ) : !data ? (
          <div className="flex-1 flex items-center justify-center text-muted text-sm">{t('expenses.noData')}</div>
        ) : (
          <div className="flex-1 p-5 space-y-5">
            {/* Meta */}
            {data.resource && (
              <div className="grid grid-cols-2 gap-3 text-xs">
                {(['resource_type', 'cloud_region', 'service_name', 'pool_name'] as const).map((k) =>
                  data.resource![k] != null ? (
                    <div key={k}>
                      <p className="text-muted capitalize">{t(META_FIELD_LABELS[k])}</p>
                      <p className="text-primary font-medium">{k === 'service_name' ? cloudServiceLabel(data.resource![k]) : data.resource![k]}</p>
                    </div>
                  ) : null
                )}
              </div>
            )}

            {/* Period comparison */}
            <div className="grid grid-cols-2 gap-3">
              <div className="bg-surface rounded-lg p-3">
                <p className="text-xs text-muted">{t('expenses.currentPeriod')}</p>
                <p className="text-lg font-semibold text-primary">{fmtMoney(data.summary.current_cost)}</p>
              </div>
              <div className="bg-surface rounded-lg p-3">
                <p className="text-xs text-muted">{t('expenses.vsPrevious')}</p>
                <p className={`text-lg font-semibold ${data.summary.delta_pct > 0 ? 'text-danger' : data.summary.delta_pct < 0 ? 'text-success' : 'text-secondary'}`}>
                  {data.summary.delta_pct > 0 ? '↑' : data.summary.delta_pct < 0 ? '↓' : '•'} {Math.abs(data.summary.delta_pct).toFixed(1)}%
                </p>
              </div>
            </div>

            {/* Daily cost chart */}
            <div>
              <p className="text-xs text-secondary mb-2">{t('expenses.dailyCost')}</p>
              {data.daily.length === 0 ? (
                <div className="h-[140px] flex items-center justify-center text-muted text-sm">{t('expenses.noHistory')}</div>
              ) : (
                <ResponsiveContainer width="100%" height={140}>
                  <AreaChart data={data.daily}>
                    <defs>
                      <linearGradient id="rhGrad" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="5%" stopColor={chartColors.blue} stopOpacity={0.14} />
                        <stop offset="95%" stopColor={chartColors.blue} stopOpacity={0} />
                      </linearGradient>
                    </defs>
                    <XAxis {...chartAxis} dataKey="date" tick={{ fill: 'rgb(var(--text-muted))', fontSize: 10 }} tickFormatter={(v: string) => v.slice(5)} />
                    <YAxis {...chartAxis} width={76} tick={{ fill: 'rgb(var(--text-muted))', fontSize: 10 }} tickFormatter={(v: unknown) => fmtMoneyShort(v as number)} />
                    <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('expenses.chartCost')]} contentStyle={tooltipStyle} />
                    <Area isAnimationActive={false} type="linear" dataKey="cost" stroke={chartColors.blue} fill="url(#rhGrad)" strokeWidth={1.5} dot={false} />
                  </AreaChart>
                </ResponsiveContainer>
              )}
            </div>

            {/* Tags */}
            {data.resource?.tags && Object.keys(data.resource.tags).length > 0 && (
              <div>
                <p className="text-xs text-secondary mb-2">{t('cmdb.tags')}</p>
                <div className="flex flex-wrap gap-1.5">
                  {Object.entries(data.resource.tags).map(([k, v]) => (
                    <span key={k} className="px-2 py-0.5 rounded bg-subtle text-xs text-secondary">
                      {k}: {v}
                    </span>
                  ))}
                </div>
              </div>
            )}
          </div>
        )}
      </div>
    </NativeDialog>
  )
}

// ─── Main Component ────────────────────────────────────────────────────────────

export default function Expenses() {
  const orgId = useOrgStore(s => s.currentOrg?.id)
  const workspace = useFinancialContext()
  const directory = useFinancialAccounts(workspace?.id, orgId, workspace?.visibilityRevision)
  const { t } = useTranslation()
  if (!workspace && !orgId) return <p className="empty-state">{t('dashboard.selectWorkspace')}</p>
  return <ReportQueryState query={directory}>
    {workspace && !directory.data?.length ? <p className="empty-state">{t('ws.noExpenses')}</p> :
      <ExpenseExplorer key={workspace?.id ?? orgId} workspace={workspace?.id} visibilityRevision={workspace?.visibilityRevision} orgId={orgId} cloudAccounts={directory.data ?? []} />}
  </ReportQueryState>
}

function ExpenseExplorer({ workspace, visibilityRevision, orgId, cloudAccounts }: {
  workspace?: string; visibilityRevision?: string; orgId?: string; cloudAccounts: FinancialAccount[]
}) {
  const preferred = useOrgCurrency()
  const { t } = useTranslation()
  const scopeId = (workspace ?? orgId)!
  const base = workspace ? `/workspaces/${workspace}/expenses` : `/orgs/${orgId}/expenses/explorer`
  const [params, setParams] = useSearchParams()
  const pendingParams = useRef(params)
  const [activeTab, setActiveTab] = useState('Overview')
  const [billingMonth, setBillingMonth] = useState('')
  const [granularity, setGranularity] = useState<'daily' | 'weekly' | 'monthly'>('daily')
  const [selectedResource, setSelectedResource] = useState<{ id: string; account?: string } | null>(null)
  const [expandedTagKey, setExpandedTagKey] = useState<string | null>(null)
  const accountFilter = params.get('cloud_account_id') || ''
  const typeFilter = params.get('resource_type') || ''
  const regionFilter = params.get('cloud_region') || ''
  const serviceFilter = params.get('service_name') || ''
  const searchFilter = params.get('q')?.trim() || ''
  const [search, setSearch] = useState(searchFilter)

  useLayoutEffect(() => {
    pendingParams.current = params
    setSelectedResource(null)
  }, [params])
  useLayoutEffect(() => setSearch(searchFilter), [searchFilter])

  function update(changes: Record<string, string>) {
    const next = new URLSearchParams(pendingParams.current)
    for (const [name, value] of Object.entries(changes)) {
      if (value) next.set(name, value)
      else next.delete(name)
    }
    if (next.toString() === pendingParams.current.toString()) return
    pendingParams.current = next
    setParams(next, { preventScrollReset: true })
  }

  const monthSelected = activeTab === 'RI Coverage' && /^\d{4}-(0[1-9]|1[0-2])$/.test(billingMonth)
  const monthEnd = monthSelected ? new Date(billingMonth + '-01T00:00:00Z') : null
  if (monthEnd) monthEnd.setUTCMonth(monthEnd.getUTCMonth() + 1, 0)
  const inputStart = params.get('start_date') || ''
  const inputEnd = params.get('end_date') || ''
  const customRange = isValidExpensePeriod(inputStart, inputEnd)
  const rangeSlug = (params.get('range') || '30').replace(/^(\d+)d$/, '$1')
  const activeRange = DATE_RANGES.find(r => (r.days?.toString() ?? 'mtd') === rangeSlug) ?? DATE_RANGES[1]
  const { startDate, endDate } = monthEnd ? billingDateRange(null, monthEnd)
    : customRange ? { startDate: inputStart, endDate: inputEnd } : billingDateRange(activeRange.days)
  const { prevStartDate, prevEndDate } = previousPeriod(startDate, endDate)

  const { currency, currencies } = reportingCurrency(workspace ? cloudAccounts : [], accountFilter, params.get('currency') || '', preferred)
  const fmtMoney = (value: number, unit = currency) => formatMoney(value, unit)
  const fmtMoneyShort = (value: number) => formatMoneyShort(value, currency)
  const filterParams: ExpenseFilters = {
    currency,
    cloud_account_id: accountFilter || undefined,
    resource_type: typeFilter || undefined,
    cloud_region: regionFilter || undefined,
    service_name: serviceFilter || undefined,
    q: searchFilter || undefined,
  }
  const reportScope = ['expense-explorer', base, visibilityRevision, accountFilter, currency]
  const key = (part: string, ...args: unknown[]) => [...reportScope, part, filterParams, ...args]
  const lineScope = [...reportScope, 'lines']
  const facets = useQuery({
    queryKey: [...reportScope, 'facets', startDate, endDate],
    queryFn: async ({ signal }) => {
      const { data } = await api.get<{ data: ExpenseFacets }>(base + '/facets', {
        signal,
        params: { start_date: startDate, end_date: endDate, cloud_account_id: filterParams.cloud_account_id, currency },
      })
      return data.data
    },
  })
  // Line items — server-paginated; every filter is part of the query key so a
  // filter change resets to page 1 (see usePagination).
  const { query: expensesQuery, rows, page, perPage, totalPages, setPage, setPerPage } =
    usePagination<Expense>(
      key('lines', startDate, endDate),
      (p, pp, signal) =>
        paginatedGet<Expense>(base, {
          page: p,
          per_page: pp,
          start_date: startDate,
          end_date: endDate,
          ...filterParams,
        }, signal),
      { defaultPerPage: 50, enabled: !!scopeId && activeTab === 'Overview', retainWithin: lineScope },
    )
  const { isLoading, isError } = expensesQuery

  // Apply the same account and reporting currency to both comparison periods.
  const { data: currentSummary, isError: currentSummaryFailed, isPlaceholderData: currentSummaryStale } = useQuery<{ total_cost: number }>({
    queryKey: key('summary-current', startDate, endDate),
    placeholderData: retainQueryData([...reportScope, 'summary-current']),
    enabled: !!scopeId,
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: { total_cost: number } }>(
        `${base}/summary?start_date=${startDate}&end_date=${endDate}`, { signal, params: filterParams },
      )
      return res.data ?? { total_cost: 0 }
    },
  })

  const { data: serviceRows = [], isLoading: byServiceLoading, isError: serviceRowsFailed } = useQuery<AggItem[]>({
    queryKey: key('by-service', startDate, endDate),
    enabled: !!scopeId && activeTab === 'By Service',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: AggItem[] }>(
        `${base}/by-service?start_date=${startDate}&end_date=${endDate}`, { signal, params: filterParams },
      )
      return (res.data ?? []).map((row) => normalizeAgg(row as unknown as Record<string, unknown>))
    },
  })

  const byService = serviceRows.map(row => ({ ...row, name: cloudServiceLabel(row.name) }))

  const { data: byRegion = [], isLoading: byRegionLoading, isError: byRegionFailed } = useQuery<AggItem[]>({
    queryKey: key('by-region', startDate, endDate),
    enabled: !!scopeId && activeTab === 'By Region',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: AggItem[] }>(
        `${base}/by-region?start_date=${startDate}&end_date=${endDate}`, { signal, params: filterParams },
      )
      return (res.data ?? []).map((row) => normalizeAgg(row as unknown as Record<string, unknown>))
    },
  })

  const { data: byCloud = [], isLoading: byCloudLoading, isError: byCloudFailed } = useQuery<AggItem[]>({
    queryKey: key('by-cloud', startDate, endDate),
    enabled: !!scopeId && activeTab === 'By Cloud',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: AggItem[] }>(
        `${base}/by-cloud?start_date=${startDate}&end_date=${endDate}`, { signal, params: filterParams },
      )
      return (res.data ?? []).map((row) => normalizeAgg(row as unknown as Record<string, unknown>))
    },
  })

  const { data: byPool = [], isLoading: byPoolLoading, isError: byPoolFailed } = useQuery<AggItem[]>({
    queryKey: key('by-pool', startDate, endDate),
    enabled: !!scopeId && activeTab === 'By Pool',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: AggItem[] }>(
        `${base}/by-pool?start_date=${startDate}&end_date=${endDate}`, { signal, params: filterParams },
      )
      return (res.data ?? []).map((row) => normalizeAgg(row as unknown as Record<string, unknown>))
    },
  })

  const { data: previousSummary, isError: previousSummaryFailed, isPlaceholderData: previousSummaryStale } = useQuery<{ total_cost: number }>({
    queryKey: key('summary-previous', prevStartDate, prevEndDate),
    placeholderData: retainQueryData([...reportScope, 'summary-previous']),
    enabled: !!scopeId,
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: { total_cost: number } }>(
        `${base}/summary?start_date=${prevStartDate}&end_date=${prevEndDate}`, { signal, params: filterParams },
      )
      return res.data ?? { total_cost: 0 }
    },
  })

  // Daily trend (server aggregate) — feeds the Overview chart and the Trend
  // tab; the paged line-items list must never back a chart.
  const { data: trendData = [], isLoading: trendLoading, isError: trendDataFailed, isPlaceholderData: trendStale } = useQuery<TrendPoint[]>({
    queryKey: key('trend', startDate, endDate),
    placeholderData: retainQueryData([...reportScope, 'trend']),
    enabled: !!scopeId,
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: TrendPoint[] }>(
        `${base}/trend?start_date=${startDate}&end_date=${endDate}`, { signal, params: filterParams },
      )
      return res.data ?? []
    },
  })

  // ── Top Resources ──────────────────────────────────────────────────────────
  const { data: topResources = [], isLoading: topResourcesLoading, isError: topResourcesFailed } = useQuery<TopResource[]>({
    queryKey: key('top-resources', startDate, endDate),
    enabled: !!scopeId && activeTab === 'Top Resources',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: TopResource[] }>(
        `${base}/top-resources?start_date=${startDate}&end_date=${endDate}`, { signal, params: filterParams },
      )
      return res.data ?? []
    },
  })

  // ── Forecast ──────────────────────────────────────────────────────────────
  const { data: forecastData, isLoading: forecastLoading, isError: forecastDataFailed } = useQuery<{
    history: TrendPoint[]
    forecast: Array<{ date: string; predicted_cost: number; lower: number; upper: number }>
    summary: { projected_monthly: number; trend_direction: string; change_percent: number }
  }>({
    queryKey: key('forecast', startDate, endDate),
    enabled: !!scopeId && activeTab === 'Forecast',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get(`${base}/forecast?days=30`, { signal, params: { ...filterParams, start_date: startDate, end_date: endDate } })
      return res
    },
  })

  // ── Anomalies ─────────────────────────────────────────────────────────────
  const { data: anomaliesData, isLoading: anomaliesLoading, isError: anomaliesDataFailed } = useQuery<{ anomalies: AnomalyEntry[] }>({
    queryKey: key('anomalies', startDate, endDate),
    enabled: !!scopeId && activeTab === 'Anomalies',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get(`${base}/anomalies?days=14`, { signal, params: { ...filterParams, start_date: startDate, end_date: endDate } })
      return res
    },
  })

  // ── RI Coverage ───────────────────────────────────────────────────────────
  const { data: riData, isLoading: riLoading, isError: riDataFailed } = useQuery<{ data: CommitmentReportData | null }>({
    queryKey: key('coverage', startDate, endDate),
    enabled: !!scopeId && activeTab === 'RI Coverage',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get(workspace ? `${base}/ri-coverage` : `/orgs/${orgId}/ri-coverage`, {
        signal, params: { ...filterParams, basis: 'cur', start_date: startDate, end_date: endDate },
      })
      return res
    },
  })

  // ── By Tag ────────────────────────────────────────────────────────────────
  const { data: tagBreakdown = [], isLoading: tagLoading, isError: tagBreakdownFailed } = useQuery<TagKey[]>({
    queryKey: key('by-tag-breakdown', startDate, endDate),
    enabled: !!scopeId && activeTab === 'By Tag',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: TagKey[] }>(
        `${base}/by-tag-breakdown?start_date=${startDate}&end_date=${endDate}&limit=30`, { signal, params: filterParams },
      )
      return res.data ?? []
    },
  })

  const tabErrors: Record<string, boolean> = {
    Overview: false, 'By Service': serviceRowsFailed, 'By Region': byRegionFailed,
    'By Cloud': byCloudFailed, 'By Pool': byPoolFailed, Trend: trendDataFailed, 'Top Resources': topResourcesFailed,
    Forecast: forecastDataFailed, Anomalies: anomaliesDataFailed, 'RI Coverage': riDataFailed, 'By Tag': tagBreakdownFailed,
  }
  const reportFailed = currentSummaryFailed || previousSummaryFailed || tabErrors[activeTab]
  const chartData = aggregateByGranularity(trendData, granularity)
  function facetOptions(values: string[] | undefined, selected: string, label: (value: string) => string) {
    return [...new Set([...(values ?? []), ...(selected ? [selected] : [])])].map(value => ({ value, label: label(value) }))
  }
  const totalCost = currentSummary?.total_cost ?? 0
  const previousTotal = previousSummary?.total_cost ?? 0
  const delta = totalCost - previousTotal
  const deltaPct = previousTotal > 0 ? (delta / previousTotal) * 100 : 0
  const hasFilters = accountFilter || typeFilter || regionFilter || serviceFilter || searchFilter

  const exportCsv = useMutation({ mutationFn: async () => {
    const params = { ...filterParams, start_date: startDate, end_date: endDate }
    const response = await api.get(`${base}/export`, { responseType: 'blob', params })
    const blob = response.data as Blob
    const url = window.URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url; a.download = 'expenses.csv'; a.click()
    window.URL.revokeObjectURL(url)
  } })

  const clearFilters = () => update({ cloud_account_id: '', resource_type: '', cloud_region: '', service_name: '', q: '' })

  // Forecast chart: merge history + forecast
  const forecastChartData = useMemo(() => {
    if (!forecastData) return []
    const hist = forecastData.history.map((h) => ({ date: h.date, cost: h.cost, predicted_cost: null as number | null, lower: null as number | null, upper: null as number | null }))
    const fc = forecastData.forecast.map((f) => ({ date: f.date, cost: null as number | null, predicted_cost: f.predicted_cost, lower: f.lower, upper: f.upper }))
    return [...hist.slice(-30), ...fc]
  }, [forecastData])

  return (
    <div>
      {selectedResource && (
        <ResourceHistoryPanel
          base={base} reportScope={reportScope} accountId={selectedResource.account} currency={currency}
          filters={filterParams}
          resourceId={selectedResource.id}
          startDate={startDate}
          endDate={endDate}
          onClose={() => setSelectedResource(null)}
        />
      )}

      {/* Header */}
      <div className="page-header">
        <h1 className="page-title">{t('expenses.title')}</h1>
        <Button
          onClick={() => exportCsv.mutate()} disabled={exportCsv.isPending}
        >
          {t('expenses.exportCsv')}
        </Button>
      </div>

      {exportCsv.isError && <p role="alert" className="text-warning">{t('ws.expenseExportFailed')}</p>}
      {reportFailed && (
        <div role="alert" className="mb-4 p-3 rounded-lg bg-warning/10 border border-warning/25 text-warning text-sm">
          {t('expenses.loadFailed')}
        </div>
      )}

      <div className="mb-4 flex flex-wrap items-center gap-x-4 gap-y-2">
        <div className="segmented-control" role="group" aria-label={t('expenses.dateRange')}>
          {DATE_RANGES.map(r => (
            <button
              key={r.label}
              type="button"
              aria-pressed={!monthSelected && !customRange && activeRange === r}
              onClick={() => { setBillingMonth(''); update({ range: r.days?.toString() ?? 'mtd', start_date: '', end_date: '' }) }}
              className="segment min-w-11"
            >
              {r.label}
            </button>
          ))}
        </div>
        <ExpensePeriodPicker period={{ startDate, endDate }} onApply={period => {
          setBillingMonth('')
          update({ start_date: period.startDate, end_date: period.endDate, range: '' })
        }} />
        {activeTab === 'RI Coverage' && <Input type="month" label={t('curInvoices.month')} value={billingMonth} onChange={e => setBillingMonth(e.target.value)} />}
      </div>

      {!reportFailed && currentSummary && previousSummary && !currentSummaryStale && !previousSummaryStale && <div className="bg-surface border border-edge rounded-xl p-4 mb-5 flex items-center justify-between gap-3">
        <div>
          <p className="text-xs text-muted">{t('expenses.periodComparison')}</p>
          <p className="text-sm text-secondary">{t('expenses.previousPeriod')} <span className="text-primary font-semibold">{fmtMoney(previousTotal)}</span></p>
        </div>
        <div className="text-right">
          <p className={`text-sm font-semibold ${delta > 0 ? 'text-danger' : delta < 0 ? 'text-success' : 'text-secondary'}`}>
            {delta > 0 ? '↑' : delta < 0 ? '↓' : '•'} {fmtMoney(Math.abs(delta))}
          </p>
          <p className="text-xs text-muted">{t('expenses.vsPreviousPeriod', { pct: Math.abs(deltaPct).toFixed(1) })}</p>
        </div>
      </div>}

      {/* Filter bar */}
      <div className="filter-bar">
        {workspace && !accountFilter && currencies.length > 1 && <SelectField label={t('ws.reportingCurrency')} value={currency}
          onValueChange={value => update({ currency: value })} items={currencies.map(c => ({ value: c, label: c }))} />}
        <SelectField
          aria-label={t('expenses.allCloudAccounts')}
          value={accountFilter}
          onValueChange={value => update({ cloud_account_id: value, cloud_region: '' })}
          items={[
            { value: "", label: t('expenses.allCloudAccounts') },
            ...cloudAccounts.map((a) => ({ value: a.id, label: a.name })),
          ]}
        />
        <SelectField
          aria-label={t('expenses.allResourceTypes')}
          value={typeFilter}
          onValueChange={value => update({ resource_type: value })}
          items={[
            { value: "", label: t('expenses.allResourceTypes') },
            ...facetOptions(facets.data?.types, typeFilter, value => t(`resType.${value}`, { defaultValue: value })),
          ]}
        />
        <SelectField
          aria-label={t('expenses.allRegions')}
          value={regionFilter}
          onValueChange={value => update({ cloud_region: value })}
          items={[
            { value: "", label: t('expenses.allRegions') },
            ...facetOptions(facets.data?.regions, regionFilter, value => value),
          ]}
        />
        <SelectField
          aria-label={t('expenseView.service')}
          value={serviceFilter}
          onValueChange={value => update({ service_name: value })}
          items={[
            { value: '', label: t('expenseView.allServices') },
            ...facetOptions(facets.data?.services, serviceFilter, cloudServiceLabel),
          ]}
        />
        <form role="search" aria-label={t('expenseView.searchResource')} className="flex items-center gap-2"
          onSubmit={event => {
            event.preventDefault()
            update({ q: search.trim() })
          }}>
          <Input type="search" aria-label={t('expenseView.searchResource')} placeholder={t('expenseView.searchResource')}
            size="sm" value={search} onChange={event => setSearch(event.target.value)} />
          <Button type="submit" size="sm">{t('common.search')}</Button>
        </form>
        {hasFilters && (
          <Button variant="ghost" onClick={clearFilters}>{t('expenses.clearFilters')}</Button>
        )}
        <div className="ml-auto text-sm text-secondary">
          {t('expenses.total')} <span className="text-primary font-semibold">{currentSummary && !currentSummaryFailed && !currentSummaryStale ? fmtMoney(totalCost) : '—'}</span>
        </div>
      </div>

      {facets.isError && <p role="alert" className="mb-4 text-sm text-warning">
        {t('expenseView.facetError')}{' '}
        <Button size="sm" disabled={facets.isFetching} onClick={() => void facets.refetch()}>{t('dashboard.retry')}</Button>
      </p>}

      {/* Analysis tabs */}
      <PageTabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="mb-5"
        tabs={ANALYSIS_TABS.map(tab => ({ value: tab, label: t(ANALYSIS_TAB_KEYS[tab]) }))}
      />

      {/* ── Overview ─────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'Overview' && (
        <>
          {cloudAccounts.some(a => a.id === accountFilter && a.provider === 'aws') &&
            <CurInvoices key={scopeId + accountFilter} scopeId={scopeId} workspace={!!workspace} accountId={accountFilter} initialMonth={endDate.slice(0, 7)} revision={visibilityRevision} />}
          <UpdatingResults updating={trendStale}>
            <div className="bg-surface border border-edge rounded-xl p-5 mb-6">
              <div className="flex items-center justify-between mb-4">
                <h3 className="text-sm font-medium text-secondary">{t('expenses.costTrend')}</h3>
                <SelectField
                  value={granularity}
                  onValueChange={value => setGranularity(value as 'daily' | 'weekly' | 'monthly')}
                  aria-label={t('expenses.granularityDaily')}
                  items={[
                    { value: "daily", label: t('expenses.granularityDaily') },
                    { value: "weekly", label: t('expenses.granularityWeekly') },
                    { value: "monthly", label: t('expenses.granularityMonthly') },
                  ]}
                />
              </div>
              {trendDataFailed ? (
                <div role="alert" className="py-8 text-sm text-warning">{t('expenses.loadFailed')}</div>
              ) : chartData.length > 0 ? (
                <ResponsiveContainer width="100%" height={220}>
                  <AreaChart data={chartData}>
                    <defs>
                      <linearGradient id="costGradient" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="5%" stopColor={chartColors.blue} stopOpacity={0.14} />
                        <stop offset="95%" stopColor={chartColors.blue} stopOpacity={0} />
                      </linearGradient>
                    </defs>
                    <CartesianGrid {...chartGrid}  vertical={false} />
                    <XAxis {...chartAxis} dataKey="date" tick={axisTickStyle} />
                    <YAxis {...chartAxis} width={76} tick={axisTickStyle} tickFormatter={(v: unknown) => fmtMoneyShort(v as number)} />
                    <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('expenses.chartCost')]} contentStyle={tooltipStyle} labelStyle={{ color: 'rgb(var(--text-secondary))' }} />
                    <Area isAnimationActive={false} type="linear" dataKey="cost" stroke={chartColors.blue} fill="url(#costGradient)" strokeWidth={2} />
                  </AreaChart>
                </ResponsiveContainer>
              ) : (
                <div className="h-[220px] flex items-center justify-center text-muted text-sm">
                  {isLoading ? t('common.loading') : t('expenses.noDataAvailable')}
                </div>
              )}
            </div>
          </UpdatingResults>
          <div className="bg-surface border border-edge rounded-xl overflow-hidden">
            <UpdatingResults updating={expensesQuery.isPlaceholderData}>
              <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                <Table.Header variant="compact">
                  <Table.Row className="border-b border-edge text-secondary text-left">
                    <Table.Head className="px-4 py-3 font-medium">{t('expenses.colDate')}</Table.Head>
                    {workspace && !accountFilter && <Table.Head className="px-4 py-3 font-medium">{t('storage.account')}</Table.Head>}
                    <Table.Head className="px-4 py-3 font-medium">{t('expenses.colResource')}</Table.Head>
                    <Table.Head className="px-4 py-3 font-medium">{t('resources.metaService')}</Table.Head>
                    <Table.Head className="px-4 py-3 font-medium">{t('cmdb.region')}</Table.Head>
                    <Table.Head className="px-4 py-3 font-medium text-right">{t('expenses.colCost')}</Table.Head>
                  </Table.Row>
                </Table.Header>
                <Table.Body>
                  {isError ? (
                    <Table.Row><Table.Cell colSpan={workspace && !accountFilter ? 6 : 5} className="px-4 py-8 text-center text-warning">
                      <span role="alert">{t('expenses.loadFailed')}</span>{' '}
                      <Button size="sm" disabled={expensesQuery.isFetching} onClick={() => void expensesQuery.refetch()}>{t('dashboard.retry')}</Button>
                    </Table.Cell></Table.Row>
                  ) : isLoading ? (
                    <Table.Row><Table.Cell colSpan={workspace && !accountFilter ? 6 : 5} className="px-4 py-8 text-center text-muted">{t('common.loading')}</Table.Cell></Table.Row>
                  ) : rows.length === 0 ? (
                    <Table.Row><Table.Cell colSpan={workspace && !accountFilter ? 6 : 5} className="px-4 py-8 text-center text-muted">{t('expenses.noExpenses')}</Table.Cell></Table.Row>
                  ) : (
                    rows.map((e) => (
                      <Table.Row key={e.id} className="border-b border-edge hover:bg-subtle/50 transition-colors cursor-pointer"
                        onClick={() => setSelectedResource({ id: e.cloud_resource_id, account: e.cloud_account_id })}>
                        <Table.Cell className="px-4 py-3 text-secondary">{e.date}</Table.Cell>
                        {workspace && !accountFilter && <Table.Cell className="px-4 py-3 text-secondary">{e.account_name}</Table.Cell>}
                        <Table.Cell className="px-4 py-3 text-primary hover:text-accent"><button type="button" className="text-left">{e.resource_name ?? e.cloud_resource_id}</button></Table.Cell>
                        <Table.Cell className="px-4 py-3 text-secondary">
                          <button type="button" className="text-left hover:text-accent hover:underline"
                            aria-label={t('expenseView.useFilter', { value: cloudServiceLabel(e.service_name) })}
                            onClick={event => {
                              event.stopPropagation()
                              update({ service_name: e.service_name ?? 'Unknown' })
                            }}>{cloudServiceLabel(e.service_name)}</button>
                        </Table.Cell>
                        <Table.Cell className="px-4 py-3 text-secondary">
                          <button type="button" className="text-left hover:text-accent hover:underline"
                            aria-label={t('expenseView.useFilter', { value: e.cloud_region ?? 'global' })}
                            onClick={event => {
                              event.stopPropagation()
                              update({ cloud_region: e.cloud_region ?? 'global' })
                            }}>{e.cloud_region ?? 'global'}</button>
                        </Table.Cell>
                        <Table.Cell className="px-4 py-3 text-right font-mono text-success">{fmtMoney(e.cost, e.currency)}</Table.Cell>
                      </Table.Row>
                    ))
                  )}
                </Table.Body>
              </Table></div>
              {expensesQuery.data && !isError && <PaginationBar
                page={expensesQuery.data.meta.page ?? page}
                totalPages={totalPages}
                total={expensesQuery.data.meta.total}
                perPage={expensesQuery.data.meta.per_page ?? perPage}
                onPageChange={setPage}
                onPerPageChange={setPerPage}
              />}
            </UpdatingResults>
          </div>
        </>
      )}

      {/* ── By Service ───────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'By Service' && (
        <div className="bg-surface border border-edge rounded-xl p-5">
          <h3 className="text-sm font-medium text-secondary mb-4">{t('expenses.costByService')}</h3>
          {byServiceLoading ? (
            <div className="h-[300px] animate-pulse bg-subtle rounded-lg" />
          ) : byService.length === 0 ? (
            <div className="h-[300px] flex items-center justify-center text-muted text-sm">{t('expenses.noData')}</div>
          ) : (
            <div className="flex gap-6">
              <ResponsiveContainer width="50%" height={300}>
                <PieChart>
                  <Pie isAnimationActive={false} data={byService} dataKey="total_cost" nameKey="name" cx="50%" cy="50%" outerRadius={110}>
                    {byService.map((_e, i) => <Cell key={`c-${i}`} fill={PIE_COLORS[i % PIE_COLORS.length]} />)}
                  </Pie>
                  <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('expenses.chartCost')]} contentStyle={tooltipStyle} />
                  <Legend wrapperStyle={{ color: 'rgb(var(--text-muted))', fontSize: 12 }} />
                </PieChart>
              </ResponsiveContainer>
              <div className="flex-1 overflow-auto">
                <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                  <Table.Header variant="compact"><Table.Row className="text-secondary text-left border-b border-edge"><Table.Head className="pb-2">{t('resources.metaService')}</Table.Head><Table.Head className="pb-2 text-right">{t('expenses.colCost')}</Table.Head></Table.Row></Table.Header>
                  <Table.Body>
                    {byService.map((s, i) => (
                      <Table.Row key={s.name} className="border-b border-edge/50">
                        <Table.Cell className="py-2">
                          <span className="inline-flex items-center gap-2">
                            <span className="w-2 h-2 rounded-full" style={{ background: PIE_COLORS[i % PIE_COLORS.length] }} />
                            <span className="text-secondary">{s.name || t('status.unknown')}</span>
                          </span>
                        </Table.Cell>
                        <Table.Cell className="py-2 text-right text-success font-mono">{fmtMoney(s.total_cost)}</Table.Cell>
                      </Table.Row>
                    ))}
                  </Table.Body>
                </Table></div>
              </div>
            </div>
          )}
        </div>
      )}

      {/* ── By Region ────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'By Region' && (
        <div className="bg-surface border border-edge rounded-xl p-5">
          <h3 className="text-sm font-medium text-secondary mb-4">{t('expenses.costByRegion')}</h3>
          {byRegionLoading ? (
            <div className="h-[300px] animate-pulse bg-subtle rounded-lg" />
          ) : byRegion.length === 0 ? (
            <div className="h-[300px] flex items-center justify-center text-muted text-sm">{t('expenses.noData')}</div>
          ) : (
            <ResponsiveContainer width="100%" height={Math.max(300, byRegion.length * 45)}>
              <BarChart data={regionFilter ? byRegion.filter(r => r.name === regionFilter) : byRegion} layout="vertical">
                <CartesianGrid {...chartGrid} horizontal={false} />
                <XAxis {...chartAxis} type="number" tick={axisTickStyle} tickFormatter={(v: unknown) => fmtMoney(v as number)} />
                <YAxis {...chartAxis} type="category" dataKey="name" tick={axisTickStyle} width={130} />
                <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('expenses.chartCost')]} contentStyle={tooltipStyle} />
                <Bar isAnimationActive={false} maxBarSize={32} dataKey="total_cost" fill={chartColors.blue} radius={[0, 4, 4, 0]} />
              </BarChart>
            </ResponsiveContainer>
          )}
        </div>
      )}

      {/* ── By Cloud ─────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'By Cloud' && (
        <div className="bg-surface border border-edge rounded-xl p-5">
          <h3 className="text-sm font-medium text-secondary mb-4">{t('expenses.costByCloudAccount')}</h3>
          {byCloudLoading ? (
            <div className="h-[300px] animate-pulse bg-subtle rounded-lg" />
          ) : byCloud.length === 0 ? (
            <div className="h-[300px] flex items-center justify-center text-muted text-sm">{t('expenses.noData')}</div>
          ) : (
            <ResponsiveContainer width="100%" height={300}>
              <BarChart data={byCloud}>
                <CartesianGrid {...chartGrid}  vertical={false} />
                <XAxis {...chartAxis} dataKey="name" tick={axisTickStyle} />
                <YAxis {...chartAxis} width={76} tick={axisTickStyle} tickFormatter={(v: unknown) => fmtMoneyShort(v as number)} />
                <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('expenses.chartCost')]} contentStyle={tooltipStyle} />
                <Bar isAnimationActive={false} maxBarSize={32} dataKey="total_cost" fill={chartColors.purple} radius={[4, 4, 0, 0]} />
              </BarChart>
            </ResponsiveContainer>
          )}
        </div>
      )}

      {/* ── By Pool ──────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'By Pool' && (
        <div className="bg-surface border border-edge rounded-xl p-5">
          <h3 className="text-sm font-medium text-secondary mb-4">{t('expenses.costByPool')}</h3>
          {byPoolLoading ? (
            <div className="h-[300px] animate-pulse bg-subtle rounded-lg" />
          ) : byPool.length === 0 ? (
            <div className="h-[300px] flex items-center justify-center text-muted text-sm">{t('expenses.noData')}</div>
          ) : (
            <ResponsiveContainer width="100%" height={Math.max(300, byPool.length * 45)}>
              <BarChart data={byPool} layout="vertical">
                <CartesianGrid {...chartGrid} horizontal={false} />
                <XAxis {...chartAxis} type="number" tick={axisTickStyle} tickFormatter={(v: unknown) => fmtMoney(v as number)} />
                <YAxis {...chartAxis} type="category" dataKey="name" tick={axisTickStyle} width={140} />
                <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('expenses.chartCost')]} contentStyle={tooltipStyle} />
                <Bar isAnimationActive={false} maxBarSize={32} dataKey="total_cost" fill={chartColors.cyan} radius={[0, 4, 4, 0]} />
              </BarChart>
            </ResponsiveContainer>
          )}
        </div>
      )}

      {/* ── Trend ────────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'Trend' && (
        <div className="bg-surface border border-edge rounded-xl p-5">
          <div className="flex items-center justify-between mb-4">
            <h3 className="text-sm font-medium text-secondary">Cost Trend</h3>
            <SelectField
              value={granularity}
              onValueChange={value => setGranularity(value as 'daily' | 'weekly' | 'monthly')}
              aria-label={"Daily"}
              items={[
                { value: "daily", label: "Daily" },
                { value: "weekly", label: "Weekly" },
                { value: "monthly", label: "Monthly" },
              ]}
            />
          </div>
          {trendLoading ? (
            <div className="h-[300px] animate-pulse bg-subtle rounded-lg" />
          ) : trendData.length === 0 ? (
            <div className="h-[300px] flex items-center justify-center text-muted text-sm">{t('expenses.noTrendData')}</div>
          ) : (
            <ResponsiveContainer width="100%" height={300}>
              <AreaChart data={trendData}>
                <defs>
                  <linearGradient id="trendGrad" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="5%" stopColor={chartColors.blue} stopOpacity={0.14} />
                    <stop offset="95%" stopColor={chartColors.blue} stopOpacity={0} />
                  </linearGradient>
                </defs>
                <CartesianGrid {...chartGrid}  vertical={false} />
                <XAxis {...chartAxis} dataKey="date" tick={axisTickStyle} tickFormatter={(v: string) => v.slice(5)} />
                <YAxis {...chartAxis} width={76} tick={axisTickStyle} tickFormatter={(v: unknown) => fmtMoneyShort(v as number)} />
                <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('expenses.chartCost')]} contentStyle={tooltipStyle} />
                <Area isAnimationActive={false} type="linear" dataKey="cost" stroke={chartColors.blue} fill="url(#trendGrad)" strokeWidth={2} />
              </AreaChart>
            </ResponsiveContainer>
          )}
        </div>
      )}

      {/* ── Top Resources ────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'Top Resources' && (
        <div className="space-y-4">
          <div className="bg-surface border border-edge rounded-xl p-5">
            <h3 className="text-sm font-medium text-secondary mb-4">{t('expenses.topSpendingResources')}</h3>
            <p className="text-xs text-muted mb-3">{t('expenses.topResourcesHint')}</p>
            {topResourcesLoading ? (
              <div className="h-[300px] animate-pulse bg-subtle rounded-lg" />
            ) : topResources.length === 0 ? (
              <div className="h-[200px] flex items-center justify-center text-muted text-sm">No data</div>
            ) : (
              <>
                <ResponsiveContainer width="100%" height={260}>
                  <BarChart data={topResources.map((r) => ({ name: r.resource_name ?? r.cloud_resource_id.slice(-12), cost: r.total_cost, resource_id: r.cloud_resource_id, account: r.cloud_account_id }))}>
                    <CartesianGrid {...chartGrid}  vertical={false} />
                    <XAxis {...chartAxis} dataKey="name" tick={axisTickStyle} interval={0} angle={-25} textAnchor="end" height={55} />
                    <YAxis {...chartAxis} width={76} tick={axisTickStyle} tickFormatter={(v: unknown) => fmtMoneyShort(v as number)} />
                    <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), t('resources.colTotalCost')]} contentStyle={tooltipStyle} />
                    <Bar isAnimationActive={false} maxBarSize={32} dataKey="cost" fill={chartColors.orange} radius={[4, 4, 0, 0]}
                      onClick={(d) => setSelectedResource({ id: d.resource_id, account: d.account })}
                      style={{ cursor: 'pointer' }} />
                  </BarChart>
                </ResponsiveContainer>

                <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table className="mt-4">
                  <Table.Header variant="compact">
                    <Table.Row className="border-b border-edge text-secondary text-left">
                      <Table.Head className="px-3 py-2">{t('expenses.colResource')}</Table.Head>
                      <Table.Head className="px-3 py-2">{t('common.type')}</Table.Head>
                      <Table.Head className="px-3 py-2">{t('expenses.colPool')}</Table.Head>
                      <Table.Head className="px-3 py-2 text-right">{t('resources.colTotalCost')}</Table.Head>
                    </Table.Row>
                  </Table.Header>
                  <Table.Body>
                    {topResources.map((r) => (
                      <Table.Row key={JSON.stringify([r.cloud_account_id, r.cloud_resource_id])}
                        className="border-b border-edge/50 hover:bg-subtle/40 cursor-pointer transition-colors"
                        onClick={() => setSelectedResource({ id: r.cloud_resource_id, account: r.cloud_account_id })}>
                        <Table.Cell className="px-3 py-2.5 text-primary">
                          <div>{r.resource_name ?? '—'}</div>
                          <div className="text-xs text-muted font-mono truncate max-w-[200px]">{r.cloud_resource_id}</div>
                        </Table.Cell>
                        <Table.Cell className="px-3 py-2.5 text-secondary">{r.resource_type}</Table.Cell>
                        <Table.Cell className="px-3 py-2.5 text-secondary">{r.pool_name ?? <span className="text-muted italic">{t('resources.unassigned')}</span>}</Table.Cell>
                        <Table.Cell className="px-3 py-2.5 text-right font-mono text-warning">{fmtMoney(r.total_cost)}</Table.Cell>
                      </Table.Row>
                    ))}
                  </Table.Body>
                </Table></div>
              </>
            )}
          </div>
        </div>
      )}

      {/* ── Forecast ─────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'Forecast' && (
        <div className="space-y-4">
          {forecastLoading ? (
            <div className="h-[340px] animate-pulse bg-subtle rounded-xl" />
          ) : !forecastData ? (
            <div className="h-[200px] flex items-center justify-center text-muted text-sm">{t('expenses.noForecastData')}</div>
          ) : (
            <>
              {/* Summary cards */}
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                <div className="bg-surface border border-edge rounded-xl p-4">
                  <p className="text-xs text-muted">{t('expenses.projectedMonthly')}</p>
                  <p className="text-2xl font-semibold text-primary mt-1">{fmtMoney(forecastData.summary.projected_monthly)}</p>
                </div>
                <div className="bg-surface border border-edge rounded-xl p-4">
                  <p className="text-xs text-muted">{t('expenses.trendDirection')}</p>
                  <p className={`text-xl font-semibold mt-1 ${forecastData.summary.trend_direction === 'increasing' ? 'text-danger' : forecastData.summary.trend_direction === 'decreasing' ? 'text-success' : 'text-secondary'}`}>
                    {forecastData.summary.trend_direction === 'increasing' ? t('expenses.trendIncreasing') : forecastData.summary.trend_direction === 'decreasing' ? t('expenses.trendDecreasing') : t('expenses.trendStable')}
                  </p>
                </div>
                <div className="bg-surface border border-edge rounded-xl p-4">
                  <p className="text-xs text-muted">{t('expenses.changePct')}</p>
                  <p className={`text-2xl font-semibold mt-1 ${forecastData.summary.change_percent > 0 ? 'text-danger' : 'text-success'}`}>
                    {forecastData.summary.change_percent > 0 ? '+' : ''}{forecastData.summary.change_percent.toFixed(1)}%
                  </p>
                </div>
              </div>

              {/* Combined history + forecast chart */}
              <div className="bg-surface border border-edge rounded-xl p-5">
                <div className="flex items-center gap-4 mb-3">
                  <h3 className="text-sm font-medium text-secondary">{t('expenses.historyForecast')}</h3>
                  <div className="flex items-center gap-3 text-xs text-muted ml-auto">
                    <span className="flex items-center gap-1"><span className="w-6 h-0.5 bg-accent inline-block" />{t('expenses.chartActual')}</span>
                    <span className="flex items-center gap-1"><span className="w-6 h-0.5 bg-warning-solid inline-block border-dashed border-t-2 border-warning/25" />{t('expenses.chartForecast')}</span>
                  </div>
                </div>
                <ResponsiveContainer width="100%" height={300}>
                  <ComposedChart data={forecastChartData}>
                    <CartesianGrid {...chartGrid}  vertical={false} />
                    <XAxis {...chartAxis} dataKey="date" tick={axisTickStyle} tickFormatter={(v: string) => v.slice(5)} interval={Math.floor(forecastChartData.length / 10)} />
                    <YAxis {...chartAxis} width={76} tick={axisTickStyle} tickFormatter={(v: unknown) => fmtMoneyShort(v as number)} />
                    <Tooltip
                      formatter={(value: unknown, name: string) => [fmtMoney(value as number), name === 'cost' ? t('expenses.chartActual') : name === 'predicted_cost' ? t('expenses.chartForecast') : name]}
                      contentStyle={tooltipStyle}
                    />
                    <ReferenceLine x={forecastData.history[forecastData.history.length - 1]?.date} stroke="rgb(var(--text-muted))" strokeDasharray="4 2" label={{ value: t('expenses.today'), fill: 'rgb(var(--text-muted))', fontSize: 10 }} />
                    <Area isAnimationActive={false} type="linear" dataKey="cost" stroke={chartColors.blue} fill="rgb(var(--chart-1) / 0.12)" strokeWidth={2} dot={false} connectNulls />
                    <Line isAnimationActive={false} type="linear" dataKey="predicted_cost" stroke={chartColors.orange} strokeWidth={2} strokeDasharray="5 3" dot={false} connectNulls />
                    <Area isAnimationActive={false} type="linear" dataKey="upper" stroke="transparent" fill="rgb(var(--chart-2) / 0.06)" connectNulls />
                  </ComposedChart>
                </ResponsiveContainer>
              </div>

              {/* Forecast table */}
              <div className="bg-surface border border-edge rounded-xl overflow-hidden">
                <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                  <Table.Header variant="compact">
                    <Table.Row className="border-b border-edge text-secondary text-left">
                      <Table.Head className="px-4 py-3">{t('expenses.colDate')}</Table.Head>
                      <Table.Head className="px-4 py-3 text-right">{t('expenses.colPredictedCost')}</Table.Head>
                      <Table.Head className="px-4 py-3 text-right">{t('expenses.colLower')}</Table.Head>
                      <Table.Head className="px-4 py-3 text-right">{t('expenses.colUpper')}</Table.Head>
                    </Table.Row>
                  </Table.Header>
                  <Table.Body>
                    {forecastData.forecast.slice(0, 14).map((f) => (
                      <Table.Row key={f.date} className="border-b border-edge/50">
                        <Table.Cell className="px-4 py-2.5 text-secondary">{f.date}</Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-right font-mono text-warning">{fmtMoney(f.predicted_cost)}</Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-right font-mono text-muted">{fmtMoney(f.lower)}</Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-right font-mono text-muted">{fmtMoney(f.upper)}</Table.Cell>
                      </Table.Row>
                    ))}
                  </Table.Body>
                </Table></div>
              </div>
            </>
          )}
        </div>
      )}

      {/* ── Anomalies ────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'Anomalies' && (
        <div className="space-y-4">
          <div className="bg-warning/10 border border-warning/25 rounded-xl p-4">
            <p className="text-sm text-warning font-medium">{t('expenses.anomalyDetection')}</p>
            <p className="text-xs text-warning/70 mt-1">{t('expenses.anomalyHint')}</p>
          </div>

          {anomaliesLoading ? (
            <div className="h-[300px] animate-pulse bg-subtle rounded-xl" />
          ) : !anomaliesData || anomaliesData.anomalies.length === 0 ? (
            <div className="bg-surface border border-edge rounded-xl flex items-center justify-center h-[200px] text-muted text-sm">
              {t('expenses.noAnomalies')}
            </div>
          ) : (
            <>
              <div className="bg-surface border border-edge rounded-xl p-5">
                <h3 className="text-sm font-medium text-secondary mb-3">{t('expenses.anomalyScoreDistribution')}</h3>
                <ResponsiveContainer width="100%" height={200}>
                  <BarChart data={anomaliesData.anomalies.slice(0, 10).map((a) => ({
                    name: a.resource_name ?? a.cloud_resource_id.slice(-10),
                    z_score: +a.z_score.toFixed(2),
                    resource_id: a.cloud_resource_id, account: a.cloud_account_id,
                  }))}>
                    <CartesianGrid {...chartGrid}  vertical={false} />
                    <XAxis {...chartAxis} dataKey="name" tick={axisTickStyle} interval={0} angle={-20} textAnchor="end" height={50} />
                    <YAxis {...chartAxis} width={76} tick={axisTickStyle} label={{ value: t('expenses.zScore'), angle: -90, position: 'insideLeft', fill: 'rgb(var(--text-muted))', fontSize: 10 }} />
                    <Tooltip formatter={(v: unknown) => [(v as number).toFixed(2), t('expenses.zScore')]} contentStyle={tooltipStyle} />
                    <ReferenceLine y={2.5} stroke={chartColors.danger} strokeDasharray="4 2" />
                    <Bar isAnimationActive={false} maxBarSize={32} dataKey="z_score" fill={chartColors.danger} radius={[4, 4, 0, 0]}
                      onClick={(d) => setSelectedResource({ id: d.resource_id, account: d.account })}
                      style={{ cursor: 'pointer' }} />
                  </BarChart>
                </ResponsiveContainer>
              </div>

              <div className="bg-surface border border-edge rounded-xl overflow-hidden">
                <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                  <Table.Header variant="compact">
                    <Table.Row className="border-b border-edge text-secondary text-left">
                      <Table.Head className="px-4 py-3">{t('expenses.colDate')}</Table.Head>
                      <Table.Head className="px-4 py-3">{t('expenses.colResource')}</Table.Head>
                      <Table.Head className="px-4 py-3">{t('common.type')}</Table.Head>
                      <Table.Head className="px-4 py-3 text-right">{t('expenses.colActual')}</Table.Head>
                      <Table.Head className="px-4 py-3 text-right">{t('expenses.colBaseline')}</Table.Head>
                      <Table.Head className="px-4 py-3 text-right">{t('expenses.colDeviation')}</Table.Head>
                      <Table.Head className="px-4 py-3 text-right">{t('expenses.zScore')}</Table.Head>
                    </Table.Row>
                  </Table.Header>
                  <Table.Body>
                    {anomaliesData.anomalies.map((a, i) => (
                      <Table.Row key={`${a.cloud_resource_id}-${a.date}-${i}`}
                        className="border-b border-edge/50 hover:bg-subtle/40 cursor-pointer transition-colors"
                        onClick={() => setSelectedResource({ id: a.cloud_resource_id, account: a.cloud_account_id })}>
                        <Table.Cell className="px-4 py-2.5 text-secondary">{a.date}</Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-primary">
                          <div>{a.resource_name ?? '—'}</div>
                          <div className="text-xs text-muted font-mono truncate max-w-[140px]">{a.cloud_resource_id.slice(-16)}</div>
                        </Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-secondary">{a.resource_type}</Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-right font-mono text-danger">{fmtMoney(a.cost)}</Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-right font-mono text-secondary">{fmtMoney(a.mean_cost)}</Table.Cell>
                        <Table.Cell className={`px-4 py-2.5 text-right font-mono ${a.deviation_pct > 0 ? 'text-danger' : 'text-success'}`}>
                          {a.deviation_pct > 0 ? '+' : ''}{a.deviation_pct.toFixed(1)}%
                        </Table.Cell>
                        <Table.Cell className="px-4 py-2.5 text-right">
                          <span className={`px-2 py-0.5 rounded text-xs font-mono ${a.z_score > 4 ? 'bg-danger/10 text-danger' : 'bg-warning/10 text-warning'}`}>
                            {a.z_score.toFixed(2)}
                          </span>
                        </Table.Cell>
                      </Table.Row>
                    ))}
                  </Table.Body>
                </Table></div>
              </div>
            </>
          )}
        </div>
      )}

      {/* ── RI Coverage ──────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'RI Coverage' && (riLoading
        ? <div className="skeleton h-36" role="status" aria-label={t('common.loading')} />
        : <CommitmentReport report={riData?.data} />
      )}

      {/* ── By Tag ───────────────────────────────────────────────────────── */}
      {!reportFailed && activeTab === 'By Tag' && (
        <div className="space-y-3">
          <p className="text-xs text-muted">{t('expenses.tagHint')}</p>
          {tagLoading ? (
            <div className="h-[300px] animate-pulse bg-subtle rounded-xl" />
          ) : tagBreakdown.length === 0 ? (
            <div className="bg-surface border border-edge rounded-xl flex items-center justify-center h-[200px] text-muted text-sm">
              {t('expenses.noTaggedExpenses')}
            </div>
          ) : (
            tagBreakdown.map((tag) => {
              const isOpen = expandedTagKey === tag.tag_key
              return (
                <div key={tag.tag_key} className="bg-surface border border-edge rounded-xl overflow-hidden">
                  <Button
                    className="w-full"
                    onClick={() => setExpandedTagKey(isOpen ? null : tag.tag_key)}
                  >
                    <div className="flex items-center gap-3">
                      <span className="text-xs text-muted rotate-90 inline-block transition-transform" style={{ transform: isOpen ? 'rotate(0deg)' : 'rotate(-90deg)' }}>▼</span>
                      <span className="font-mono text-sm text-accent">{tag.tag_key}</span>
                      <span className="text-xs text-muted">{t('expenses.tagValueCount', { count: tag.values.length })}</span>
                    </div>
                    <span className="text-sm font-semibold text-primary font-mono">{fmtMoney(tag.total_cost)}</span>
                  </Button>

                  {isOpen && (
                    <div className="border-t border-edge p-4">
                      <div className="flex gap-5">
                        <ResponsiveContainer width="40%" height={200}>
                          <PieChart>
                            <Pie isAnimationActive={false} data={tag.values.slice(0, 7)} dataKey="cost" nameKey="tag_value" cx="50%" cy="50%" outerRadius={80}>
                              {tag.values.slice(0, 7).map((_v, i) => <Cell key={i} fill={PIE_COLORS[i % PIE_COLORS.length]} />)}
                            </Pie>
                            <Tooltip formatter={(v: unknown) => [fmtMoney(v as number), '']} contentStyle={tooltipStyle} />
                          </PieChart>
                        </ResponsiveContainer>
                        <div className="flex-1 overflow-auto">
                          <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                            <Table.Header variant="compact">
                              <Table.Row className="text-secondary text-left border-b border-edge">
                                <Table.Head className="pb-2">{t('expenses.colValue')}</Table.Head>
                                <Table.Head className="pb-2 text-right">{t('expenses.colCost')}</Table.Head>
                                <Table.Head className="pb-2 text-right">%</Table.Head>
                              </Table.Row>
                            </Table.Header>
                            <Table.Body>
                              {tag.values.map((v, i) => (
                                <Table.Row key={v.tag_value} className="border-b border-edge/40">
                                  <Table.Cell className="py-1.5">
                                    <span className="inline-flex items-center gap-2">
                                      <span className="w-2 h-2 rounded-full" style={{ background: PIE_COLORS[i % PIE_COLORS.length] }} />
                                      <span className="text-secondary font-mono text-xs">{v.tag_value}</span>
                                    </span>
                                  </Table.Cell>
                                  <Table.Cell className="py-1.5 text-right text-success font-mono text-xs">{fmtMoney(v.cost)}</Table.Cell>
                                  <Table.Cell className="py-1.5 text-right text-muted text-xs">{v.pct.toFixed(1)}%</Table.Cell>
                                </Table.Row>
                              ))}
                            </Table.Body>
                          </Table></div>
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              )
            })
          )}
        </div>
      )}
    </div>
  )
}


