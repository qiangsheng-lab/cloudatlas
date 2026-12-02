import { BudgetThresholds, type BudgetRow } from '../features/budgets/BudgetAlertForm'
import { PageTabs } from '../components/shared/PageTabs'
import { Table } from '@cloudflare/kumo/components/table'
import { SelectField } from '../components/shared/SelectField'
import { cloudServiceLabel } from '../lib/objectStorage'
import { providerKey, providerLabel } from '../lib/providers'
import { chartPalette, chartAxis, chartTooltipStyle, providerChartColor } from '../lib/chartTheme'
import { useId, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  BarChart,
  Bar,
  XAxis,
  YAxis,
  Tooltip,
  ResponsiveContainer,
  Cell,
  Treemap,
} from 'recharts'
import { useTranslation } from 'react-i18next'
import worldGeographyUrl from 'world-atlas/countries-110m.json?url'
import api from '../lib/api'
import { billingDateRange } from '../lib/billingDates'
import { fmtMoney, useOrgCurrency } from '../lib/format'
import { retainQueryData } from '../lib/retainQueryData'
import { ReportQueryState } from '../components/shared/ReportQueryState'
import { visibilityOptions } from '../features/cmdb/useVisibilityRevision'
import { RegionMap } from '../features/cost-map/RegionMap'
import { hasMapLocation, locationLabel, regionKey, type RegionExpense, type WorldGeography } from '../features/cost-map/regions'
import { reportingCurrency, useFinancialAccounts, useFinancialContext } from '../features/workspace/financialAccounts'
import { useOrgStore, workspaceKey } from '../store/orgStore'
import { useThemeStore } from '../store/themeStore'

const DATE_RANGES = [7, 30, 90, null]

const TREEMAP_COLORS = chartPalette

const VIEW_TABS = ['World Map', 'Treemap', 'Unit Economics', 'Budget Matrix']

interface RegionExpensesResponse {
  expenses: RegionExpense[]
  total_cost: number
  start_date: string
  end_date: string
}

interface UnitEcon {
  resource_type: string
  resource_count: number
  total_cost: number
  avg_daily_cost: number
  avg_cost_per_resource: number
  pct_of_total: number
}

interface CostMapNode {
  key: string
  label: string
  cost: number
  pct: number
  resource_count: number
  children?: CostMapNode[]
}

interface CostMapResponse {
  total_cost: number
  nodes: CostMapNode[]
  dims: { primary: string; secondary: string | null }
}

const DIM_OPTIONS = [
  { value: 'service',       label: 'Service' },
  { value: 'region',        label: 'Region' },
  { value: 'resource_type', label: 'Resource Type' },
  { value: 'cloud',         label: 'Cloud Provider' },
  { value: 'pool',          label: 'Pool' },
]

const expenseProvider = (entry: RegionExpense) => providerKey(entry.cloud_type) ?? entry.cloud_type

// ─── Budget Status Badge ──────────────────────────────────────────────────────

function StatusBadge({ status }: { status: BudgetRow['status'] }) {
  const { t } = useTranslation()
  const map = {
    on_track:   { text: 'On Track',    cls: 'bg-success/10 text-success' },
    warning:    { text: 'Warning',     cls: 'bg-warning/10 text-warning' },
    over_budget:{ text: 'Over Budget', cls: 'bg-danger/10 text-danger' },
    no_budget:  { text: 'No Budget',   cls: 'bg-subtle text-muted' },
  }
  const s = map[status]
  return (
    <span className={`inline-block rounded px-2 py-0.5 text-xs font-medium ${s.cls}`}>
      {t(`status.${status}`, { defaultValue: s.text })}
    </span>
  )
}

// ─── Custom Treemap Content ───────────────────────────────────────────────────

function TreemapCell(props: {
  x?: number; y?: number; width?: number; height?: number
  name?: string; value?: number; depth?: number; index?: number
  children?: unknown[]
  isDark?: boolean
  currency: string
}) {
  const { x = 0, y = 0, width = 0, height = 0, name = '', value = 0, depth = 0, index = 0, children, isDark = true, currency } = props
  // Parent nodes share their origin with the first child, so only label leaves.
  if (depth === 0 || children?.length || width < 30 || height < 20) return null
  const color = TREEMAP_COLORS[index % TREEMAP_COLORS.length]
  const cellStroke = 'rgb(var(--surface))'
  const amount = fmtMoney(value, currency)
  return (
    <g>
      <title>{name}: {amount}</title>
      <rect
        x={x + 1} y={y + 1} width={width - 2} height={height - 2}
        rx={4}
        style={{ fill: color, fillOpacity: isDark ? 0.22 : depth === 1 ? 0.16 : 0.1, stroke: cellStroke, strokeWidth: 2 }}
      />
      {width > 60 && height > 30 && (
        <foreignObject x={x + 8} y={y + 6} width={width - 16} height={height - 12} pointerEvents="none">
          <div className="min-w-0">
            <p className="truncate text-[11px] font-semibold leading-4 text-primary">{name}</p>
            {height > 44 && (
              <p className="truncate text-[10px] leading-[14px] text-secondary">{amount}</p>
            )}
          </div>
        </foreignObject>
      )}
    </g>
  )
}

// ─── Main Component ───────────────────────────────────────────────────────────

export default function CostMap() {
  const { t, i18n } = useTranslation()
  const { currentOrg, organizations } = useOrgStore()
  const orgId = currentOrg?.id
  const workspace = useFinancialContext()
  const preferredCurrency = useOrgCurrency()
  const directory = useFinancialAccounts(workspace?.id, undefined, workspace?.visibilityRevision)
  const accounts = directory.data ?? []
  const [account, setAccount] = useState('')
  const [currencyChoice, setCurrencyChoice] = useState('')
  const [budgetSelection, setBudgetSelection] = useState<string>()
  const { currency, currencies } = reportingCurrency(accounts, account, currencyChoice, preferredCurrency)
  // Layout subscribes to standalone organization visibility. WorkspaceRoute supplies the workspace revision.
  const visibility = useQuery({ ...visibilityOptions(orgId), enabled: false })
  const revision = workspace?.visibilityRevision ?? visibility.data?.meta?.access_revision
  const base = workspace ? `/workspaces/${workspace.id}/expenses` : `/orgs/${orgId}/expenses`
  const reportScope = [base, revision, account, currency]
  const selectionScope = JSON.stringify(reportScope)
  const reportsReady = workspace ? directory.isSuccess && accounts.length > 0 : !!orgId
  const currencyParams = workspace ? { currency, cloud_account_id: account || undefined } : {}
  const budgetOrganizations = workspace ? organizations.filter(org => workspaceKey(org) === workspace.id) : []
  const budgetOrgId = workspace
    ? budgetOrganizations.find(org => org.id === budgetSelection)?.id
      ?? budgetOrganizations.find(org => org.id === orgId)?.id
      ?? (budgetOrganizations.length === 1 ? budgetOrganizations[0].id : undefined)
    : orgId
  const formatCost = (amount: number) => fmtMoney(amount, currency)
  const { theme } = useThemeStore()
  const isDark = theme === 'dark'

  // Translated labels for dimension values (API values stay as state/query keys)
  const dimLabels: Record<string, string> = {
    service: t('costMap.dimService'),
    region: t('cmdb.region'),
    resource_type: t('costMap.resourceType'),
    cloud: t('providers.field'),
    pool: t('costMap.dimPool'),
  }

  // Translated labels for the view tabs (VIEW_TABS values stay as state keys)
  const viewTabLabels: Record<string, string> = {
    'World Map': t('costMap.tabWorldMap'),
    'Treemap': t('costMap.tabTreemap'),
    'Unit Economics': t('costMap.tabUnitEconomics'),
    'Budget Matrix': t('costMap.tabBudgetMatrix'),
  }

  const [activeRange, setActiveRange] = useState(1)
  const [activeTab, setActiveTab] = useState('World Map')
  const [mapFilters, setMapFilters] = useState<{ scope?: string; provider: string; region?: RegionExpense }>({ provider: '' })
  const [selection, setSelection] = useState<{ scope: string; key: string }>()
  const detailsId = useId()
  const detailsContainer = useRef<HTMLDivElement>(null)
  const detailsHeading = useRef<HTMLHeadingElement>(null)
  const { provider, region } = mapFilters.scope === selectionScope ? mapFilters : { provider: '', region: undefined }
  const regionFilter = region ? regionKey(region) : ''
  const filterActive = provider !== '' || regionFilter !== ''
  const selectedKey = selection?.scope === selectionScope ? selection.key : ''
  const [primaryDim, setPrimaryDim] = useState('service')
  const [secondaryDim, setSecondaryDim] = useState('')
  const [drillFilter, setDrillFilter] = useState<{ dim: string; val: string } | null>(null)

  const { startDate, endDate } = billingDateRange(DATE_RANGES[activeRange])

  // ── Region Expenses (world map tab) ─────────────────────────────────────────

  const regionScope = ['region-expenses', ...reportScope]
  const regionQuery = useQuery({
    queryKey: [...regionScope, startDate, endDate],
    placeholderData: retainQueryData(regionScope),
    enabled: reportsReady && activeTab === 'World Map',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<RegionExpensesResponse>(`${base}/region-expenses`, {
        params: { ...currencyParams, start_date: startDate, end_date: endDate },
        signal,
      })
      return res
    },
  })
  const regionData = regionQuery.data
  const geographyQuery = useQuery({
    queryKey: ['world-geography', worldGeographyUrl],
    enabled: reportsReady && activeTab === 'World Map',
    staleTime: Infinity,
    queryFn: async ({ signal }) => {
      const response = await fetch(worldGeographyUrl, { signal })
      if (!response.ok) throw new Error('World geography could not be loaded')
      const geography: WorldGeography | null = await response.json()
      if (geography?.type !== 'Topology' || !Array.isArray(geography.arcs)
        || geography.objects?.countries?.type !== 'GeometryCollection' || !Array.isArray(geography.objects.countries.geometries)) {
        throw new Error('Invalid world geography')
      }
      return geography
    },
  })

  // ── Cost Map (treemap tab) ───────────────────────────────────────────────────

  const treemapScope = ['cost-map', ...reportScope]
  const costMapQuery = useQuery({
    queryKey: [...treemapScope, startDate, endDate, primaryDim, secondaryDim, drillFilter],
    placeholderData: retainQueryData(treemapScope),
    enabled: reportsReady && activeTab === 'Treemap',
    queryFn: async ({ signal }) => {
      const params: Record<string, string | undefined> = {
        ...currencyParams,
        start_date: startDate,
        end_date: endDate,
        primary_dim: primaryDim,
      }
      if (secondaryDim) params.secondary_dim = secondaryDim
      if (drillFilter) {
        params.filter_dim = drillFilter.dim
        params.filter_val = drillFilter.val
      }
      const { data: res } = await api.get<CostMapResponse>(`${base}/cost-map`, { params, signal })
      return res
    },
  })
  const costMapData = costMapQuery.data

  // ── Unit Economics ───────────────────────────────────────────────────────────

  const unitEconomicsScope = ['unit-economics', ...reportScope]
  const unitEconQuery = useQuery({
    queryKey: [...unitEconomicsScope, startDate, endDate],
    placeholderData: retainQueryData(unitEconomicsScope),
    enabled: reportsReady && activeTab === 'Unit Economics',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: UnitEcon[]; total_cost: number }>(`${base}/unit-economics`, {
        params: { ...currencyParams, start_date: startDate, end_date: endDate },
        signal,
      })
      return res
    },
  })
  const unitEcon = unitEconQuery.data

  // ── Budget Matrix ────────────────────────────────────────────────────────────

  const budgetQuery = useQuery({
    queryKey: ['cost-map-budget-matrix', budgetOrgId, revision],
    enabled: !!budgetOrgId && activeTab === 'Budget Matrix',
    queryFn: async ({ signal }) => {
      const { data: res } = await api.get<{ data: BudgetRow[] }>(`/orgs/${budgetOrgId}/pools/budget-matrix`, { signal })
      return res
    },
  })
  const budgetMatrix = budgetQuery.data

  const expenses = useMemo(() => regionData?.expenses ?? [], [regionData])
  const providers = new Set(expenses.map(expenseProvider))
  if (provider) providers.add(provider)
  const providerExpenses = useMemo(
    () => provider ? expenses.filter(entry => expenseProvider(entry) === provider) : expenses,
    [expenses, provider],
  )
  const visibleExpenses = useMemo(
    () => regionFilter ? providerExpenses.filter(entry => regionKey(entry) === regionFilter) : providerExpenses,
    [providerExpenses, regionFilter],
  )
  const mappedRegions = useMemo(() => visibleExpenses.filter(hasMapLocation), [visibleExpenses])
  const mappedProviders = new Set(mappedRegions.map(expenseProvider))
  const regionOptions = new Map(providerExpenses.map(entry => [regionKey(entry), entry]))
  if (region && !regionOptions.has(regionFilter)) regionOptions.set(regionFilter, region)
  const selectedRegion = visibleExpenses.find(entry => regionKey(entry) === selectedKey)

  const providerTotals = new Map<string, number>()
  for (const expense of visibleExpenses) {
    const key = expenseProvider(expense)
    providerTotals.set(key, (providerTotals.get(key) ?? 0) + expense.total_cost)
  }
  const byProvider = Array.from(providerTotals, ([key, cost]) => ({
    key,
    name: providerLabel(key, t),
    cost: Math.round(cost * 100) / 100,
  }))
    .sort((a, b) => b.cost - a.cost)

  function selectRegion(key: string, reveal = false) {
    setSelection({ scope: selectionScope, key })
    if (reveal) detailsHeading.current?.focus()
  }

  const regionOptionLabel = (entry: RegionExpense) =>
    [locationLabel(entry, i18n.language), providerLabel(entry.cloud_type, t), entry.region].filter(Boolean).join(' · ')
  const shareLabel = (pct: number) => (pct / 100).toLocaleString(i18n.language, { style: 'percent', maximumFractionDigits: 1 })

  function dimensionLabel(dim: string, value: string) {
    if (dim === 'cloud') return providerLabel(value, t)
    if (dim === 'service') return cloudServiceLabel(value)
    if (dim === 'resource_type') return t(`resType.${value}`, { defaultValue: value })
    return value
  }

  const displayedPrimaryDim = costMapData?.dims.primary ?? primaryDim
  const displayedSecondaryDim = costMapData?.dims.secondary ?? ''
  const treemapNodes = (costMapData?.nodes ?? []).map((n, i) => ({
    name: dimensionLabel(displayedPrimaryDim, n.label),
    value: n.cost,
    children: n.children?.map((c, j) => ({ name: dimensionLabel(displayedSecondaryDim, c.label), value: c.cost, index: j })),
    index: i,
  }))

  function clearReportSelection() {
    setDrillFilter(null)
    setMapFilters({ provider: '' })
    setSelection(undefined)
  }

  if (!workspace && !orgId) return <div className="empty-state">{t('dashboard.selectWorkspace')}</div>

  return (
    <div className="flex flex-col text-primary">
      {/* Header */}
      <div className="page-header">
        <div>
          <h1 className="page-title">{t('costMap.title')}</h1>
          <p className="text-xs text-muted mt-0.5">{t('costMap.subtitle')}</p>
        </div>

        {/* Date range */}
        {activeTab !== 'Budget Matrix' && <div className="segmented-control ml-auto" role="group" aria-label={t('expenses.dateRange')}>
          {DATE_RANGES.map((days, i) => (
            <button type="button" aria-pressed={activeRange === i}
              key={days ?? 'mtd'}
              onClick={() => setActiveRange(i)}
              className="segment"
            >
              {days === null ? t('common.monthToDateShort') : t('common.daysShort', { count: days })}
            </button>
          ))}
        </div>}
      </div>

      {workspace && activeTab !== 'Budget Matrix' && (
        <ReportQueryState query={directory}>
          {accounts.length ? <div className="mb-4 grid max-w-2xl gap-3 sm:grid-cols-2">
            <SelectField
              label={t('storage.account')}
              value={account}
              items={[{ value: '', label: t('expenses.allCloudAccounts') }, ...accounts.map(a => ({ value: a.id, label: a.name }))]}
              onValueChange={value => {
                setAccount(value)
                clearReportSelection()
              }}
            />
            {!account && currencies.length > 1 && <SelectField
              label={t('ws.reportingCurrency')}
              value={currency}
              items={currencies.map(value => ({ value, label: value }))}
              onValueChange={value => {
                setCurrencyChoice(value)
                clearReportSelection()
              }}
            />}
          </div> : <p className="empty-state">{t('ws.noExpenses')}</p>}
        </ReportQueryState>
      )}

      {/* Total cost banner */}
      {reportsReady && regionQuery.isSuccess && regionData && activeTab === 'World Map' && (
        <div className="map-summary">
          <div>
            <p className="text-xs text-muted">{t(filterActive ? 'costMap.filteredSpend' : 'costMap.totalSpend')}</p>
            <p className="text-2xl font-semibold text-primary">{formatCost(filterActive
              ? visibleExpenses.reduce((sum, entry) => sum + entry.total_cost, 0)
              : regionData.total_cost)}</p>
          </div>
          <div className="map-summary-divider" />
          <div>
            <p className="text-xs text-muted">{t('costMap.mappedRegions')}</p>
            <p className="text-lg font-semibold text-accent">{mappedRegions.length}</p>
          </div>
          <div className="map-summary-divider" />
          <div>
            <p className="text-xs text-muted">{t('costMap.period')}</p>
            <p className="text-sm text-secondary">{regionData.start_date} → {regionData.end_date}</p>
          </div>
        </div>
      )}

      {/* View tabs */}
      <PageTabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="mt-5"
        tabs={VIEW_TABS.map(tab => ({ value: tab, label: viewTabLabels[tab] }))}
      />

      <div className="flex-1 py-5 space-y-6">

        {/* ── World Map ───────────────────────────────────────────────────── */}
        {reportsReady && activeTab === 'World Map' && (
          <div className="space-y-6">
            <ReportQueryState query={regionQuery} showUpdates>
              <>
                <section className="panel space-y-4 p-4" aria-labelledby="cost-region-map-title">
                  <h2 className="panel-title" id="cost-region-map-title">{t('costMap.cloudRegionSpend')}</h2>
                  <div className="grid gap-3 sm:grid-cols-2">
                    <SelectField
                      label={t('providers.field')}
                      value={provider}
                      onValueChange={value => {
                        const nextRegion = region && (!value || expenseProvider(region) === value) ? region : undefined
                        setMapFilters({ scope: selectionScope, provider: value, region: nextRegion })
                      }}
                      items={[{ value: '', label: t('common.all') }, ...Array.from(providers, value => (
                        { value, label: providerLabel(value, t) }
                      ))]}
                    />
                    <SelectField
                      label={t('cmdb.region')}
                      value={regionFilter}
                      onValueChange={value => {
                        setMapFilters({ scope: selectionScope, provider, region: regionOptions.get(value) })
                        selectRegion(value)
                      }}
                      items={[{ value: '', label: t('common.all') }, ...Array.from(regionOptions, ([value, entry]) => (
                        { value, label: regionOptionLabel(entry) }
                      ))]}
                    />
                  </div>
                  {mappedProviders.size > 0 && <ul className="flex flex-wrap gap-x-4 gap-y-2 text-xs text-secondary">
                    {Array.from(mappedProviders, value => (
                      <li key={value} className="inline-flex items-center gap-1.5">
                        <span aria-hidden="true" className="h-2.5 w-2.5 rounded-full" style={{ background: providerChartColor(value) }} />
                        {providerLabel(value, t)}
                      </li>
                    ))}
                  </ul>}
                  {visibleExpenses.length > mappedRegions.length && <p className="text-xs text-secondary">
                    {t('costMap.nonPointCharges', { count: visibleExpenses.length - mappedRegions.length })}{' '}
                    <a className="text-link" href="#cost-map-regions">{t('costMap.regionBreakdown')}</a>
                  </p>}
                  <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_16rem]">
                    <div className="min-w-0">
                      {mappedRegions.length ? (
                        <ReportQueryState
                          query={geographyQuery}
                          errorMessage={t('costMap.geographyLoadFailed')}
                          loadingPlaceholder={<div className="skeleton h-[420px]" role="status" aria-label={t('common.loading')} />}
                        >
                          {geographyQuery.data && <RegionMap geography={geographyQuery.data} regions={mappedRegions}
                            selectedKey={selectedKey} detailsId={detailsId} onSelect={(key, pointer) => {
                              selectRegion(key)
                              if (pointer) requestAnimationFrame(() => detailsContainer.current?.scrollIntoView({ block: 'nearest' }))
                            }} />}
                        </ReportQueryState>
                      ) : <p role="status" className="empty-state">
                        {t(!visibleExpenses.length && filterActive ? 'costMap.noMatchingRegions' : 'costMap.noMappedRegions')}
                      </p>}
                    </div>
                    <div className="scroll-m-4 scroll-mb-20 rounded-lg border border-edge bg-subtle p-4" id={detailsId} ref={detailsContainer}>
                      <h3 tabIndex={-1} ref={detailsHeading} className="text-sm font-semibold text-primary">
                        {t('costMap.regionDetails')}
                      </h3>
                      <div aria-live="polite" aria-atomic="true" className="mt-3">
                        {selectedRegion ? (
                          <>
                            <p className="font-medium text-primary">{locationLabel(selectedRegion, i18n.language)}</p>
                            <p className="mt-1 break-words text-xs text-secondary">
                              {[providerLabel(selectedRegion.cloud_type, t), selectedRegion.region].filter(Boolean).join(' · ')}
                            </p>
                            <dl className="mt-4 space-y-2 text-sm">
                              <div>
                                <dt className="text-xs text-muted">{t('costMap.cost')}</dt>
                                <dd className="text-2xl font-semibold tabular-nums">{formatCost(selectedRegion.total_cost)}</dd>
                              </div>
                              <div className="flex justify-between gap-2">
                                <dt className="text-secondary">{t('costMap.shareOfTotal')}</dt>
                                <dd>{shareLabel(selectedRegion.pct)}</dd>
                              </div>
                              <div className="flex justify-between gap-2">
                                <dt className="text-secondary">{t('costMap.resources')}</dt>
                                <dd>{selectedRegion.resource_count.toLocaleString(i18n.language)}</dd>
                              </div>
                            </dl>
                          </>
                        ) : <p className="text-sm text-secondary">{t('costMap.chooseRegionDetails')}</p>}
                      </div>
                    </div>
                  </div>
                </section>

                {/* Provider breakdown bar chart */}
                {byProvider.length > 0 && (
                  <div className="bg-surface rounded-xl border border-edge p-5">
                    <p className="text-sm font-semibold text-secondary mb-4">{t('costMap.spendByProvider')}</p>
                    <ResponsiveContainer width="100%" height={120}>
                      <BarChart data={byProvider} layout="vertical" margin={{ left: 16, right: 24 }}>
                        <XAxis {...chartAxis} type="number" tick={chartAxis.tick} tickFormatter={formatCost} />
                        <YAxis {...chartAxis} type="category" dataKey="name" tick={chartAxis.tick} width={116} />
                        <Tooltip
                          contentStyle={chartTooltipStyle}
                          formatter={(v: number) => [formatCost(v), t('costMap.cost')]}
                        />
                        <Bar isAnimationActive={false} maxBarSize={32} dataKey="cost" radius={[0, 4, 4, 0]}>
                          {byProvider.map((entry) => (
                            <Cell
                              key={entry.key}
                              fill={providerChartColor(entry.key)}
                            />
                          ))}
                        </Bar>
                      </BarChart>
                    </ResponsiveContainer>
                  </div>
                )}

                {/* Region table */}
                <div className="bg-surface rounded-xl border border-edge overflow-hidden">
                  <div className="px-5 py-3 border-b border-edge">
                    <h2 id="cost-map-regions" tabIndex={-1} className="text-sm font-semibold text-secondary">{t('costMap.regionBreakdown')}</h2>
                  </div>
                  <div className="overflow-x-auto">
                    <div role="region" aria-labelledby="cost-map-regions" className="table-scroll" tabIndex={0}><Table aria-labelledby="cost-map-regions">
                      <Table.Header variant="compact">
                        <Table.Row className="border-b border-edge text-xs text-muted uppercase tracking-wider">
                          <Table.Head className="px-5 py-3 text-left">{t('cmdb.region')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-left">{t('costMap.location')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-left">{t('costMap.cloud')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.resources')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.cost')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.shareOfTotal')}</Table.Head>
                        </Table.Row>
                      </Table.Header>
                      <Table.Body>
                        {visibleExpenses.length === 0 ? (
                          <Table.Row>
                            <Table.Cell colSpan={6} className="px-5 py-8 text-center text-muted text-sm">
                              {t(filterActive ? 'costMap.noMatchingRegions' : 'costMap.noExpenseData')}
                            </Table.Cell>
                          </Table.Row>
                        ) : (
                          visibleExpenses.map((e) => (
                            <Table.Row key={regionKey(e)} className={`border-b border-edge/50 hover:bg-subtle transition-colors ${selectedRegion === e ? 'bg-accent-soft' : ''}`}>
                              <Table.Cell className="px-5 py-3 font-mono text-xs text-secondary">{e.region || '—'}</Table.Cell>
                              <Table.Cell className="px-5 py-3 text-secondary">
                                <button
                                  type="button"
                                  className="text-link text-left"
                                  aria-label={regionOptionLabel(e)}
                                  aria-pressed={selectedRegion === e}
                                  aria-controls={detailsId}
                                  onClick={() => selectRegion(regionKey(e), true)}
                                >
                                  {locationLabel(e, i18n.language)}
                                </button>
                                {e.location_kind === 'billing_area' && <small className="block text-muted">{t('costMap.billingArea')}</small>}
                                {e.location_kind === 'cross_region' && <small className="block text-muted">{t('costMap.crossRegion')}</small>}
                              </Table.Cell>
                              <Table.Cell className="px-5 py-3">
                                <span
                                  className="inline-block rounded px-2 py-0.5 text-xs font-medium"
                                  style={{
                                    background: `color-mix(in srgb, ${providerChartColor(e.cloud_type)} 12%, transparent)`,
                                    color: providerChartColor(e.cloud_type),
                                  }}
                                >
                                  {providerLabel(e.cloud_type, t)}
                                </span>
                              </Table.Cell>
                              <Table.Cell className="px-5 py-3 text-right text-secondary">{e.resource_count}</Table.Cell>
                              <Table.Cell className="px-5 py-3 text-right font-semibold text-primary">
                                {formatCost(e.total_cost)}
                              </Table.Cell>
                              <Table.Cell className="px-5 py-3 text-right">
                                <div className="flex items-center justify-end gap-2">
                                  <div className="w-16 bg-subtle rounded-full h-1.5">
                                    <div
                                      className="h-1.5 rounded-full bg-accent"
                                      style={{ width: `${Math.max(0, Math.min(100, e.pct))}%` }}
                                    />
                                  </div>
                                  <span className="text-secondary text-xs min-w-10 text-right">{shareLabel(e.pct)}</span>
                                </div>
                              </Table.Cell>
                            </Table.Row>
                          ))
                        )}
                      </Table.Body>
                    </Table></div>
                  </div>
                </div>
              </>
            </ReportQueryState>
          </div>
        )}

        {/* ── Treemap ─────────────────────────────────────────────────────── */}
        {reportsReady && activeTab === 'Treemap' && (
          <div className="space-y-4">
            {/* Dimension controls */}
            <div className="bg-surface rounded-xl border border-edge p-4 flex flex-wrap gap-4 items-center">
              <div className="flex items-center gap-2">
                <SelectField
                  label={t('costMap.groupBy')}
                  value={primaryDim}
                  onValueChange={value => { setPrimaryDim(value); setDrillFilter(null) }}
                  items={DIM_OPTIONS.map((o) => ({ value: o.value, label: dimLabels[o.value] }))}
                />
              </div>
              <div className="flex items-center gap-2">
                <SelectField
                  label={t('costMap.thenBy')}
                  value={secondaryDim}
                  onValueChange={setSecondaryDim}
                  items={[
                    { value: "", label: t('costMap.none') },
                    ...DIM_OPTIONS.filter((o) => o.value !== primaryDim).map((o) => ({ value: o.value, label: dimLabels[o.value] })),
                  ]}
                />
              </div>
              {/* Drill-down breadcrumb */}
              {drillFilter && (
                <div className="flex items-center gap-2 ml-auto">
                  <span className="text-xs text-muted">{t('costMap.filteredBy')}</span>
                  <span className="px-2 py-0.5 rounded bg-accent-soft/60 text-accent text-xs font-medium">
                    {dimLabels[drillFilter.dim] ?? drillFilter.dim}: {dimensionLabel(drillFilter.dim, drillFilter.val)}
                  </span>
                  <button
                    onClick={() => setDrillFilter(null)}
                    className="text-muted hover:text-primary text-xs"
                  >
                    ✕ {t('costMap.clear')}
                  </button>
                </div>
              )}
            </div>

            <ReportQueryState query={costMapQuery} showUpdates>{!costMapData || costMapData.nodes.length === 0 ? (
              <div className="flex items-center justify-center h-64 text-muted text-sm">{t('costMap.noData')}</div>
            ) : (
              <>
                <div className="bg-surface rounded-xl border border-edge p-5">
                  <div className="flex items-center justify-between mb-4">
                    <p className="text-sm font-semibold text-secondary">
                      {t('costMap.costBreakdownBy', { dim: dimLabels[costMapData.dims.primary] ?? costMapData.dims.primary })}
                      {costMapData.dims.secondary ? t('costMap.drillArrow', { dim: dimLabels[costMapData.dims.secondary] ?? costMapData.dims.secondary }) : ''}
                    </p>
                    <p className="text-xs text-muted">
                      {t('costMap.total')}: <span className="text-primary font-semibold">{formatCost(costMapData.total_cost)}</span>
                    </p>
                  </div>
                  <ResponsiveContainer width="100%" height={400}>
                    <Treemap isAnimationActive={false}
                      data={treemapNodes}
                      dataKey="value"
                      content={<TreemapCell isDark={isDark} currency={currency} />}
                    />
                  </ResponsiveContainer>
                </div>

                {/* Top nodes table with drill-down */}
                <div className="bg-surface rounded-xl border border-edge overflow-hidden">
                  <div className="px-5 py-3 border-b border-edge">
                    <p className="text-xs text-muted">{t('costMap.clickToDrill')}</p>
                  </div>
                  <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                    <Table.Header variant="compact">
                      <Table.Row className="border-b border-edge text-xs text-muted uppercase tracking-wider">
                        <Table.Head className="px-5 py-3 text-left">{t('common.name')}</Table.Head>
                        <Table.Head className="px-5 py-3 text-right">{t('costMap.resources')}</Table.Head>
                        <Table.Head className="px-5 py-3 text-right">{t('costMap.cost')}</Table.Head>
                        <Table.Head className="px-5 py-3 text-right">{t('costMap.share')}</Table.Head>
                      </Table.Row>
                    </Table.Header>
                    <Table.Body>
                      {costMapData.nodes.map((n) => (
                        <Table.Row
                          key={n.key}
                          className="border-b border-edge/50 hover:bg-subtle/40 cursor-pointer transition-colors"
                          onClick={() => setDrillFilter({ dim: displayedPrimaryDim, val: n.key })}
                        >
                          <Table.Cell className="px-5 py-3 text-primary">{dimensionLabel(displayedPrimaryDim, n.label)}</Table.Cell>
                          <Table.Cell className="px-5 py-3 text-right text-secondary">{n.resource_count}</Table.Cell>
                          <Table.Cell className="px-5 py-3 text-right font-semibold text-primary">
                            {formatCost(n.cost)}
                          </Table.Cell>
                          <Table.Cell className="px-5 py-3 text-right">
                            <div className="flex items-center justify-end gap-2">
                              <div className="w-16 bg-subtle rounded-full h-1.5">
                                <div
                                  className="h-1.5 rounded-full bg-accent"
                                  style={{ width: `${Math.min(100, n.pct)}%` }}
                                />
                              </div>
                              <span className="text-secondary text-xs w-10 text-right">{n.pct}%</span>
                            </div>
                          </Table.Cell>
                        </Table.Row>
                      ))}
                    </Table.Body>
                  </Table></div>
                </div>
              </>
            )}</ReportQueryState>
          </div>
        )}

        {/* ── Unit Economics ───────────────────────────────────────────────── */}
        {reportsReady && activeTab === 'Unit Economics' && (
          <div className="space-y-4">
            <ReportQueryState query={unitEconQuery} showUpdates>{!unitEcon || unitEcon.data.length === 0 ? (
              <div className="flex items-center justify-center h-64 text-muted text-sm">{t('costMap.noData')}</div>
            ) : (
              <>
                {/* Bar chart */}
                <div className="bg-surface rounded-xl border border-edge p-5">
                  <p className="text-sm font-semibold text-secondary mb-4">{t('costMap.totalCostByType')}</p>
                  <ResponsiveContainer width="100%" height={220}>
                    <BarChart data={unitEcon.data} margin={{ left: 8, right: 16 }}>
                      <XAxis {...chartAxis} dataKey="resource_type" tick={chartAxis.tick}
                        tickFormatter={(value: string) => dimensionLabel('resource_type', value)} />
                      <YAxis {...chartAxis} width={92} tick={chartAxis.tick} tickFormatter={formatCost} />
                      <Tooltip
                        contentStyle={chartTooltipStyle}
                        formatter={(v: number) => [formatCost(v), t('resources.colTotalCost')]}
                        labelFormatter={(value) => dimensionLabel('resource_type', String(value))}
                      />
                      <Bar isAnimationActive={false} maxBarSize={32} dataKey="total_cost" radius={[4, 4, 0, 0]}>
                        {unitEcon.data.map((_, i) => (
                          <Cell key={i} fill={TREEMAP_COLORS[i % TREEMAP_COLORS.length]} />
                        ))}
                      </Bar>
                    </BarChart>
                  </ResponsiveContainer>
                </div>

                {/* Unit economics table */}
                <div className="bg-surface rounded-xl border border-edge overflow-hidden">
                  <div className="px-5 py-3 border-b border-edge">
                    <p className="text-sm font-semibold text-secondary">{t('costMap.perResourceTypeEconomics')}</p>
                  </div>
                  <div className="overflow-x-auto">
                    <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                      <Table.Header variant="compact">
                        <Table.Row className="border-b border-edge text-xs text-muted uppercase tracking-wider">
                          <Table.Head className="px-5 py-3 text-left">{t('costMap.resourceType')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.count')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('resources.colTotalCost')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.avgPerDay')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.avgPerResource')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.share')}</Table.Head>
                        </Table.Row>
                      </Table.Header>
                      <Table.Body>
                        {unitEcon.data.map((row, i) => (
                          <Table.Row key={row.resource_type} className="border-b border-edge/50 hover:bg-subtle/30">
                            <Table.Cell className="px-5 py-3 flex items-center gap-2">
                              <span
                                className="inline-block w-2.5 h-2.5 rounded-sm flex-shrink-0"
                                style={{ background: TREEMAP_COLORS[i % TREEMAP_COLORS.length] }}
                              />
                              <span className="text-primary">{dimensionLabel('resource_type', row.resource_type)}</span>
                            </Table.Cell>
                            <Table.Cell className="px-5 py-3 text-right text-secondary">{row.resource_count}</Table.Cell>
                            <Table.Cell className="px-5 py-3 text-right font-semibold text-primary">
                              {formatCost(row.total_cost)}
                            </Table.Cell>
                            <Table.Cell className="px-5 py-3 text-right text-secondary">
                              {formatCost(row.avg_daily_cost)}
                            </Table.Cell>
                            <Table.Cell className="px-5 py-3 text-right text-secondary">
                              {formatCost(row.avg_cost_per_resource)}
                            </Table.Cell>
                            <Table.Cell className="px-5 py-3 text-right">
                              <div className="flex items-center justify-end gap-2">
                                <div className="w-16 bg-subtle rounded-full h-1.5">
                                  <div
                                    className="h-1.5 rounded-full"
                                    style={{
                                      width: `${Math.min(100, row.pct_of_total)}%`,
                                      background: TREEMAP_COLORS[i % TREEMAP_COLORS.length],
                                    }}
                                  />
                                </div>
                                <span className="text-secondary text-xs w-10 text-right">{row.pct_of_total}%</span>
                              </div>
                            </Table.Cell>
                          </Table.Row>
                        ))}
                      </Table.Body>
                    </Table></div>
                  </div>
                </div>
              </>
            )}</ReportQueryState>
          </div>
        )}

        {/* ── Budget Matrix ────────────────────────────────────────────────── */}
        {activeTab === 'Budget Matrix' && (
          <div className="space-y-4">
            {budgetOrganizations.length > 1 && <div className="max-w-lg">
              <SelectField
                label={t('ws.operationTarget')}
                value={budgetOrgId ?? ''}
                items={budgetOrganizations.map(org => ({ value: org.id, label: org.name }))}
                placeholder={t('ws.choose')}
                onValueChange={setBudgetSelection}
              />
            </div>}
            {budgetOrganizations.length === 0 && !budgetOrgId && <p className="empty-state">{t('ws.noOperation')}</p>}
            {budgetOrgId && <ReportQueryState query={budgetQuery}>{!budgetMatrix || budgetMatrix.data.length === 0 ? (
              <div className="flex items-center justify-center h-64 text-muted text-sm">{t('costMap.noPools')}</div>
            ) : (
              <>
                {/* Summary cards */}
                <div className="grid grid-cols-2 lg:grid-cols-4 gap-4">
                  {[
                    {
                      label: t('status.over_budget'),
                      count: budgetMatrix.data.filter((r) => r.status === 'over_budget').length,
                      cls: 'text-danger',
                    },
                    {
                      label: t('costMap.warning80'),
                      count: budgetMatrix.data.filter((r) => r.status === 'warning').length,
                      cls: 'text-warning',
                    },
                    {
                      label: t('status.on_track'),
                      count: budgetMatrix.data.filter((r) => r.status === 'on_track').length,
                      cls: 'text-success',
                    },
                    {
                      label: t('status.no_budget'),
                      count: budgetMatrix.data.filter((r) => r.status === 'no_budget').length,
                      cls: 'text-muted',
                    },
                  ].map((s) => (
                    <div key={s.label} className="bg-surface border border-edge rounded-xl p-4">
                      <p className="text-xs text-muted">{s.label}</p>
                      <p className={`text-2xl font-semibold ${s.cls}`}>{s.count}</p>
                    </div>
                  ))}
                </div>

                {/* Matrix table */}
                <div className="bg-surface rounded-xl border border-edge overflow-hidden">
                  <div className="px-5 py-3 border-b border-edge">
                    <p className="text-sm font-semibold text-secondary">{t('budgetFix.cellHeading')}</p>
                  </div>
                  <div className="overflow-x-auto">
                    <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
                      <Table.Header variant="compact">
                        <Table.Row className="border-b border-edge text-xs text-muted uppercase tracking-wider">
                          <Table.Head className="px-5 py-3 text-left">{t('budgetFix.definition')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-left">{t('common.type')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.budget')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('budgetFix.periodSpend')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-right">{t('costMap.variance')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-center w-48">{t('costMap.utilisation')}</Table.Head>
                          <Table.Head className="px-5 py-3 text-center">{t('common.status')}</Table.Head>
                        </Table.Row>
                      </Table.Header>
                      <Table.Body>
                        {budgetMatrix.data.map((row) => (
                          <Table.Row key={row.budget_id ?? row.pool_id} className="border-b border-edge/50 hover:bg-subtle/30">
                            <Table.Cell className="px-5 py-3 font-medium text-primary">{row.budget_name || row.pool_name}
                              <small className="block text-muted">{row.pool_name || t('alerts.orgLevelOption')} · {t('budgetFix.' + row.period)} · {row.period_start} – {row.period_end}</small><BudgetThresholds row={row} /></Table.Cell>
                            <Table.Cell className="px-5 py-3 text-muted text-xs capitalize">{row.pool_type ? t(`status.${row.pool_type}`, { defaultValue: row.pool_type }) : '—'}</Table.Cell>
                            <Table.Cell className="px-5 py-3 text-right text-secondary">
                              {row.budget != null && row.currency ? fmtMoney(row.budget, row.currency) : '—'}
                            </Table.Cell>
                            <Table.Cell className="px-5 py-3 text-right font-semibold text-primary">
                              {row.actual != null && row.currency ? fmtMoney(row.actual, row.currency) : '—'}
                            </Table.Cell>
                            <Table.Cell className={`px-5 py-3 text-right text-sm font-medium ${
                              row.variance == null ? 'text-muted'
                              : row.variance >= 0 ? 'text-success'
                              : 'text-danger'
                            }`}>
                              {row.variance != null && row.currency
                                ? `${row.variance >= 0 ? '+' : ''}${fmtMoney(row.variance, row.currency)}`
                                : '—'}
                            </Table.Cell>
                            <Table.Cell className="px-5 py-3">
                              {row.utilization_pct != null ? (
                                <div className="flex items-center gap-2">
                                  <div className="flex-1 bg-subtle rounded-full h-2">
                                    <div
                                      className={`h-2 rounded-full transition-all ${
                                        row.status === 'over_budget' ? 'bg-danger-solid'
                                        : row.status === 'warning' ? 'bg-warning-solid'
                                        : 'bg-success-solid'
                                      }`}
                                      style={{ width: `${Math.min(100, row.utilization_pct)}%` }}
                                    />
                                  </div>
                                  <span className="text-xs text-secondary w-10 text-right flex-shrink-0">
                                    {row.utilization_pct}%
                                  </span>
                                </div>
                              ) : (
                                <span className="text-secondary text-xs">—</span>
                              )}
                            </Table.Cell>
                            <Table.Cell className="px-5 py-3 text-center">
                              <StatusBadge status={row.status} />
                            </Table.Cell>
                          </Table.Row>
                        ))}
                      </Table.Body>
                    </Table></div>
                  </div>
                </div>
              </>
            )}</ReportQueryState>}
          </div>
        )}
      </div>
    </div>
  )
}
