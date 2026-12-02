import { fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'
import { CommitmentReport, type CommitmentReportData } from '../features/expenses/CommitmentReport'
import Expenses from '../pages/Expenses'
import { useOrgStore } from '../store/orgStore'
import api from '../lib/api'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() }, paginatedGet: vi.fn() }))
afterEach(() => {
  useOrgStore.getState().clearOrg()
  vi.clearAllMocks()
})

it('shows source denominators and real zero coverage separately from unavailable utilization', () => {
  const report: CommitmentReportData = {
    start_date: '2026-01-01', end_date: '2026-01-31',
    sources: [{
      account_id: 'a', account_name: 'AWS payer', provider: 'aws', currency: 'USD',
      imported_at: '2026-02-02T04:00:00Z', covered_through: '2026-01-31', scope_status: 'available',
      assemblies: [{ period_start: '2026-01-01', period_end_exclusive: '2026-02-01', assembly_id: 'revision-b', covered_through: '2026-01-31' }],
      coverage: { status: 'available', eligible: 100, ri_covered: 0, sp_covered: 0, percent: 0 },
      savings_plans: { status: 'missing_fields', used: null, purchased: null, percent: null, unused_cost: null },
      reservations: { status: 'available', used: 60, purchased: 100, percent: 60, unused_cost: 4 },
    }],
  }
  const view = render(<CommitmentReport report={report} />)
  const coverage = screen.getByRole('row', { name: /EC2 commitment coverage/ })
  expect(within(coverage).getByText('0%')).toBeVisible()
  expect(within(coverage).getByText(/\$100/)).toBeVisible()
  expect(screen.getByRole('row', { name: /Savings Plans utilization/ })).toHaveTextContent(/Missing or inconsistent/)
  expect(screen.getByRole('row', { name: /EC2 RI utilization/ })).toHaveTextContent('60 h')
  view.rerender(<CommitmentReport report={{...report, sources: [{...report.sources[0], scope_status:'incomplete_period'}]}} />)
  expect(screen.getByText(/does not cover every selected date/)).toBeVisible()
  expect(screen.queryByText('60%')).toBeNull()
})

it.each([
  { data: { start_date: '2026-01-01', end_date: '2026-01-31', sources: [] }, message: 'No authorized billing accounts in this selection.' },
  { data: { coverage_pct: 30, estimated_savings_if_covered: 35 }, message: 'Commitment evidence is unavailable for this report.' },
  { data: null, message: 'Commitment evidence is unavailable for this report.' },
])('requests the CUR basis on the expense tab and displays "$message"', async ({ data, message }) => {
  useOrgStore.getState().setCurrentOrg({ id:'org-test', slug:'test', name:'Test' })
  const route = '/orgs/org-test/ri-coverage'
  vi.mocked(api.get).mockImplementation(async url => ({ data: { data: url === route ? data : [] } }))
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(<MemoryRouter><QueryClientProvider client={client}>
    <Expenses />
  </QueryClientProvider></MemoryRouter>)
  fireEvent.click(await screen.findByText('RI and Savings Plans'))
  expect(await screen.findByText(message)).toBeVisible()
  fireEvent.change(screen.getByLabelText('Billing month'), { target: { value: '2024-02' } })
  expect(api.get).toHaveBeenCalledWith(route, expect.objectContaining({
    params: expect.objectContaining({ start_date: '2024-02-01', end_date: '2024-02-29' }),
  }))
  expect(api.get).toHaveBeenCalledWith(route, expect.objectContaining({ params: expect.objectContaining({ basis: 'cur' }) }))
  expect(screen.queryByText('30%')).toBeNull()
})
