import { useState, type FormEvent } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import { billingDateRange } from '../../lib/billingDates'
import api from '../../lib/api'
import { AssignmentTable } from './AssignmentRules'
import { useAssignments, type LedgerReport, type Settlement } from './ledger'

// randomUUID requires a secure context; LAN-hosted consoles still have getRandomValues.
function newUuid(): string {
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID()
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 0x0f) | 0x40
  bytes[8] = (bytes[8] & 0x3f) | 0x80
  const hex = Array.from(bytes, (value) => value.toString(16).padStart(2, '0')).join('')
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join('-')
}

function adjustmentMoney(amount: number, currency: string) {
  return new Intl.NumberFormat(undefined, {
    style: 'currency', currency, minimumFractionDigits: 2, maximumFractionDigits: 6,
  }).format(amount)
}

function AdjustmentForm({ orgId, month, currency, version, onDone }: {
  orgId: string; month: string; currency: string; version: number; onDone: () => void
}) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const directory = useAssignments(orgId)
  const [id] = useState(() => newUuid())
  const [postingDate, setPostingDate] = useState(month + '-01')
  const [amount, setAmount] = useState('')
  const [center, setCenter] = useState('unassigned')
  const [related, setRelated] = useState('')
  const [reference, setReference] = useState('')
  const [reason, setReason] = useState('')
  const save = useMutation({
    mutationFn: () => api.post(`/orgs/${orgId}/showback/periods/${month}/adjustments`, {
      id, expected_version: version, posting_date: postingDate, currency, amount: amount.trim(),
      cost_center_id: center === 'unassigned' ? null : center, related_month: related || null,
      reference: reference.trim(), reason: reason.trim(),
    }),
    onSuccess: async () => {
      await cache.invalidateQueries({ queryKey: ['showback', orgId] })
      onDone()
    },
  })
  const today = billingDateRange(null).endDate
  const validAmount = /^[+-]?(?:0*\d{1,12}(?:\.\d{1,6})?|\.\d{1,6})$/.test(amount.trim()) && /[1-9]/.test(amount)
  const validDate = postingDate.startsWith(month + '-') && postingDate <= today
  const valid = validDate && (!related || related <= month) && validAmount && reference.trim() && reason.trim()
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (valid && !save.isPending) save.mutate()
  }
  return <ReportQueryState query={directory}>
    <form className="space-y-3 rounded-lg border border-edge p-4" onSubmit={submit}>
      <fieldset disabled={save.isPending} className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
        <Input label={t('showbackLedger.postingDate')} type="date" value={postingDate} min={month + '-01'} max={today} required
          onChange={e => setPostingDate(e.target.value)} />
        <Input label={t('showbackLedger.amount', { currency })} inputMode="decimal" value={amount} required
          description={t('showbackLedger.signedAmount')} onChange={e => setAmount(e.target.value)} />
        <SelectField label={t('showbackLedger.costCenter')} value={center} onValueChange={setCenter}
          items={[{ value: 'unassigned', label: t('showbackLedger.unassigned') },
            ...(directory.data?.cost_centers || []).map(c => ({ value: c.id, label: c.name }))]} />
        <Input label={t('showbackLedger.relatedMonth')} type="month" max={month} value={related} onChange={e => setRelated(e.target.value)} />
        <Input label={t('showbackLedger.reference')} value={reference} required onChange={e => setReference(e.target.value)} />
        <Input label={t('showbackLedger.reason')} value={reason} required onChange={e => setReason(e.target.value)} />
      </fieldset>
      {postingDate && !validDate && <p role="alert" className="text-danger">{t('showbackLedger.dateOutside')}</p>}
      {amount.trim() && !validAmount && <p className="text-danger">{t('showbackLedger.invalidAmount')}</p>}
      {save.isError && <p role="alert" className="text-danger">{t('showbackLedger.writeFailed')}</p>}
      <div className="flex gap-2">
        <Button type="submit" variant="primary" disabled={!valid || save.isPending}>{t('showbackLedger.post')}</Button>
        <Button type="button" disabled={save.isPending} onClick={onDone}>{t('common.cancel')}</Button>
      </div>
    </form>
  </ReportQueryState>
}

function PeriodActions({ orgId, month, settlement, currency }: {
  orgId: string; month: string; settlement: Settlement; currency: string
}) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const [action, setAction] = useState<'close' | 'reopen' | 'adjust' | null>(null)
  const [reason, setReason] = useState('')
  const currentMonth = billingDateRange(null).endDate.slice(0, 7)
  const save = useMutation({
    mutationFn: (mode: 'close' | 'reopen') => api.post(`/orgs/${orgId}/showback/periods/${month}/${mode}`, {
      expected_version: settlement.latest_version,
      ...(mode === 'reopen' ? { reason: reason.trim() } : {}),
    }),
    onSuccess: async () => {
      setAction(null)
      await cache.invalidateQueries({ queryKey: ['showback', orgId] })
    },
  })
  if (action === 'adjust') return <AdjustmentForm orgId={orgId} month={month} currency={currency}
    version={settlement.latest_version} onDone={() => setAction(null)} />
  if (action) return <form className="space-y-3 rounded-lg border border-edge p-4" onSubmit={event => {
    event.preventDefault()
    if (!save.isPending && (action === 'close' || reason.trim())) save.mutate(action)
  }}>
    <p>{t(action === 'close' ? 'showbackLedger.closePrompt' : 'showbackLedger.reopenPrompt', { month })}</p>
    {action === 'reopen' && <Input label={t('showbackLedger.reason')} required value={reason} onChange={e => setReason(e.target.value)} />}
    {save.isError && <p role="alert" className="text-danger">{t('showbackLedger.writeFailed')}</p>}
    <div className="flex gap-2">
      <Button type="submit" variant="primary" disabled={save.isPending || (action === 'reopen' && !reason.trim())}>{t('showbackLedger.confirm')}</Button>
      <Button type="button" disabled={save.isPending} onClick={() => { setAction(null); save.reset() }}>{t('common.cancel')}</Button>
    </div>
  </form>
  return <div className="flex flex-wrap gap-2">
    {settlement.status === 'closed' ? <Button onClick={() => setAction('reopen')}>{t('showbackLedger.reopen')}</Button> : <>
      {month < currentMonth && <Button onClick={() => setAction('close')}>{t('showbackLedger.close')}</Button>}
      {month <= currentMonth && <Button onClick={() => setAction('adjust')}>{t('showbackLedger.addAdjustment')}</Button>}
    </>}
  </div>
}

export function SettlementPanel({ orgId, month, report, version, selectVersion }: {
  orgId: string; month: string; report: LedgerReport; version: string; selectVersion: (v: string) => void
}) {
  const { t, i18n } = useTranslation()
  const settlement = report.settlement
  if (!settlement) return null
  const when = (value: string) => new Date(value).toLocaleString(i18n.language)
  return <section className="panel p-5 space-y-3">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <div><h2 className="panel-title">{t('showbackLedger.settlement', { month })}</h2>
        <p className="panel-caption">{t(settlement.status === 'open' ? 'showbackLedger.openStatus' : 'showbackLedger.closedStatus')}
          {report.rule_version && <> · {t('showbackLedger.ruleVersion', { version: report.rule_version })}</>}</p>
      </div>
      {settlement.versions.length > 0 && <SelectField label={t('showbackLedger.reportVersion')} value={version || 'current'}
        onValueChange={v => selectVersion(v === 'current' ? '' : v)}
        items={[{ value: 'current', label: t('showbackLedger.current') }, ...settlement.versions.map(v =>
          ({ value: String(v.version), label: t('showbackLedger.savedVersion', { version: v.version }) }))]} />}
    </div>
    {version && <p className="text-secondary" role="status">{t('showbackLedger.historical', { version })}</p>}
    {report.can_manage && !version && <PeriodActions key={settlement.status + ':' + settlement.latest_version} orgId={orgId}
      month={month} settlement={settlement} currency={report.currency} />}
    {!!settlement.versions.length && <details><summary className="cursor-pointer">{t('showbackLedger.versionHistory')}</summary>
      <ul className="space-y-2 pt-2 text-sm">{settlement.versions.map(v => <li key={v.version}>
        <strong>{t('showbackLedger.savedVersion', { version: v.version })}</strong>{' · '}
        {t('showbackLedger.closedAt', { time: when(v.closed_at), actor: v.closed_by })}
        {v.reopened_at && <p className="text-muted">{t('showbackLedger.reopenedAt', { time: when(v.reopened_at), reason: v.reopen_reason })}</p>}
      </li>)}</ul></details>}
    {!!report.assignment_revisions?.length && <details>
      <summary className="cursor-pointer">{t('showbackLedger.appliedRules')}</summary>
      <AssignmentTable rules={report.assignment_revisions} />
    </details>}
    <h3 className="text-sm font-semibold">{t('showbackLedger.adjustments', { total: adjustmentMoney(report.adjustment_total ?? 0, report.currency) })}</h3>
    {report.adjustments?.length ? <ul className="divide-y divide-edge">{report.adjustments.map(a =>
      <li key={a.id} className="py-2 text-sm break-words">
        <strong>{adjustmentMoney(Number(a.amount), a.currency)}</strong> · {a.posting_date} · {a.reference}
        <p>{a.reason}</p>
        {a.created_by && a.created_at && <p className="text-muted">{t('showbackLedger.recordedAt', { actor: a.created_by, time: when(a.created_at) })}</p>}
        <p className="text-muted">{a.cost_center_name || report.by_cost_center.find(c => c.cost_center_id === a.cost_center_id)?.cost_center_name ||
          a.cost_center_id || t('showbackLedger.unassigned')}
          {a.related_month && <> · {t('showbackLedger.forMonth', { month: a.related_month })}</>}</p>
      </li>)}</ul> : <p className="panel-caption">{t('showbackLedger.noAdjustments')}</p>}
  </section>
}
