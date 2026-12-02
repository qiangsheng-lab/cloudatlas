import { BudgetAlertForm } from '../features/budgets/BudgetAlertForm'
import { Button } from '@cloudflare/kumo/components/button'
import { useMoneyFormatter } from '../lib/format'
import { useState } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import api, { paginatedGet } from '../lib/api'
import { budgetAlertMessage } from '../lib/systemMessages'
import { usePagination } from '../lib/hooks/usePagination'
import PaginationBar from '../components/PaginationBar'
import { useOrgStore } from '../store/orgStore'
import type { AlertEvaluationSummary, BudgetAlert, Pool } from '../types'

function AlertCard({
  alert,
  onDelete,
  isDeleting,
}: {
  alert: BudgetAlert
  onDelete: () => void
  isDeleting: boolean
}) {
  const fmt = useMoneyFormatter()
  const { t } = useTranslation()
  return (
    <div className="flex items-center justify-between py-3 border-b border-edge last:border-0">
      <div className="flex items-center gap-3">
        <span className="text-warning text-lg">⚡</span>
        <div>
          <p className="text-sm text-primary">
            {t('alerts.alertAt', {
              value:
                alert.alert_type.toLowerCase() === 'absolute'
                  ? fmt(alert.threshold, alert.currency)
                  : `${alert.threshold}%`,
            })}
          </p>
          <p className="text-xs text-muted">{alert.budget_name}</p>
          {alert.description && (
            <p className="text-xs text-muted mt-0.5">{alert.description}</p>
          )}
        </div>
        <span
          className={`ml-2 px-2 py-0.5 rounded-full text-xs font-medium ${
            alert.alert_type.toLowerCase() === 'absolute'
              ? 'bg-info/10 text-info'
              : 'bg-violet/10 text-violet'
          }`}
        >
          {t(`status.${alert.alert_type}`, { defaultValue: alert.alert_type })}
        </span>
        {!alert.is_active && (
          <span className="px-2 py-0.5 rounded-full text-xs bg-emphasis text-secondary">
            {t('common.inactive')}
          </span>
        )}
      </div>
      <button
        onClick={onDelete}
        disabled={isDeleting}
        className="text-danger hover:text-danger text-xs disabled:opacity-50"
      >
        {t('common.delete')}
      </button>
    </div>
  )
}

export default function Alerts() {
  const fmt = useMoneyFormatter()
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const { currentOrg } = useOrgStore()
  const orgId = currentOrg?.id

  const [showModal, setShowModal] = useState(false)
  const [evaluationSummary, setEvaluationSummary] = useState<AlertEvaluationSummary | null>(null)

  const { query: alertsQuery, rows: alerts, page, perPage, totalPages, setPage, setPerPage } =
    usePagination<BudgetAlert>(
      ['alerts', orgId],
      (p, pp) => paginatedGet<BudgetAlert>(`/orgs/${orgId}/alerts`, { page: p, per_page: pp }),
      { defaultPerPage: 50, enabled: !!orgId },
    )
  const { isLoading: alertsLoading, isError: alertsError } = alertsQuery

  const { data: pools = [] } = useQuery<Pool[]>({
    queryKey: ['pools', orgId],
    enabled: !!orgId,
    queryFn: async () => {
      const { data: res } = await api.get<{ data: Pool[] }>(`/orgs/${orgId}/pools`)
      return res.data ?? []
    },
  })

  const deleteMutation = useMutation({
    mutationFn: (id: string) => api.delete(`/orgs/${orgId}/alerts/${id}`),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['alerts', orgId] }),
  })

  const evaluateMutation = useMutation({
    mutationFn: () => api.post(`/orgs/${orgId}/alerts/evaluate`),
    onSuccess: (response) => {
      setEvaluationSummary(response.data.data ?? null)
      queryClient.invalidateQueries({ queryKey: ['alert-events', orgId] })
      queryClient.invalidateQueries({ queryKey: ['alerts', orgId] })
    },
  })

  // Group alerts by pool
  const alertsByPool: Map<string, BudgetAlert[]> = new Map()
  const noPoolAlerts: BudgetAlert[] = []

  for (const alert of alerts) {
    if (alert.pool_id) {
      const existing = alertsByPool.get(alert.pool_id) ?? []
      existing.push(alert)
      alertsByPool.set(alert.pool_id, existing)
    } else {
      noPoolAlerts.push(alert)
    }
  }

  return (
    <div>
      <div className="page-header">
        <h1 className="page-title">{t('alerts.title')}</h1>
        <div className="flex items-center gap-3">
          <Button
            onClick={() => evaluateMutation.mutate()}
            disabled={evaluateMutation.isPending}
          >
            {evaluateMutation.isPending ? t('alerts.evaluating') : t('alerts.evaluateNow')}
          </Button>
          <Button
            variant="primary"
            onClick={() => setShowModal(true)}
          >
            {t('alerts.newAlert')}
          </Button>
        </div>
      </div>

      {evaluateMutation.isError && <p role="alert" className="text-danger">{t('budgetFix.evaluateFailed')}</p>}
      {evaluationSummary && (
        <div className="mb-5 bg-surface border border-edge rounded-xl p-4">
          <div className="flex flex-wrap items-center gap-4 justify-between">
            <div>
              <p className="text-sm font-medium text-primary">{t('alerts.latestEvaluation')}</p>
              <p className="text-xs text-muted mt-0.5">
                {t('alerts.evaluationResult', {
                  evaluated: evaluationSummary.evaluated,
                  triggered: evaluationSummary.triggered,
                })}
              </p>
            </div>
            <span className="px-2 py-0.5 rounded-full text-xs bg-accent-soft/40 text-accent">
              {t('alerts.newEvents', { count: evaluationSummary.triggered })}
            </span>
          </div>

          {evaluationSummary.events.length > 0 ? (
            <div className="mt-4 space-y-2">
              {evaluationSummary.events.slice(0, 3).map((event) => (
                <div key={event.event_id} className="rounded-lg bg-canvas/60 border border-edge px-3 py-2">
                  <div className="flex items-start justify-between gap-4">
                    <div>
                      <p className="text-sm text-primary">{budgetAlertMessage(t, event.message)}</p>
                      <p className="text-xs text-muted mt-0.5">
                        {t('alerts.thresholdActual', {
                          threshold: fmt(event.threshold, event.currency),
                          actual: fmt(event.actual, event.currency),
                        })}
                      </p>
                    </div>
                    <span className="text-xs text-secondary flex-shrink-0 uppercase">
                      {t(`status.${event.alert_type}`, { defaultValue: event.alert_type })}
                    </span>
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <p className="mt-3 text-sm text-muted">
              {t('budgetFix.noNewEpisodes', { active: evaluationSummary.breached ?? 0, recovered: evaluationSummary.recovered ?? 0 })}
            </p>
          )}
        </div>
      )}

      {alertsError && (
        <div className="mb-4 p-3 rounded-lg bg-warning/10 border border-warning/25 text-warning text-sm">
          {t('alerts.loadFailed')}
        </div>
      )}

      {alertsLoading ? (
        <div className="text-muted text-sm">{t('common.loading')}</div>
      ) : alerts.length === 0 ? (
        <div className="bg-surface border border-edge rounded-xl px-5 py-8 text-center text-muted text-sm">
          {t('alerts.empty')}
        </div>
      ) : (
        <div className="space-y-4">
          {/* Alerts grouped by pool */}
          {Array.from(alertsByPool.entries()).map(([poolId, poolAlerts]) => {
            const pool = pools.find((p) => p.id === poolId)
            return (
              <div key={poolId} className="bg-surface border border-edge rounded-xl px-5 py-4">
                <div className="flex items-center gap-3 mb-1">
                  <h3 className="text-sm font-semibold text-primary">
                    🗂 {pool?.name ?? t('alerts.poolFallback', { id: poolId.slice(0, 8) })}
                  </h3>
                </div>
                <div>
                  {poolAlerts.map((alert) => (
                    <AlertCard
                      key={alert.id}
                      alert={alert}
                      onDelete={() => deleteMutation.mutate(alert.id)}
                      isDeleting={deleteMutation.isPending}
                    />
                  ))}
                </div>
              </div>
            )
          })}

          {/* Org-level alerts (no pool) */}
          {noPoolAlerts.length > 0 && (
            <div className="bg-surface border border-edge rounded-xl px-5 py-4">
              <h3 className="text-sm font-semibold text-primary mb-1">🏢 {t('alerts.orgLevel')}</h3>
              <div>
                {noPoolAlerts.map((alert) => (
                  <AlertCard
                    key={alert.id}
                    alert={alert}
                    onDelete={() => deleteMutation.mutate(alert.id)}
                    isDeleting={deleteMutation.isPending}
                  />
                ))}
              </div>
            </div>
          )}
        </div>
      )}

      <PaginationBar
        page={page}
        totalPages={totalPages}
        total={alertsQuery.data?.meta.total ?? 0}
        perPage={perPage}
        onPageChange={setPage}
        onPerPageChange={setPerPage}
      />

      {/* Create Alert Modal */}
      {showModal && orgId && <BudgetAlertForm orgId={orgId} key={orgId} onClose={() => setShowModal(false)} />}
    </div>
  )
}
