import { describe, expect, it } from 'vitest'
import { buildTrend, precedingPeriod } from '../features/expenses/period'
import { isValidExpensePeriod } from '../features/expenses/ExpensePeriodPicker'

describe('expense chart periods', () => {
  const period = { startDate: '2024-02-28', endDate: '2024-03-04' }
  it('compares equal inclusive windows across leap day and rejects invalid bookmarked dates', () => {
    expect(precedingPeriod(period)).toEqual({ startDate: '2024-02-22', endDate: '2024-02-27' })
    expect(isValidExpensePeriod('2023-02-29', '2023-03-01')).toBe(false)
    expect(isValidExpensePeriod('2024-03-01', '2024-02-29')).toBe(false)
  })

  it('preserves billing gaps, reported zero and refunds for either series', () => {
    const buckets = buildTrend([{date:'2024-03-01',cost:0}, {date:'2024-03-03',cost:-5}],
      [{date:'2024-02-22',cost:9}], 'daily', period)
    expect(buckets.map(({current,previous}) => [current,previous])).toEqual([
      [null,9], [null,null], [0,null], [null,null], [-5,null], [null,null],
    ])
    expect(buildTrend([], [], 'daily', period)).toEqual([])
  })

  it('clips ISO weeks and calendar months at the selected boundaries', () => {
    const current = [{date:'2024-02-29',cost:2}, {date:'2024-03-03',cost:9}, {date:'2024-03-04',cost:3}]
    const previous = [{date:'2024-02-27',cost:6}]
    expect(buildTrend(current, previous, 'weekly', period)).toEqual([
      {startDate:'2024-02-28',endDate:'2024-03-03',current:11,previous:null},
      {startDate:'2024-03-04',endDate:'2024-03-04',current:3,previous:6},
    ])
    expect(buildTrend(current, previous, 'monthly', period)).toEqual([
      {startDate:'2024-02-28',endDate:'2024-02-29',current:2,previous:null},
      {startDate:'2024-03-01',endDate:'2024-03-04',current:12,previous:6},
    ])
  })
})
