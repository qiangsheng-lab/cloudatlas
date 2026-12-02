import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { CalendarDays, ChevronDown, X } from 'lucide-react'
import { useId, useState } from 'react'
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

function setStartDateAutofocus(input: HTMLInputElement | null) {
  if (input) input.autofocus = true
}

export function ExpensePeriodPicker({ period, onApply }: { period: Period; onApply: (period: Period) => void }) {
  const { t } = useTranslation()
  const headingId = useId()
  const [draft, setDraft] = useState<Period | null>(null)
  const [invalid, setInvalid] = useState(false)

  function open() {
    setInvalid(false)
    setDraft(period)
  }

  const close = () => setDraft(null)

  return <>
    <button type="button" className="expense-period-picker" aria-haspopup="dialog" onClick={open}>
      <CalendarDays size={15} aria-hidden="true" />
      <span className="sr-only">{t('expenseView.customDate')}</span>
      <span className="tabular-nums">
        <time dateTime={period.startDate}>{period.startDate}</time>
        <span className="text-muted">{' — '}</span>
        <time dateTime={period.endDate}>{period.endDate}</time>
      </span>
      <ChevronDown size={13} aria-hidden="true" />
    </button>
    {draft && <NativeDialog className="items-center justify-center" labelledBy={headingId} onClose={close}>
      <form className="dialog-panel expense-date-dialog" onSubmit={event => {
        event.preventDefault()
        if (!isValidExpensePeriod(draft.startDate, draft.endDate)) {
          setInvalid(true)
          return
        }
        onApply(draft)
        close()
      }}>
        <div className="flex items-center justify-between gap-2">
          <h2 id={headingId} className="panel-title">{t('expenseView.customDate')}</h2>
          <Button type="button" variant="ghost" shape="square" aria-label={t('common.close')} onClick={close}>
            <X size={17} aria-hidden="true" />
          </Button>
        </div>
        <div className="expense-date-inputs">
          <Input ref={setStartDateAutofocus} label={t('biExport.startDate')} type="date" required
            value={draft.startDate} onChange={e => setDraft({ ...draft, startDate: e.target.value })} />
          <Input label={t('biExport.endDate')} type="date" required
            value={draft.endDate} onChange={e => setDraft({ ...draft, endDate: e.target.value })} />
        </div>
        {invalid && !isValidExpensePeriod(draft.startDate, draft.endDate) &&
          <p role="alert" className="text-sm text-danger">{t('expenseView.invalidDate')}</p>}
        <div className="flex justify-end gap-2">
          <Button type="button" onClick={close}>{t('common.cancel')}</Button>
          <Button variant="primary" type="submit">{t('expenseView.applyDates')}</Button>
        </div>
      </form>
    </NativeDialog>}
  </>
}
