import { ResourceAccountFilter, ResourceTeam, useResourceScope, billedAmount } from '../features/resources/attribution'
import { SelectField } from '../components/shared/SelectField'
import { CLOUD_RESOURCE_TYPES } from '../lib/resourceTypes'
import { Input } from '@cloudflare/kumo/components/input'
import { Button } from '@cloudflare/kumo/components/button'
import { recommendationDescription, recommendationTitle, recommendationType } from '../lib/recommendations'
import { UpdatingResults } from '../components/shared/UpdatingResults'
import { NativeDialog } from '../components/shared/NativeDialog'
import { fmtMoney } from '../lib/format'
import { useDeferredValue, useEffect, useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link, useLocation, useNavigate, useSearchParams } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import api, { paginatedGet } from '../lib/api'
import { usePagination } from '../lib/hooks/usePagination'
import PaginationBar from '../components/PaginationBar'
import { useOrgStore } from '../store/orgStore'
import type { PageMeta, Recommendation } from '../types'

const STATUS_COLORS: Record<string, string> = {
  active: 'bg-warning/10 text-warning',
  dismissed: 'bg-emphasis text-secondary',
  applied: 'bg-success/10 text-success',
}

const CATEGORIES = [
  { key: 'all', label: 'All', icon: '📋' },
  { key: 'idle', label: 'Idle', icon: '💤' },
  { key: 'rightsizing', label: 'Rightsizing', icon: '⚖️' },
  { key: 'storage', label: 'Storage', icon: '🗄️' },
  { key: 'security', label: 'Security', icon: '🔒' },
  { key: 'commitment', label: 'Commitment', icon: '💰' },
  { key: 'other', label: 'Other', icon: '📁' },
] as const

type Category = typeof CATEGORIES[number]['key']
interface RecommendationTotals {
  count: number
  potential_savings: number
  current_monthly_cost: number
  latest_dismissed_at: string | null
}
interface RecommendationPageMeta extends PageMeta {
  displayedCategory?: Category
  categories: Partial<Record<Category, RecommendationTotals>>
}

const ACTION_STEPS: Record<string, string[]> = {
  abandoned_volume: ['abandonedVolume1', 'abandonedVolume2', 'abandonedVolume3'],
  abandoned_instance: ['abandonedInstance1', 'abandonedInstance2', 'abandonedInstance3'],
  abandoned_ip: ['abandonedIp1', 'abandonedIp2'],
  abandoned_lb: ['abandonedLb1', 'abandonedLb2', 'abandonedLb3'],
  volumes_not_attached: ['volumesNotAttached1', 'volumesNotAttached2', 'volumesNotAttached3'],
  rightsizing_instance: ['rightsizingInstance1', 'rightsizingInstance2', 'rightsizingInstance3'],
  rightsizing_rds: ['rightsizingRds1', 'rightsizingRds2', 'rightsizingRds3'],
  reserved_instance: ['reservedInstance1', 'reservedInstance2', 'reservedInstance3'],
  savings_plan_opportunity: ['savingsPlan1', 'savingsPlan2', 'savingsPlan3'],
  inactive_iam_user: ['inactiveIamUser1', 'inactiveIamUser2', 'inactiveIamUser3'],
  s3_intelligent_tiering: ['s3Tiering1', 's3Tiering2'],
}

const GENERIC_ACTION_STEPS = ['generic1', 'generic2']

function getActionSteps(recType: string): string[] {
  return ACTION_STEPS[recType] ?? GENERIC_ACTION_STEPS
}

function formatTimestamp(language: string, value?: string | null) {
  if (!value) return '—'

  const parsed = new Date(value)
  if (Number.isNaN(parsed.getTime())) return '—'

  return parsed.toLocaleString(language)
}

function FindingAsset({ rec, detail = false }: { rec: Recommendation; detail?: boolean }) {
  const { t } = useTranslation()
  if (!rec.resource_uuid) return detail && rec.cloud_resource_id ? <p className="text-sm text-muted">{t('attribution.noAsset')}</p> : null
  const cost = rec.attributed_cost
  const target = new URLSearchParams({type: rec.resource_type || '', q: rec.cloud_resource_id || '', cloud_account_id: rec.cloud_account_id || ''})
  return <dl className="mt-2 flex flex-wrap gap-x-6 gap-y-1 text-xs">
    <div><dt className="text-muted">{t('storage.account')}</dt><dd>{rec.account_name}</dd></div>
    <div><dt className="text-muted">{t('storage.team')}</dt><dd><ResourceTeam asset={rec} detail={detail} /></dd></div>
    {cost && <div><dt className="text-muted">{t('attribution.last30')}</dt>
      <dd>{billedAmount(cost.recent, cost.currency, t('attribution.noBill'))}</dd></div>}
    {detail && <div><dt className="text-muted">{t('recommendations.resource')}</dt>
      <dd><Link className="text-link" to={'/resources?' + target}>{rec.resource_name || rec.cloud_resource_id}</Link></dd></div>}
  </dl>
}
function RecModal({
  rec,
  onDismiss,
  onReactivate,
  onApply,
  onVerify,
  onClose,
  currency,
  isBusy,
}: {
  rec: Recommendation
  onDismiss: () => void
  onReactivate: () => void
  onApply: () => void
  onVerify: () => void
  onClose: () => void
  isBusy: boolean
  currency: string
}) {
  const fmt = (value: number) => fmtMoney(value, currency)
  const { t, i18n } = useTranslation()
  const steps = getActionSteps(rec.rec_type).map((k) => t(`recommendations.actionStep.${k}`))
  return (
    <NativeDialog className="items-center justify-center p-4" label={recommendationTitle(t, rec)} onClose={onClose}>
      <div className="dialog-panel w-full max-w-lg">
        <div className="p-5 border-b border-edge flex items-start justify-between">
          <div>
            <div className="flex items-center gap-2 mb-1">
              <span className={`px-2 py-0.5 rounded-full text-xs font-medium ${STATUS_COLORS[rec.status] ?? STATUS_COLORS.active}`}>
                {t(`recStatus.${rec.status}`, { defaultValue: rec.status })}
              </span>
              <span className="text-xs text-muted uppercase">
                {recommendationType(t, rec.rec_type)}
              </span>
            </div>
            <h3 className="text-lg font-semibold text-primary">{recommendationTitle(t, rec)}</h3>
          </div>
          <Button variant="ghost" shape="square" onClick={onClose} aria-label={t('common.close')} className="ml-4">✕</Button>
        </div>

        <div className="p-5 space-y-4">
          <p className="text-secondary text-sm">{recommendationDescription(t, rec)}</p>
          <FindingAsset rec={rec} detail />

          <div className="grid grid-cols-2 gap-4">
            <div className="bg-subtle/60 rounded-lg p-3">
              <p className="text-xs text-muted mb-1">{t('recommendations.monthlyCost')}</p>
              <p className="text-primary font-semibold">{fmt(rec.current_monthly_cost)}</p>
            </div>
            <div className="bg-success/10 border border-success/25 rounded-lg p-3">
              <p className="text-xs text-muted mb-1">{t('recommendations.potentialSavings')}</p>
              <p className="text-success font-semibold">{t('pools.perMonth', { amount: fmt(rec.potential_savings) })}</p>
            </div>
          </div>

          {rec.cloud_resource_id && (
            <div className="bg-subtle/40 rounded-lg px-3 py-2">
              <span className="text-xs text-muted">{t('recommendations.resource')}</span>
              <span className="text-xs text-secondary font-mono">{rec.cloud_resource_id}</span>
            </div>
          )}

          {rec.status === 'dismissed' && (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div className="bg-subtle/40 rounded-lg px-3 py-3">
                <p className="text-xs text-muted mb-1">{t('recommendations.dismissedAt')}</p>
                <p className="text-sm text-primary">{formatTimestamp(i18n.language, rec.dismissed_at)}</p>
              </div>
              <div className="bg-subtle/40 rounded-lg px-3 py-3">
                <p className="text-xs text-muted mb-1">{t('recommendations.dismissReason')}</p>
                <p className="text-sm text-primary">{rec.dismiss_reason || t('recommendations.noReasonRecorded')}</p>
              </div>
            </div>
          )}

          <div>
            <h4 className="text-primary font-medium text-sm mb-2">{t('recommendations.recommendedActions')}</h4>
            <ol className="space-y-2">
              {steps.map((step, i) => (
                <li key={i} className="flex gap-2 text-sm text-secondary">
                  <span className="text-info font-medium flex-shrink-0">{i + 1}.</span>
                  <span>{step}</span>
                </li>
              ))}
            </ol>
          </div>
        </div>

        <div className="flex gap-3 p-5 border-t border-edge">
          {rec.local_access !== false && rec.status === 'active' && (
            <>
              <Button
                variant="primary"
                onClick={onApply}
                disabled={isBusy}
              >
                {t('recommendations.apply')}
              </Button>
              <Button
                onClick={onDismiss}
                disabled={isBusy}
              >
                {t('recommendations.dismiss')}
              </Button>
            </>
          )}
          {rec.local_access !== false && rec.status === 'applied' && (
            <Button
              variant="primary"
              onClick={onVerify}
              disabled={isBusy}
            >
              {t('recommendations.verifySavings')}
            </Button>
          )}
          {rec.local_access !== false && rec.status === 'dismissed' && (
            <Button
              variant="primary"
              onClick={onReactivate}
              disabled={isBusy}
            >
              {t('recommendations.restore')}
            </Button>
          )}
          <Button
            variant="primary"
            onClick={onClose}
            className="ml-auto"
          >
            {t('recommendations.close')}
          </Button>
        </div>
      </div>
    </NativeDialog>
  )
}

export default function Recommendations() {
  const [params] = useSearchParams()
  const scope = useResourceScope(params.get('cloud_account_id') || '')
  const currency = scope.currency
  const fmt = (value: number) => fmtMoney(value, currency)
  const { t, i18n } = useTranslation()
  const queryClient = useQueryClient()
  const location = useLocation()
  const navigate = useNavigate()
  const { currentOrg } = useOrgStore()
  const orgId = currentOrg?.id
  const [activeCategory, setActiveCategory] = useState<Category>('all')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [searchText, setSearchText] = useState(params.get('q') || '')
  const [assetType, setAssetType] = useState(params.get('type') || '')
  const scopeBase = scope.workspace ? `/workspaces/${scope.workspace.id}` : `/orgs/${orgId}`

  const isArchiveView = location.pathname.endsWith('/archived')
  const deferredSearch = useDeferredValue(searchText.trim())

  const status = isArchiveView ? 'dismissed' : 'active'
  const category = isArchiveView ? 'all' : activeCategory
  const listScope = ['recommendations', scopeBase, scope.workspace?.visibilityRevision, scope.account, currency, status]
  const { query, rows, page, totalPages, setPage, setPerPage } =
    usePagination<Recommendation, RecommendationPageMeta>(
      [...listScope, assetType, deferredSearch, category],
      async (p, pp, signal) => {
        const result = await paginatedGet<Recommendation, RecommendationPageMeta>(`${scopeBase}/recommendations`, {
          category, status, page: p, per_page: pp,
          ...(scope.workspace ? { cloud_account_id: scope.account || undefined, currency } : {}),
          resource_type: assetType || undefined,
          search: deferredSearch || undefined,
        }, signal)
        return { ...result, meta: { ...result.meta, displayedCategory: category } }
      },
      { defaultPerPage: 50, enabled: scope.workspace ? scope.accounts.length > 0 : !!orgId, retainWithin: listScope },
    )
  const isLoading = query.isLoading || !!scope.workspace && scope.query.isPending
  const responseMeta = query.data?.meta
  const isError = query.isError || !!scope.workspace && scope.query.isError ||
    (!!responseMeta && !responseMeta.categories?.all)
  const accessRequired = !!scope.workspace && scope.query.isSuccess && !scope.accounts.length
  const meta = isError || accessRequired ? undefined : responseMeta
  const selectedRec = !isError && !accessRequired && !query.isPlaceholderData
    ? rows.find(rec => rec.id === selectedId) : undefined
  const displayedCategory = meta?.displayedCategory ?? category
  const totals = meta?.categories[displayedCategory]
  const categories = CATEGORIES.filter(cat =>
    cat.key !== 'other' || cat.key === category || (meta?.categories.other?.count ?? 0) > 0)
  // A dismissal or restore can remove the last row on the current page.
  const pastLastPage = !!meta && !query.isPlaceholderData && page > totalPages
  useEffect(() => {
    if (pastLastPage) setPage(totalPages)
  }, [pastLastPage, totalPages, setPage])

  const actionOrg = (id: string) => rows.find(rec => rec.id === id)?.organization_id || orgId
  const applyMutation = useMutation({
    mutationFn: (recId: string) => api.post(`/orgs/${actionOrg(recId)}/recommendations/${recId}/apply`),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['recommendations'] }),
  })

  const verifyMutation = useMutation({
    mutationFn: (recId: string) => {
      const actual = window.prompt(t('recommendations.actualSavingsPrompt', { currency }), '0')
      if (actual === null) return Promise.reject(new Error('cancelled'))
      return api.post(`/orgs/${actionOrg(recId)}/recommendations/${recId}/verify`, {
        actual_savings: Number(actual) || 0,
      })
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['recommendations'] }),
  })

  const dismissMutation = useMutation({
    mutationFn: (recId: string) =>
      api.post(`/orgs/${actionOrg(recId)}/recommendations/${recId}/dismiss`, {}),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['recommendations'] })
      queryClient.invalidateQueries({ queryKey: ['dashboard', orgId] })
      setSelectedId(null)
    },
  })

  const reactivateMutation = useMutation({
    mutationFn: (recId: string) =>
      api.post(`/orgs/${actionOrg(recId)}/recommendations/${recId}/reactivate`, {}),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['recommendations'] })
      queryClient.invalidateQueries({ queryKey: ['dashboard', orgId] })
      setSelectedId(null)
    },
  })

  const runMutation = useMutation({
    mutationFn: () => api.post(`/orgs/${orgId}/recommendations/run`, {}),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['recommendations'] })
    },
  })

  const mutationBusy = dismissMutation.isPending || reactivateMutation.isPending

  return (
    <div>
      <div className="page-header">
        <div>
          <h1 className="page-title">{t('recommendations.title')}</h1>
          <p className="text-sm text-secondary mt-1">
            {isArchiveView ? t('recommendations.subtitleArchived') : t('recommendations.subtitleActive')}
          </p>
        </div>
        <div className="flex items-center gap-3">
          <div className="segmented-control">
            <button
              onClick={() => navigate('/recommendations' + location.search)}
              className="segment" aria-pressed={!isArchiveView}
            >
              {t('recStatus.active')}
            </button>
            <button
              onClick={() => navigate('/recommendations/archived' + location.search)}
              className="segment" aria-pressed={isArchiveView}
            >
              {t('recommendations.tabArchived')}
            </button>
          </div>
          {!isArchiveView && scope.workspace && orgId && <Link className="text-link" to={'/recommendations?org=' + orgId}>{t('attribution.manageFindings')}</Link>}
          {!isArchiveView && !scope.workspace && (
            <Button
              variant="primary"
              onClick={() => runMutation.mutate()}
              disabled={runMutation.isPending}
            >
              {runMutation.isPending ? t('recommendations.running') : t('recommendations.runEngine')}
            </Button>
          )}
        </div>
      </div>

      <div className="mb-5 flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
        <div className="flex flex-wrap items-end gap-3">
          <ResourceAccountFilter scope={scope} />
          <SelectField label={t('common.type')} value={assetType} onValueChange={setAssetType}
            items={[{value:'',label:t('resources.allTypes')},...CLOUD_RESOURCE_TYPES.map(value => ({value,label:t('resType.'+value,{defaultValue:value})}))]} />
        </div>
        <div className="relative max-w-md w-full">
          <Input
            aria-label={isArchiveView ? t('recommendations.searchArchived') : t('recommendations.searchActive')}
            value={searchText}
            onChange={(e) => setSearchText(e.target.value)}
            placeholder={isArchiveView ? t('recommendations.searchArchived') : t('recommendations.searchActive')}
            className="w-full"
          />
        </div>
        {isArchiveView && (
          <p className="text-xs text-muted">
            {t('recommendations.restoreWarning')}
          </p>
        )}
      </div>

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-4 mb-6" aria-busy={isLoading || query.isPlaceholderData}>
        <div className="bg-surface border border-edge rounded-xl p-4 text-center">
          <p className="text-xs text-secondary mb-1">{t(isArchiveView ? 'recommendations.tabArchived' : 'recStatus.active')}</p>
          <p className="text-2xl font-semibold text-primary">{meta?.total ?? '—'}</p>
        </div>
        <div className="bg-surface border border-edge rounded-xl p-4 text-center">
          <p className="text-xs text-secondary mb-1">{t(isArchiveView ? 'recommendations.recoverableSavings' : 'recommendations.potentialSavings')}</p>
          <p className="text-2xl font-semibold text-success">
            {meta ? t('pools.perMonth', { amount: fmt(totals?.potential_savings ?? 0) }) : '—'}
          </p>
        </div>
        <div className="bg-surface border border-edge rounded-xl p-4 text-center">
          <p className="text-xs text-secondary mb-1">{t(isArchiveView ? 'recommendations.lastDismissed' : 'recommendations.currentCostAffected')}</p>
          {isArchiveView
            ? <p className="text-sm font-semibold text-primary">{formatTimestamp(i18n.language, totals?.latest_dismissed_at)}</p>
            : <p className="text-2xl font-semibold text-primary">
                {meta ? t('pools.perMonth', { amount: fmt(totals?.current_monthly_cost ?? 0) }) : '—'}
              </p>}
        </div>
      </div>

      {isError && (
        <div role="alert" className="mb-4 p-3 rounded-lg bg-warning/10 border border-warning/25 text-warning text-sm">
          {t('recommendations.loadFailed')}{' '}
          <Button size="sm" onClick={() => void (scope.workspace && scope.query.isError ? scope.query.refetch() : query.refetch())}>
            {t('dashboard.retry')}
          </Button>
        </div>
      )}

      {/* Category tabs */}
      {!isArchiveView && (
        <div className="flex gap-1 flex-wrap mb-4">
          {categories.map((cat) => {
            const count = meta ? meta.categories[cat.key]?.count ?? 0 : '—'
            const label = t(`recCategory.${cat.key}`, { defaultValue: cat.label })
            return (
              <button
                key={cat.key}
                type="button"
                aria-pressed={activeCategory === cat.key}
                aria-label={`${label} ${count}`}
                onClick={() => setActiveCategory(cat.key)}
                className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-sm font-medium transition-colors ${
                  activeCategory === cat.key
                    ? 'bg-accent text-on-accent'
                    : 'bg-subtle text-secondary hover:text-primary'
                }`}
              >
                <span aria-hidden="true">{cat.icon}</span>
                <span>{label}</span>
                <span
                  className={`text-xs px-1.5 py-0.5 rounded-full ${
                    activeCategory === cat.key ? 'bg-accent text-on-accent' : 'bg-emphasis text-secondary'
                  }`}
                >
                  {count}
                </span>
              </button>
            )
          })}
        </div>
      )}

      {/* Savings breakdown by category */}
      {!isArchiveView && meta && (
        <div className="bg-surface border border-edge rounded-xl p-4 mb-5">
          <div className="flex items-center justify-between mb-2">
            <span className="text-xs text-secondary">
              {t('recommendations.showingCount', { shown: rows.length, count: meta.total })}
            </span>
            <span className="text-sm font-semibold text-success">
              {t('recommendations.totalPotentialSavings', { amount: fmt(totals?.potential_savings ?? 0) })}
            </span>
          </div>
          {displayedCategory === 'all' && <div className="flex flex-wrap gap-3 text-xs text-muted">
            {categories.map(cat => {
              const savings = meta.categories[cat.key]?.potential_savings ?? 0
              if (cat.key === 'all' || savings <= 0) return null
              return <span key={cat.key}>
                {cat.icon} {t(`recCategory.${cat.key}`, { defaultValue: cat.label })}{' '}
                <span className="text-success/80">{fmt(savings)}</span>
              </span>
            })}
          </div>}
        </div>
      )}

      <UpdatingResults updating={query.isPlaceholderData}>
      {isError ? null : isLoading || pastLastPage ? (
        <div className="text-muted text-sm">{t('common.loading')}</div>
      ) : accessRequired || rows.length === 0 ? (
        <div className="bg-surface border border-edge rounded-xl px-5 py-8 text-center text-muted text-sm">
          {accessRequired
            ? t('ws.expenseAccessRequired')
            : !isArchiveView && !(meta?.categories.all?.count)
              ? t('recommendations.noActive')
              : isArchiveView
                ? t('recommendations.noArchivedMatch')
                : t('recommendations.noCategory')}
        </div>
      ) : (
        <div className="space-y-3">
          {rows.map((rec) => (
            <div
              key={rec.id}
              className="bg-surface border border-edge rounded-xl p-5 cursor-pointer hover:border-strong transition-colors"
              onClick={event => {
                event.currentTarget.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')?.focus()
                setSelectedId(rec.id)
              }}
            >
              <div className="flex flex-col sm:flex-row items-start justify-between gap-4">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2 mb-1">
                    <span className={`px-2 py-0.5 rounded-full text-xs font-medium ${STATUS_COLORS[rec.status] ?? STATUS_COLORS.active}`}>
                      {t(`recStatus.${rec.status}`, { defaultValue: rec.status })}
                    </span>
                    <span className="text-xs text-muted uppercase">
                      {recommendationType(t, rec.rec_type)}
                    </span>
                  </div>
                  <h3 className="font-semibold text-primary">
                    <button type="button" className="text-left" aria-haspopup="dialog">{recommendationTitle(t, rec)}</button>
                  </h3>
                  <FindingAsset rec={rec} />
                  <p className="text-sm text-secondary mt-1 line-clamp-2">{recommendationDescription(t, rec)}</p>
                  {rec.status === 'dismissed' && (
                    <div className="mt-3 flex flex-wrap gap-3 text-xs text-muted">
                      <span>{t('recommendations.dismissedAtLabel', { date: formatTimestamp(i18n.language, rec.dismissed_at) })}</span>
                      <span>{t('recommendations.reasonLabel', { reason: rec.dismiss_reason || t('recommendations.noReasonRecorded') })}</span>
                    </div>
                  )}
                </div>
                <div className="flex w-full sm:w-auto sm:flex-col items-center sm:items-end justify-between gap-2 flex-shrink-0">
                  <div className="text-left sm:text-right">
                    <p className="text-xs text-muted">{t('recommendations.potentialSavings')}</p>
                    <p className="text-lg font-bold text-success">{t('pools.perMonth', { amount: fmt(rec.potential_savings) })}</p>
                    <p className="text-xs text-muted mt-0.5">
                      {t('recommendations.currentCost', { amount: fmt(rec.current_monthly_cost) })}
                    </p>
                  </div>
                  {rec.local_access !== false && rec.status === 'active' && (
                    <Button
                      onClick={(e) => { e.stopPropagation(); dismissMutation.mutate(rec.id) }}
                      disabled={mutationBusy}
                    >
                      {t('recommendations.dismiss')}
                    </Button>
                  )}
                  {rec.local_access !== false && rec.status === 'dismissed' && (
                    <Button
                      variant="primary" size="sm"
                      onClick={(e) => { e.stopPropagation(); reactivateMutation.mutate(rec.id) }}
                      disabled={mutationBusy}
                    >
                      {t('recommendations.restore')}
                    </Button>
                  )}
                </div>
              </div>
            </div>
          ))}
        </div>
      )}

      </UpdatingResults>

      {meta && !pastLastPage && <PaginationBar
        page={meta.page}
        totalPages={totalPages}
        total={meta.total}
        perPage={meta.per_page}
        onPageChange={setPage}
        onPerPageChange={setPerPage}
      />}

      {/* Detail modal */}
      {selectedRec && (
        <RecModal
          rec={selectedRec}
          currency={currency}
          onDismiss={() => dismissMutation.mutate(selectedRec.id)}
          onReactivate={() => reactivateMutation.mutate(selectedRec.id)}
          onApply={() => applyMutation.mutate(selectedRec.id)}
          onVerify={() => verifyMutation.mutate(selectedRec.id)}
          onClose={() => setSelectedId(null)}
          isBusy={mutationBusy || applyMutation.isPending || verifyMutation.isPending}
        />
      )}
    </div>
  )
}
