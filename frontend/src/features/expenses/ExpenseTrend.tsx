import { useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { Activity, ArrowDownRight, ArrowUpRight, CalendarRange, MousePointer2 } from 'lucide-react'
import { Area, CartesianGrid, ComposedChart, Line, ReferenceArea, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts'
import { useTranslation } from 'react-i18next'
import { fmtMoney, fmtMoneyShort } from '../../lib/format'
import { buildTrend, daysIn, shiftDate, type Grain, type Period, type TrendBucket, type TrendPoint } from './period'

interface Props {
  period: Period; currency: string; grain: Grain; setGrain: (grain: Grain) => void
  current: TrendPoint[]; previous: TrendPoint[]; loading: boolean; failed: boolean
  total?: number; priorTotal?: number; comparing: boolean; toggleComparison: () => void
  comparisonPending: boolean; comparisonFailed: boolean; onPeriod: (range: Period) => void
}

export function ExpenseTrend({ period, currency, grain, setGrain, current, previous, loading, failed, total, priorTotal,
  comparing, toggleComparison, comparisonPending, comparisonFailed, onPeriod }: Props) {
  const { t } = useTranslation()
  const gradient = useId().replace(/:/g, '')
  const data = useMemo(() => buildTrend(current, comparing ? previous : [], grain, period),
    [current, previous, comparing, grain, period.startDate, period.endDate])
  const anchor = useRef<string | null>(null)
  const suppressClick = useRef(false)
  const [selection, select] = useState<[string,string] | null>(null)
  const [cursor, setCursor] = useState<string | null>(null)
  useLayoutEffect(() => {
    anchor.current = null
    select(null)
    setCursor(null)
  }, [period.startDate, period.endDate, grain])
  const focused = data.find(b => b.startDate === cursor)
  const money = (n: number | null | undefined) => n == null ? '—' : fmtMoney(n, currency)
  const span = daysIn(period)
  const peak = current.reduce<TrendPoint | undefined>((highest, point) => !highest || point.cost > highest.cost ? point : highest, undefined)
  const change = total != null && priorTotal != null && priorTotal !== 0 ? (total - priorTotal) * 100 / Math.abs(priorTotal) : undefined
  // A line segment cannot represent an isolated charge between two missing dates.
  const dots = (series: 'current' | 'previous') => data.some((b, i) =>
    b[series] != null && data[i - 1]?.[series] == null && data[i + 1]?.[series] == null
  ) ? { r: 2.6, fill: 'var(--signal-' + series + ')', strokeWidth: 0 } : false
  const rangeLabel = (b: Period, offset = 0) => {
    const start = shiftDate(b.startDate, offset), end = shiftDate(b.endDate, offset)
    return start === end ? start : start + ' — ' + end
  }
  function drill(from?: string, to?: string) {
    const a = data.find(b => b.startDate === from), b = data.find(b => b.startDate === to)
    if (!a || !b) return
    const first = a.startDate <= b.startDate ? a : b, last = first === a ? b : a
    if (first.startDate !== period.startDate || last.endDate !== period.endDate) onPeriod({ startDate: first.startDate, endDate: last.endDate })
  }
  function cancelSelection() {
    anchor.current = null
    select(null)
  }
  function onKey(e: KeyboardEvent<HTMLDivElement>) {
    if (!data.length) return
    const index = data.findIndex(b => b.startDate === cursor)
    if (e.key === 'Enter' && focused) { e.preventDefault(); drill(cursor!, cursor!); return }
    const next = e.key === 'ArrowLeft' ? Math.max(0, index - 1) : e.key === 'ArrowRight' ? Math.min(data.length - 1, index + 1) : undefined
    if (next !== undefined) { e.preventDefault(); setCursor(data[next].startDate) }
  }
  function readout(b: TrendBucket) {
    return <div className="expense-readout">
      <strong>{rangeLabel(b)}</strong>
      <div><span><i className="expense-key-current"/>{t('expenseView.current')}</span><b>{money(b.current)}</b></div>
      {comparing && <div><span><i className="expense-key-previous"/>{rangeLabel(b, -span)}</span><b>{money(b.previous)}</b></div>}
    </div>
  }
  return <section className="expense-trend" aria-label={t('expenses.costTrend')}>
    <div className="expense-trend-head">
      <h2><Activity size={18} aria-hidden="true"/>{t('expenses.costTrend')}</h2>
      <div className="expense-grains" role="group" aria-label={t('expenses.granularity')}>
        {(['daily','weekly','monthly'] as const).map(g => <button key={g} type="button" aria-pressed={g === grain} onClick={() => setGrain(g)}>{t('expenseView.' + g)}</button>)}
      </div>
    </div>
    <div className="expense-trend-metric">
      <span className="expense-instrument-label">{t('expenseView.periodSpend')} · {currency}</span>
      <div className="expense-total-line"><strong>{money(total)}</strong>
        {change != null && <span className={'expense-change ' + (change > 0 ? 'is-up' : change < 0 ? 'is-down' : '')}
          title={t('expenseView.change')} aria-label={t('expenseView.change') + ' ' + change.toFixed(1) + '%'}>
          {change > 0 ? <ArrowUpRight size={14}/> : change < 0 ? <ArrowDownRight size={14}/> : null}
          {change > 0 ? '+' : ''}{change.toFixed(1)}%
        </span>}
      </div>
    </div>
    <div className="expense-trend-tools">
      <div className="expense-series"><span><i className="expense-key-current"/>{t('expenseView.current')}</span>
        <button type="button" aria-pressed={comparing} onClick={toggleComparison}><i className="expense-key-previous"/>{t('expenseView.compare')}</button>
      </div>
      <span className="expense-gesture"><MousePointer2 size={12} aria-hidden="true" />{t('expenseView.brushHint')}</span>
    </div>
    {comparisonFailed && comparing && <p className="expense-comparison-message" role="alert">{t('expenseView.previousError')}</p>}
    <div className="expense-plot" role="group" tabIndex={data.length && !failed && !loading ? 0 : -1} aria-label={t('expenseView.chartKeys')}
      onKeyDown={onKey} onFocus={() => setCursor(data[0]?.startDate ?? null)} onBlur={() => setCursor(null)}
      onMouseLeave={cancelSelection} onTouchCancel={cancelSelection}>
      {failed ? <div className="expense-chart-status" role="alert">{t('expenses.loadFailed')}</div>
        : loading ? <div className="expense-chart-status" role="status">{t('common.loading')}</div> : !data.length ? (
        <div className="expense-chart-status">{t('expenses.noTrendData')}</div>
      ) : <ResponsiveContainer width="100%" height="100%" minWidth={0}>
        <ComposedChart data={data} margin={{ top: 8, right: 15, left: 0, bottom: 4 }}
          onMouseDown={s => { suppressClick.current = false; anchor.current = s?.activeLabel ?? null; setCursor(null) }}
          onMouseMove={s => { if (anchor.current && s?.activeLabel) select([anchor.current, s.activeLabel]) }}
          onMouseUp={s => {
            const from = anchor.current
            anchor.current = null
            select(null)
            if (from && s?.activeLabel && from !== s.activeLabel) {
              suppressClick.current = true
              drill(from, s.activeLabel)
            }
          }}
          onClick={s => { if (!suppressClick.current) drill(s?.activeLabel, s?.activeLabel); suppressClick.current = false }}
        >
          <defs><linearGradient id={gradient} x1="0" x2="0" y1="0" y2="1">
            <stop offset="0%" stopColor="var(--signal-current)" stopOpacity={0.43}/>
            <stop offset="100%" stopColor="var(--signal-current)" stopOpacity={0.015}/>
          </linearGradient></defs>
          <CartesianGrid vertical={false} stroke="var(--signal-grid)" strokeDasharray="3 5"/>
          <XAxis dataKey="startDate" axisLine={false} tickLine={false} tickMargin={9} minTickGap={28} interval="preserveStartEnd"
            tick={{fill:'var(--signal-muted)',fontSize:10}} tickFormatter={v => v.slice(5)} />
          <YAxis width={62} axisLine={false} tickLine={false} tickMargin={8} tickCount={4}
            domain={[(min: number) => Math.min(0,min), 'auto']} tick={{fill:'var(--signal-muted)',fontSize:10}}
            tickFormatter={n => fmtMoneyShort(Number(n),currency)} />
          <Tooltip isAnimationActive={false} cursor={{stroke:'var(--signal-muted)',strokeDasharray:'3 4'}}
            content={({ active,label }) => { const b = data.find(p => p.startDate === label); return active && b ? readout(b) : null }} />
          {comparing && <Line type="linear" dataKey="previous" stroke="var(--signal-previous)" strokeWidth={1.7} strokeDasharray="5 5"
            dot={dots('previous')} activeDot={{r:3}} isAnimationActive={false}/>}
          <Area type="linear" dataKey="current" stroke="var(--signal-current)" strokeWidth={2.4} fill={'url(#' + gradient + ')'}
            dot={dots('current')} activeDot={{r:4,strokeWidth:2,stroke:'var(--signal-ink)'}} isAnimationActive={false}/>
          {selection && <ReferenceArea x1={selection[0]} x2={selection[1]} fill="var(--signal-current)" fillOpacity={0.2} stroke="var(--signal-current)" strokeOpacity={0.7} />}
          {focused && <ReferenceLine x={focused.startDate} stroke="var(--signal-muted)" strokeDasharray="3 4"/>}
        </ComposedChart>
      </ResponsiveContainer>}
      {focused && <div className="expense-key-readout" aria-live="polite">{readout(focused)}</div>}
      {comparisonPending && comparing && !loading && <span className="expense-comparison-loading" role="status">{t('expenseView.loadingPrevious')}</span>}
    </div>
    <dl className="expense-trend-stats">
      <div><dt>{t('expenseView.dailyAverage')}</dt><dd>{money(total == null ? undefined : total / span)}</dd></div>
      <div><dt>{t('expenseView.peakDay')}{peak && <span>{peak.date.slice(5)}</span>}</dt><dd>{money(peak?.cost)}</dd></div>
      <div><dt><CalendarRange size={12} aria-hidden="true" />{t('expenseView.previous')}</dt><dd>{money(priorTotal)}</dd></div>
    </dl>
  </section>
}
