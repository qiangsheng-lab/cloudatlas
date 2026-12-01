import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { NativeDialog } from '../../components/shared/NativeDialog'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import api from '../../lib/api'
import { fmtMoney } from '../../lib/format'

export interface BudgetRow {
  budget_id: string | null
  budget_name: string | null
  pool_id: string | null
  pool_name: string | null
  pool_type: string | null
  budget: number | null
  actual: number | null
  period: 'monthly' | 'quarterly' | 'annual'
  currency: string | null
  period_start: string
  period_end: string
  variance: number | null
  thresholds?: Array<{ alert_id: string; alert_type: 'percentage' | 'absolute'; threshold: number; threshold_amount: number; breached: boolean }>
  utilization_pct: number | null
  status: 'over_budget' | 'warning' | 'on_track' | 'no_budget'
}

export function BudgetThresholds({ row }: { row: BudgetRow }) {
  const { t } = useTranslation()
  const { currency } = row
  if (!currency || !row.thresholds?.length) return null
  return <div className="text-xs text-secondary">{t('alerts.threshold')} · {row.thresholds.map(rule => (
    rule.alert_type === 'percentage' ? rule.threshold + '%' : fmtMoney(rule.threshold_amount, currency)
  )).join(' / ')}</div>
}

export function useBudgetMatrix(orgId: string) {
  return useQuery({
    queryKey: ['budget-matrix', orgId], enabled: !!orgId,
    queryFn: async ({ signal }) => (await api.get<{ data: BudgetRow[] }>(`/orgs/${orgId}/pools/budget-matrix`, { signal })).data.data,
  })
}

export function BudgetAlertForm({ orgId, onClose }: { orgId: string; onClose: () => void }) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const budgets = useBudgetMatrix(orgId)
  const [id, setId] = useState('')
  const [kind, setKind] = useState<'percentage' | 'absolute'>('percentage')
  const [threshold, setThreshold] = useState('80')
  const [description, setDescription] = useState('')
  const available = (budgets.data ?? []).filter(
    (b): b is BudgetRow & { budget_id: string; budget: number; currency: string } =>
      !!b.budget_id && !!b.currency && b.budget != null && b.budget > 0,
  )
  const selected = available.find(b => b.budget_id === id)
  const create = useMutation({
    mutationFn: () => api.post(`/orgs/${orgId}/alerts`, { budget_id: id, alert_type: kind, threshold: Number(threshold), description }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['alerts', orgId] })
      onClose()
    },
  })
  return <NativeDialog className="items-center justify-center p-4" label={t('quotas.newAlertRule')} onClose={onClose}>
    <form className="dialog-panel relative p-6 w-full max-w-md space-y-4" onSubmit={e => { e.preventDefault(); if (selected) create.mutate() }}>
      <h2 className="panel-title">{t('quotas.newAlertRule')}</h2>
      <ReportQueryState query={budgets}>
        {available.length ? <SelectField label={t('budgetFix.budget')} value={id} onValueChange={setId} required
          items={[{ value: '', label: t('budgetFix.choose') }, ...available.map(b => ({
            value: b.budget_id, label: [b.budget_name, b.pool_name || t('alerts.orgLevelOption'), t('budgetFix.' + b.period), fmtMoney(b.budget, b.currency)].join(' · '),
          }))]} /> : <p className="text-secondary text-sm">{t('budgetFix.empty')}</p>}
      </ReportQueryState>
      {selected && <p className="text-sm text-secondary">{selected.period_start} – {selected.period_end}</p>}
      <fieldset>
        <legend className="text-sm text-secondary">{t('alerts.alertType')}</legend>
        <div className="flex gap-4">{(['percentage','absolute'] as const).map(value =>
          <label key={value} className="flex items-center gap-2">
            <input type="radio" name="alert_type" checked={value === kind} onChange={() => setKind(value)} />
            {t(value === 'absolute' ? 'alerts.typeAbsolute' : 'alerts.typePercentage')}
          </label>)}</div>
      </fieldset>
      <Input label={t('alerts.threshold') + (kind === 'percentage' ? ' (%)' : selected ? ' (' + selected.currency + ')' : '')}
        type="number" required min={0.0001} step={0.0001} max={kind === 'percentage' ? 100 : undefined}
        value={threshold} onChange={e => setThreshold(e.target.value)} />
      <Input label={t('common.description')} value={description} onChange={e => setDescription(e.target.value)} placeholder={t('alerts.descriptionPlaceholder')} />
      {create.isError && <p role="alert" className="text-danger">{t('alerts.createFailed')}</p>}
      <div className="flex gap-2">
        <Button type="button" onClick={onClose}>{t('common.cancel')}</Button>
        <Button type="submit" variant="primary" disabled={!selected || create.isPending || !threshold}>{t('alerts.createAlert')}</Button>
      </div>
    </form>
  </NativeDialog>
}
