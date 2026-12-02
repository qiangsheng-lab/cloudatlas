import { useId, useLayoutEffect, useState, type ReactNode } from 'react'
import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { CalendarDays, RotateCcw, Search, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { SelectField } from '../../components/shared/SelectField'
import { cloudServiceLabel } from '../../lib/objectStorage'
import type { FinancialAccount } from '../workspace/financialAccounts'
import { ExpensePeriodPicker } from './ExpensePeriodPicker'
import type { Period } from './period'

export interface ExpenseFacets { services: string[]; regions: string[]; types: string[] }
export type FilterKey = 'cloud_account_id' | 'service_name' | 'cloud_region' | 'resource_type' | 'q'
export type Dimensions = Record<FilterKey, string>
type FiltersProps = {
  accounts: FinancialAccount[]
  facets?: ExpenseFacets
  facetError: boolean
  facetsFetching: boolean
  retry: () => void
  values: Dimensions
  period: Period
  preset?: string
  periodControl?: ReactNode
  currency: string
  currencies: string[]
  setCurrency: (v: string) => void
  onPreset: (v: string) => void
  onPeriod: (p: Period) => void
  onFilter: (name: FilterKey, value: string) => void
  onReset: () => void
}

export function ExpenseFilters({ accounts, facets, facetError, facetsFetching, retry, values, period, preset, periodControl, currency, currencies,
  setCurrency, onPreset, onPeriod, onFilter, onReset }: FiltersProps) {
  const { t } = useTranslation()
  const resourceInputId = useId()
  const [resourceSearch, setResourceSearch] = useState(values.q)
  useLayoutEffect(() => setResourceSearch(values.q), [values.q])
  const dimLabels: Record<FilterKey, string> = {
    cloud_account_id: t('storage.account'), service_name: t('expenseView.service'), cloud_region: t('cmdb.region'),
    resource_type: t('expenses.fieldResourceType'), q: t('expenses.colResource'),
  }
  const labelFor = (key: FilterKey, v: string) => {
    if (key === 'cloud_account_id') return accounts.find(a => a.id === v)?.name || v
    if (key === 'service_name') return cloudServiceLabel(v)
    if (key === 'resource_type') return t('resType.' + v, { defaultValue: v })
    return v
  }
  const selected = (Object.keys(values) as FilterKey[]).filter(k => values[k])
  function selector(key: Exclude<FilterKey, 'q'>, options: string[], all: string) {
    // Keep a bookmarked value visible even when the selected period has no matching entries.
    const selectedOption = key === 'cloud_account_id' ? '' : values[key]
    const items = [...new Set([...options, ...(selectedOption ? [selectedOption] : [])])]
      .map(value => ({ value, label: labelFor(key, value) }))
    return <div className="expense-filter-field">
      <span aria-hidden="true" className="expense-field-label">{dimLabels[key]}</span>
      <SelectField aria-label={all} value={values[key]} size="sm" onValueChange={v => onFilter(key, v)}
        items={[{ value: '', label: t('common.all') }, ...items]} />
    </div>
  }
  return <section className="expense-filters" aria-label={t('expenseView.filters')}>
    <div className="expense-period-row">
      <div className="expense-period-tools">
        <div className="segmented-control" role="group" aria-label={t('expenses.dateRange')}>
          {['7', '30', '90', 'mtd'].map(v => <button key={v} type="button" className="segment" aria-pressed={preset === v} onClick={() => onPreset(v)}>
            {v === 'mtd' ? t('common.monthToDateShort') : t('common.daysShort', { count: Number(v) })}
          </button>)}
        </div>
        <ExpensePeriodPicker period={period} onApply={onPeriod} />
      </div>
      {periodControl}
      {currencies.length > 1 && !values.cloud_account_id && <SelectField size="sm" label={t('ws.reportingCurrency')} value={currency}
        onValueChange={setCurrency} items={currencies.map(c => ({ value: c, label: c }))}/>}
    </div>
    <div className="expense-filter-fields">
      {selector('cloud_account_id', accounts.map(a => a.id), t('expenses.allCloudAccounts'))}
      {selector('service_name', facets?.services ?? [], t('expenseView.service'))}
      {selector('cloud_region', facets?.regions ?? [], t('expenses.allRegions'))}
      {selector('resource_type', facets?.types ?? [], t('expenses.allResourceTypes'))}
      <form className="expense-resource-search" role="search" aria-label={t('expenseView.searchResource')} onSubmit={e => {
        e.preventDefault()
        onFilter('q', resourceSearch.trim())
      }}>
        <label className="expense-field-label" htmlFor={resourceInputId}>{t('expenses.colResource')}</label>
        <div className="expense-search-box">
          <Input id={resourceInputId} aria-label={t('expenseView.searchResource')} name="q" type="search" size="sm" value={resourceSearch} onChange={e => setResourceSearch(e.target.value)} placeholder={t('expenseView.searchResource')}/>
          <button type="submit" aria-label={t('common.search')}><Search size={15} aria-hidden="true" /></button>
        </div>
      </form>
    </div>
    {facetError && <p role="alert" className="px-4 pb-3 text-sm text-warning">{t('expenseView.facetError')} <Button size="sm" disabled={facetsFetching} onClick={retry}>{t('dashboard.retry')}</Button></p>}
    {(selected.length > 0 || (preset && preset !== '30')) && <div className="expense-active-filters">
      {selected.map(k => <button key={k} type="button" aria-label={t('expenseView.removeFilter', { name: dimLabels[k], value: labelFor(k, values[k]) })}
        className="expense-chip" onClick={() => onFilter(k, '')}><span>{dimLabels[k]}</span><b>{labelFor(k, values[k])}</b><X size={12} aria-hidden="true" /></button>)}
      {preset === 'custom' && <button type="button" className="expense-chip" aria-label={t('expenseView.clearDates')} onClick={() => onPreset('30')}>
        <CalendarDays size={12} aria-hidden="true" />{period.startDate} — {period.endDate}<X size={12} aria-hidden="true" /></button>}
      <button type="button" className="expense-reset" onClick={onReset}><RotateCcw size={13} aria-hidden="true" />{t('expenseView.reset')}</button>
    </div>}
  </section>
}
