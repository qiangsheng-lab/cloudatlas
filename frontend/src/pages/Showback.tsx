import { Button } from '@cloudflare/kumo/components/button'
import { useState } from 'react'
import { Input } from '@cloudflare/kumo/components/input'
import { MetricCard } from '../components/shared/MetricCard'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { Link, useSearchParams } from 'react-router-dom'
import { fmtMoney } from '../lib/format'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import { billingDateRange } from '../lib/billingDates'
import { AssignmentRules } from '../features/showback/AssignmentRules'
import { SettlementPanel } from '../features/showback/SettlementPanel'
import type { LedgerReport } from '../features/showback/ledger'
import { ReportQueryState } from '../components/shared/ReportQueryState'

function BucketRow({
  name,
  subtitle,
  cost,
  resourceCount,
  pct,
  currency,
}: {
  name: string
  subtitle?: string | null
  cost: number
  resourceCount: number
  pct: number
  currency: string
}) {
  const { t } = useTranslation()
  return (
    <div className="py-3 border-b border-edge last:border-0">
      <div className="flex items-start justify-between gap-4 mb-2">
        <div className="min-w-0">
          <p className="text-sm font-medium text-primary truncate">{name}</p>
          {subtitle && <p className="text-xs text-muted mt-0.5 line-clamp-2">{subtitle}</p>}
        </div>
        <div className="text-right flex-shrink-0">
          <p className="text-sm font-semibold text-primary">{fmtMoney(cost, currency)}</p>
          <p className="text-xs text-muted">{t('showback.resourcesCount', { count: resourceCount })}</p>
        </div>
      </div>
      <div className="h-2 rounded-full bg-subtle overflow-hidden">
        <div
          className="h-full rounded-full bg-accent"
          style={{ width: `${Math.max(0, Math.min(100, pct))}%` }}
        />
      </div>
      <div className="mt-1 flex justify-end text-xs text-muted">{pct.toFixed(1)}%</div>
    </div>
  )
}

export default function Showback() {
  const { t } = useTranslation()
  const { currentOrg } = useOrgStore()
  if (!currentOrg) return <div className="empty-state">{t('showback.noOrg')}</div>
  return <OrganizationShowback key={currentOrg.id} orgId={currentOrg.id} />
}

function OrganizationShowback({ orgId }: { orgId: string }) {
  const { t } = useTranslation()
  const [params, setParams] = useSearchParams()
  const month = params.get('month') || ''
  const version = month ? params.get('version') || '' : ''
  const [rulesOpen, setRulesOpen] = useState(false)
  const query = useQuery({
    queryKey: ['showback', orgId, month, version],
    queryFn: async ({ signal }) => {
      const result = await api.get<{ data: LedgerReport }>(`/orgs/${orgId}/showback`, {
        params: { month: month || undefined, version: version || undefined }, signal,
      })
      return result.data.data
    },
  })
  function select(period: string, revision = '') {
    setParams(previous => {
      const next = new URLSearchParams(previous)
      if (period) next.set('month', period)
      else next.delete('month')
      if (period && revision) next.set('version', revision)
      else next.delete('version')
      return next
    })
  }
  return <div className="space-y-5">
    <header className="page-header">
      <div><h1 className="page-title">{t('showback.title')}</h1><p className="page-description">{t('showbackLedger.description')}</p></div>
      <Button onClick={() => void query.refetch()} disabled={query.isFetching}>{t(query.isFetching ? 'showback.refreshing' : 'showback.refresh')}</Button>
    </header>
    <PeriodPicker key={month} month={month} select={select} />
    <ReportQueryState query={query} errorMessage={t('showback.loadFailed')}>
      {query.data && <>
        {month && <SettlementPanel key={month + '/' + version} orgId={orgId} month={month} version={version}
          report={query.data} selectVersion={v => select(month, v)} />}
        <ReportBody report={query.data} />
        {query.data.can_manage && !version && <div>
          <Button aria-expanded={rulesOpen} onClick={() => setRulesOpen(!rulesOpen)}>{t('showbackLedger.manageRules')}</Button>
          {rulesOpen && <div className="mt-3"><AssignmentRules orgId={orgId} /></div>}
        </div>}
      </>}
    </ReportQueryState>
  </div>
}

function PeriodPicker({ month, select }: { month: string; select: (period: string) => void }) {
  const { t } = useTranslation()
  const [draft, setDraft] = useState(month || billingDateRange(null).endDate.slice(0, 7))
  return <form className="flex flex-wrap items-end gap-3" onSubmit={e => { e.preventDefault(); select(draft) }}>
    <Input label={t('showbackLedger.month')} type="month" placeholder="YYYY-MM" pattern="[0-9]{4}-(0[1-9]|1[0-2])"
      required value={draft} onChange={e => setDraft(e.target.value)} />
    <Button type="submit" disabled={!draft}>{t('showbackLedger.viewMonth')}</Button>
    <Button type="button" aria-pressed={!month} onClick={() => select('')}>{t('showbackLedger.rolling')}</Button>
  </form>
}

function ReportBody({ report }: { report: LedgerReport }) {
  const { t } = useTranslation()
  const allocatedPct = report.total_cost !== 0 ? 100 - report.unallocated_pct : null

  return (
    <div>
      <div className="grid grid-cols-2 xl:grid-cols-4 gap-4 mb-6">
        <MetricCard
          label={t('showback.totalSpend')}
          value={fmtMoney(report.total_cost, report.currency)}
          detail={report.start_date && report.end_date ? `${report.start_date} – ${report.end_date}` : t('showback.periodDays', { days: report.period_days })}
        />
        <MetricCard
          label={t('showback.allocated')}
          value={allocatedPct === null ? '—' : `${allocatedPct.toFixed(1)}%`}
          detail={t('showback.allocatedDetail')}
        />
        <MetricCard
          label={t('showback.unallocatedCost')}
          value={fmtMoney(report.unallocated_cost, report.currency)}
          detail={t('showback.unallocatedDetail', { pct: report.unallocated_pct.toFixed(1) })}
        />
        <MetricCard
          label={t('showback.currency')}
          value={report.currency}
          detail={t('showback.currencyDetail')}
        />
      </div>

      <div className="mb-5 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-edge bg-subtle p-4 text-sm">
        <p className="text-secondary">{t('showback.centerUnallocated', { cost: fmtMoney(report.cost_center_unallocated_cost, report.currency) })}</p>
        <Link to="/help?article=allocation" className="text-link">{t('showback.rules')}</Link>
      </div>
      {report.ambiguous_resources > 0 && <div role="alert" className="mb-4 rounded-lg bg-warning/10 p-4 text-sm text-warning">{t('showback.ambiguous', { count: report.ambiguous_resources, cost: fmtMoney(report.ambiguous_cost, report.currency) })}</div>}
      {report.excluded_currency_rows > 0 && <div role="alert" className="mb-4 rounded-lg bg-warning/10 p-4 text-sm text-warning">{t('flow.currencyWarning', { count: report.excluded_currency_rows, currency: report.currency })}</div>}
      <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
        <section className="bg-surface border border-edge rounded-xl p-5">
          <div className="flex items-center justify-between mb-4">
            <div>
              <h3 className="text-sm font-semibold text-primary">{t('showback.byPool')}</h3>
              <p className="text-xs text-muted mt-0.5">
                {t('showback.byPoolSubtitle')}
              </p>
            </div>
            <span className="text-xs text-muted">{t('showback.bucketCount', { count: report.by_pool.length })}</span>
          </div>

          {report.by_pool.length === 0 ? (
            <div className="text-sm text-muted py-8">{t('showback.noPoolAllocations')}</div>
          ) : (
            <div>
              {report.by_pool.map((bucket) => (
                <BucketRow
                  key={bucket.pool_id ?? bucket.pool_name}
                  name={bucket.pool_name}
                  subtitle={bucket.pool_description}
                  cost={bucket.cost}
                  resourceCount={bucket.resource_count}
                  pct={bucket.allocation_pct}
                  currency={report.currency}
                />
              ))}
            </div>
          )}
        </section>

        <section className="bg-surface border border-edge rounded-xl p-5">
          <div className="flex items-center justify-between mb-4">
            <div>
              <h3 className="text-sm font-semibold text-primary">{t('showback.byCostCenter')}</h3>
              <p className="text-xs text-muted mt-0.5">
                {t('showback.byCostCenterSubtitle')}
              </p>
            </div>
            <span className="text-xs text-muted">{t('showback.bucketCount', { count: report.by_cost_center.length })}</span>
          </div>

          {report.by_cost_center.length === 0 ? (
            <div className="text-sm text-muted py-8">{t('showback.noCostCenterAllocations')}</div>
          ) : (
            <div>
              {report.by_cost_center.map((bucket) => (
                <BucketRow
                  key={bucket.cost_center_id ?? bucket.cost_center_code}
                  name={bucket.cost_center_name}
                  subtitle={bucket.cost_center_code || undefined}
                  cost={bucket.cost}
                  resourceCount={bucket.resource_count}
                  pct={bucket.allocation_pct}
                  currency={report.currency}
                />
              ))}
            </div>
          )}
        </section>
      </div>
    </div>
  )
}
