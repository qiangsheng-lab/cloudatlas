import { ArrowRight, ChevronRight, Layers3 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { SelectField } from '../../components/shared/SelectField'
import { fmtMoney } from '../../lib/format'
import { chartPalette } from '../../lib/chartTheme'

export type BreakdownDimension = 'service_name' | 'cloud_region' | 'cloud_account_id'
export interface BreakdownItem { value: string; name: string; cost: number }

interface Props {
  rows: BreakdownItem[]; dimension: BreakdownDimension; currency: string; loading: boolean; failed: boolean
  onPick: (value: string) => void; onDimension?: (value: BreakdownDimension) => void; onExpand?: () => void
}

export function ExpenseBreakdown({ rows, dimension, currency, loading, failed, onPick, onDimension, onExpand }: Props) {
  const { t } = useTranslation()
  const labels = { service_name: t('expenseView.service'), cloud_region: t('cmdb.region'), cloud_account_id: t('storage.account') }
  const titles = { service_name: t('expenses.costByService'), cloud_region: t('expenses.costByRegion'), cloud_account_id: t('expenses.costByCloudAccount') }
  const shown = onExpand ? rows.slice(0, 5) : rows
  const total = rows.reduce((sum,row) => sum + row.cost, 0)
  const max = rows.reduce((largest, row) => Math.max(largest, Math.abs(row.cost)), 0)
  const positive = shown.filter(r => r.cost > 0)
  const positiveTotal = rows.reduce((sum,r) => sum + Math.max(0,r.cost), 0)
  const remaining = positiveTotal - positive.reduce((sum,r) => sum + r.cost, 0)
  const colors = [chartPalette[0], chartPalette[2], chartPalette[3], chartPalette[1], chartPalette[4], chartPalette[5]]
  const color = (i: number) => colors[i % colors.length]
  return <section className={'expense-mix' + (onExpand ? '' : ' expense-mix-full')} aria-label={onExpand ? t('expenseView.breakdown') : titles[dimension]}>
    <div className="expense-mix-head"><h2><Layers3 size={17} aria-hidden="true" />{onExpand ? t('expenseView.breakdown') : titles[dimension]}</h2>
      {onDimension && <SelectField size="sm" aria-label={t('expenseView.dimension')} value={dimension}
        items={(Object.keys(labels) as BreakdownDimension[]).map(v => ({value:v,label:labels[v]}))} onValueChange={v => onDimension(v as BreakdownDimension)}/>}
    </div>
    {failed ? <p className="empty-state text-warning" role="alert">{t('expenses.loadFailed')}</p> : loading ? <div className="skeleton m-4 h-48"/> : rows.length === 0 ? <p className="empty-state">{t('expenses.noExpenses')}</p> : <>
      {onExpand && positiveTotal > 0 && rows.every(row => row.cost >= 0) && <div className="expense-distribution" aria-hidden="true">
        {shown.map((r,i) => r.cost > 0 && <span key={r.value || r.name} style={{flexGrow:r.cost / positiveTotal,background:color(i)}} />)}
        {remaining > 0 && <span style={{flexGrow:remaining / positiveTotal,background:'rgb(var(--border-strong))'}}/>}
      </div>}
      <div className="expense-ranking">
        {shown.map((r,i) => <button type="button" key={r.value || r.name} className="expense-rank"
          disabled={!r.value} aria-label={r.value ? t('expenseView.drill', { name: r.name }) : r.name} onClick={() => onPick(r.value)}>
          <span className="expense-rank-name"><i style={{background:color(i)}}/><span title={r.name}>{r.name}</span></span>
          <span className="expense-rank-value">{fmtMoney(r.cost,currency)}</span>
          <span className="expense-rank-track"><i style={{width:(max ? 100 * Math.abs(r.cost) / max : 0)+'%',background:color(i)}}/></span>
          <span className="expense-rank-share">{total > 0 ? (100*r.cost/total).toFixed(1)+'%' : '—'}<ChevronRight size={12} aria-hidden="true" /></span>
        </button>)}
      </div>
      {onExpand && <button type="button" className="expense-expand" onClick={onExpand}>{t('expenseView.allBreakdown',{count:rows.length})}<ArrowRight size={14} aria-hidden="true" /></button>}
    </>}
  </section>
}
