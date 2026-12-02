import type { billingDateRange } from '../../lib/billingDates'

export type Grain = 'daily' | 'weekly' | 'monthly'
export type Period = ReturnType<typeof billingDateRange>
export interface TrendPoint { date: string; cost: number }
export interface TrendBucket extends Period { current: number | null; previous: number | null }

const day = 86_400_000
const utc = (date: string) => Date.parse(date + 'T00:00:00Z')
export const daysIn = ({ startDate, endDate }: Period) => (utc(endDate) - utc(startDate)) / day + 1

export function shiftDate(date: string, days: number) {
  return new Date(utc(date) + days * day).toISOString().split('T')[0]
}

export function precedingPeriod(period: Period): Period {
  return { startDate: shiftDate(period.startDate, -daysIn(period)), endDate: shiftDate(period.startDate, -1) }
}

function bucketFor(date: string, grain: Grain, period: Period): Period {
  let startDate = date
  let endDate = date
  if (grain === 'weekly') {
    const weekday = new Date(utc(date)).getUTCDay()
    startDate = shiftDate(date, -((weekday + 6) % 7))
    endDate = shiftDate(startDate, 6)
  } else if (grain === 'monthly') {
    startDate = date.slice(0, 7) + '-01'
    const next = new Date(utc(startDate))
    next.setUTCMonth(next.getUTCMonth() + 1, 0)
    endDate = next.toISOString().split('T')[0]
  }
  return {
    startDate: utc(startDate) < utc(period.startDate) ? period.startDate : startDate,
    endDate: utc(endDate) > utc(period.endDate) ? period.endDate : endDate,
  }
}

/** Match comparison days by their position in two equal-length billing periods. */
export function buildTrend(current: TrendPoint[], previous: TrendPoint[], grain: Grain, period: Period) {
  const buckets = new Map<string, TrendBucket>()
  const span = daysIn(period)
  for (const [series, points] of [['current', current], ['previous', previous]] as const) {
    for (const point of points) {
      if (!Number.isFinite(utc(point.date)) || !Number.isFinite(point.cost)) continue
      const date = series === 'previous' ? shiftDate(point.date, span) : point.date
      if (date < period.startDate || date > period.endDate) continue
      const range = bucketFor(date, grain, period)
      const bucket = buckets.get(range.startDate) ?? { ...range, current: null, previous: null }
      bucket[series] = (bucket[series] ?? 0) + point.cost
      buckets.set(range.startDate, bucket)
    }
  }
  if (!buckets.size) return []
  // Bound empty ticks for long bookmarks while retaining the gaps around recorded charges.
  if (span <= 3660) {
    let start = period.startDate
    while (start <= period.endDate) {
      const range = bucketFor(start, grain, period)
      if (!buckets.has(range.startDate)) {
        buckets.set(range.startDate, { ...range, current: null, previous: null })
      }
      if (range.endDate === period.endDate) break
      start = shiftDate(range.endDate, 1)
    }
  } else {
    for (const range of [...buckets.values()]) {
      for (const neighbor of [shiftDate(range.startDate, -1), shiftDate(range.endDate, 1)]) {
        if (neighbor < period.startDate || neighbor > period.endDate) continue
        const gap = bucketFor(neighbor, grain, period)
        if (!buckets.has(gap.startDate)) buckets.set(gap.startDate, { ...gap, current: null, previous: null })
      }
    }
  }
  return [...buckets.values()].sort((a, b) => a.startDate.localeCompare(b.startDate))
}
