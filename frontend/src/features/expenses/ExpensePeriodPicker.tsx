import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { CalendarDays } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { NativeDialog } from '../../components/shared/NativeDialog'
import { billingDateRange } from '../../lib/billingDates'

type Period = ReturnType<typeof billingDateRange>

function isValidDay(value: string) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value) || value.startsWith('0000-')) return false
  const date = new Date(value + 'T00:00:00Z')
  return Number.isFinite(date.getTime()) && date.toISOString().startsWith(value)
}

export function isValidExpensePeriod(startDate: string, endDate: string) {
  if (!isValidDay(startDate) || !isValidDay(endDate) || endDate < startDate) return false
  const start = Date.parse(startDate)
  const earliestCompared = new Date(2 * start - Date.parse(endDate) - 86_400_000)
  return isValidDay(earliestCompared.toISOString().slice(0, 10))
}

export function ExpensePeriodPicker({ period, onApply }: { period: Period; onApply: (period: Period) => void }) {
  const { t } = useTranslation()
  const [draft, setDraft] = useState<Period | null>(null)
  const [invalid, setInvalid] = useState(false)

  function open() {
    setInvalid(false)
    setDraft(period)
  }

  return <>
    <Button type="button" size="sm" aria-haspopup="dialog" onClick={open}>
      <CalendarDays size={15} aria-hidden="true" />
      <span className="sr-only">{t('expenseView.customDate')}</span>
      <span className="tabular-nums">
        <time dateTime={period.startDate}>{period.startDate}</time>
        {' — '}
        <time dateTime={period.endDate}>{period.endDate}</time>
      </span>
    </Button>
    {draft && <NativeDialog label={t('expenseView.customDate')} onClose={() => setDraft(null)}>
      <form className="dialog-panel w-full max-w-md space-y-4" onSubmit={event => {
        event.preventDefault()
        if (!isValidExpensePeriod(draft.startDate, draft.endDate)) {
          setInvalid(true)
          return
        }
        onApply(draft)
        setDraft(null)
      }}>
        <h2 className="panel-title">{t('expenseView.customDate')}</h2>
        <div className="grid gap-3 sm:grid-cols-2">
          <Input label={t('biExport.startDate')} type="date" required autoFocus
            value={draft.startDate} onChange={e => setDraft({ ...draft, startDate: e.target.value })} />
          <Input label={t('biExport.endDate')} type="date" required min={draft.startDate || undefined}
            value={draft.endDate} onChange={e => setDraft({ ...draft, endDate: e.target.value })} />
        </div>
        {invalid && <p role="alert" className="text-sm text-danger">{t('expenseView.invalidDate')}</p>}
        <div className="flex justify-end gap-2">
          <Button type="button" onClick={() => setDraft(null)}>{t('common.cancel')}</Button>
          <Button variant="primary" type="submit">{t('expenseView.applyDates')}</Button>
        </div>
      </form>
    </NativeDialog>}
  </>
}
