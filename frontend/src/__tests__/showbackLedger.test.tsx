import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import Showback from '../pages/Showback'
import CostCenters from '../pages/CostCenters'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import i18n from '../i18n'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), post: vi.fn() } }))
const get = vi.mocked(api.get)
const post = vi.mocked(api.post)
const base = '/orgs/org/showback'
const month = '2025-06'
const latest = {
  version: 1, closed_at: '2025-07-01T12:00:00Z', closed_by: 'Finance', reopened_at: null, reopen_reason: null,
}
const report = {
  currency: 'CNY', total_cost: 100, period_days: 30, start_date: '2025-06-01', end_date: '2025-06-30',
  unallocated_cost: 0, unallocated_pct: 0, by_pool: [], by_cost_center: [],
  cost_center_unallocated_cost: 0, ambiguous_cost: 0, ambiguous_resources: 0, excluded_currency_rows: 0,
  can_manage: true, adjustment_total: 0, adjustments: [], rule_version: '3',
}
const directory = {
  assignments: [], services: [{ id: 'service-id', name: 'Orders v2' }], cost_centers: [{ id: 'center-id', name: 'Retail' }],
}
function mount(path: string, page = <Showback />) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  return render(<MemoryRouter initialEntries={[path]}><QueryClientProvider client={client}>{page}</QueryClientProvider></MemoryRouter>)
}
function body<T>(data: T) { return { data: { data } } }
beforeEach(async () => {
  useOrgStore.setState({ currentOrg: { id: 'org', name: 'Org', slug: 'org' } })
  await i18n.changeLanguage('en')
})
afterEach(() => { cleanup(); get.mockReset(); post.mockReset() })

it('keeps a closed historical snapshot read only and fetches the selected month version', async () => {
  get.mockImplementation(async (_url, config) => {
    const archived = (config?.params as { version?: string } | undefined)?.version
    return body({ ...report, total_cost: archived ? 100 : 110,
      settlement: { status: 'open', version: archived ? 1 : null, latest_version: 1, versions: [latest] },
    })
  })
  mount('/showback?org=org&month=2025-06&version=1')
  expect(await screen.findByText('Viewing saved snapshot v1')).toBeInTheDocument()
  expect(screen.getByText('Total spend').closest('div')).toHaveTextContent(/(?:CN¥|¥)100.00/)
  expect(screen.queryByRole('button', { name: 'Add adjustment' })).not.toBeInTheDocument()
  await userEvent.click(screen.getByRole('combobox', { name: 'Report version' }))
  await userEvent.click(await screen.findByRole('option', { name: 'Current report' }))
  expect(await screen.findByRole('button', { name: 'Add adjustment' })).toBeInTheDocument()
  expect(screen.getByText('Total spend').closest('div')).toHaveTextContent(/(?:CN¥|¥)110.00/)
  await userEvent.click(screen.getByRole('button', { name: 'Last 30 days' }))
  await waitFor(() => expect(get).toHaveBeenLastCalledWith(base, expect.objectContaining({ params: { month: undefined, version: undefined } })))
})

it('links assignments using service and center IDs and preserves the selected calendar date', async () => {
  get.mockImplementation(async url => url === base + '/assignments' ? body(directory) : body(report))
  post.mockResolvedValue(body({}))
  mount('/showback')
  await userEvent.click(await screen.findByRole('button', { name: 'Manage service assignments' }))
  await userEvent.click(await screen.findByRole('combobox', { name: 'Service' }))
  await userEvent.click(await screen.findByRole('option', { name: 'Orders v2' }))
  await userEvent.click(screen.getByRole('combobox', { name: 'Cost center' }))
  await userEvent.click(await screen.findByRole('option', { name: 'Retail' }))
  fireEvent.change(screen.getByLabelText('Effective from'), { target: { value: '2025-06-15' } })
  await userEvent.click(screen.getByRole('button', { name: 'Save assignment' }))
  expect(post).toHaveBeenCalledWith(base + '/assignments', { service_id: 'service-id', cost_center_id: 'center-id', effective_from: '2025-06-15' })
  expect(await screen.findByText('Assignment saved.')).toBeInTheDocument()
})

it('posts a signed refund with its original month, stable request ID, and current revision', async () => {
  get.mockImplementation(async url => url === base + '/assignments' ? body(directory) : body({
    ...report, settlement: { status: 'open', version: null, latest_version: 1, versions: [latest] },
  }))
  post.mockRejectedValueOnce(new Error('response lost')).mockResolvedValueOnce(body({}))
  mount('/showback?month=2025-06')
  await userEvent.click(await screen.findByRole('button', { name: 'Add adjustment' }))
  fireEvent.change(await screen.findByLabelText('Signed amount (CNY)'), { target: { value: '-12.30' } })
  fireEvent.change(screen.getByLabelText('Original billing month (optional)'), { target: { value: '2025-05' } })
  await userEvent.type(screen.getByLabelText('Source reference'), 'refund-52')
  await userEvent.type(screen.getByLabelText('Reason'), 'May refund')
  await userEvent.click(screen.getByRole('button', { name: 'Post adjustment' }))
  await screen.findByRole('alert')
  await userEvent.click(screen.getByRole('button', { name: 'Post adjustment' }))
  await waitFor(() => expect(post).toHaveBeenCalledTimes(2))
  expect(post.mock.calls[0]).toEqual(post.mock.calls[1])
  expect(post).toHaveBeenCalledWith(base + '/periods/' + month + '/adjustments', {
    id: expect.any(String), expected_version: 1, posting_date: '2025-06-01', currency: 'CNY', amount: '-12.30',
    cost_center_id: null, related_month: '2025-05', reference: 'refund-52', reason: 'May refund',
  })
})

it('closes a period, requires a reason to reopen it, and guards writes with its last version', async () => {
  let closed = false
  get.mockImplementation(async () => body({ ...report, settlement: {
    status: closed ? 'closed' : 'open', version: closed ? 1 : null, latest_version: closed ? 1 : 0, versions: closed ? [latest] : [],
  } }))
  post.mockImplementation(async url => { closed = url.endsWith('/close'); return body({}) })
  mount('/showback?month=2025-06')
  await userEvent.click(await screen.findByRole('button', { name: 'Close month' }))
  await userEvent.click(screen.getByRole('button', { name: 'Confirm' }))
  expect(post).toHaveBeenCalledWith(base + '/periods/' + month + '/close', { expected_version: 0 })
  await userEvent.click(await screen.findByRole('button', { name: 'Reopen month' }))
  expect(screen.getByRole('button', { name: 'Confirm' })).toBeDisabled()
  await userEvent.type(screen.getByLabelText('Reason'), 'Vendor correction')
  await userEvent.click(screen.getByRole('button', { name: 'Confirm' }))
  expect(post).toHaveBeenCalledWith(base + '/periods/' + month + '/reopen', { expected_version: 1, reason: 'Vendor correction' })
})

it('keeps month selection usable after an error and omits management controls for readers', async () => {
  get.mockRejectedValueOnce(new Error('invalid version')).mockResolvedValue(body({
    ...report, can_manage: false, settlement: { status: 'open', version: null, latest_version: 0, versions: [] },
  }))
  mount('/showback?month=2025-05&version=999')
  await screen.findByRole('alert')
  fireEvent.change(screen.getByLabelText('Billing month'), { target: { value: month } })
  await userEvent.click(screen.getByRole('button', { name: 'View month' }))
  expect(await screen.findByRole('heading', { name: 'Settlement for 2025-06' })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Manage service assignments' })).not.toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Close month' })).not.toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Add adjustment' })).not.toBeInTheDocument()
})

it('can bind an explicitly chosen service when creating a business capability with another name', async () => {
  get.mockImplementation(async url => {
    if (url.endsWith('/showback/assignments')) return body(directory)
    if (url.endsWith('/cost-centers')) return body([{ id: 'center-id', name: 'Retail', code: 'CC', parent_id: null }])
    return body([])
  })
  post.mockResolvedValue(body({}))
  mount('/cost-centers', <CostCenters />)
  await userEvent.click(await screen.findByRole('button', { name: '+ Add Capability' }))
  await userEvent.type(screen.getByPlaceholderText('Platform Services'), 'Customer experience')
  await userEvent.click(await screen.findByRole('combobox', { name: 'Service' }))
  await userEvent.click(await screen.findByRole('option', { name: 'Orders v2' }))
  await userEvent.click(screen.getByRole('combobox', { name: /cost center/i }))
  await userEvent.click(await screen.findByRole('option', { name: /Retail/ }))
  fireEvent.change(screen.getByLabelText('Effective from'), { target: { value: '2025-06-15' } })
  await userEvent.click(screen.getByRole('button', { name: 'Create Capability' }))
  expect(post).toHaveBeenCalledWith('/orgs/org/business-capabilities', expect.objectContaining({
    name: 'Customer experience', service_id: 'service-id', cost_center_id: 'center-id', effective_from: '2025-06-15',
  }))
})
