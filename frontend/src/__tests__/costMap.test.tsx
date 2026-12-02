import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'
import type { RegionExpense } from '../features/cost-map/regions'
import { FinancialWorkspaceContext } from '../features/workspace/financialAccounts'
import api from '../lib/api'
import { setOrgCurrency } from '../lib/format'
import CostMap from '../pages/CostMap'
import { useOrgStore } from '../store/orgStore'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))

const expenses: RegionExpense[] = [
  {
    region: 'eu-west-1', cloud_type: 'alibaba', label: 'London', label_zh: '伦敦',
    total_cost: 40, resource_count: 2, pct: 50,
    location_kind: 'region', coordinates: { lat: 51.51, lon: -0.13 },
  },
  {
    region: 'eu-west-1', cloud_type: 'aws', label: 'Ireland', label_zh: '爱尔兰',
    total_cost: 30, resource_count: 3, pct: 37.5,
    location_kind: 'region', coordinates: { lat: 53.35, lon: -6.26 },
  },
  {
    region: 'NA', cloud_type: 'alibaba', label: 'North America',
    total_cost: 10, resource_count: 1, pct: 12.5,
    location_kind: 'billing_area', coordinates: null,
  },
]
const yuan = new Intl.NumberFormat(undefined, { style: 'currency', currency: 'CNY' })

afterEach(() => {
  act(() => {
    useOrgStore.getState().clearOrg()
    setOrgCurrency('USD')
  })
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

it('plots provider-specific regions and lets users inspect billing areas through the breakdown', async () => {
  useOrgStore.getState().setCurrentOrg({ id: 'billing-org', name: 'Billing', slug: 'billing' })
  setOrgCurrency('CNY')
  vi.mocked(api.get).mockImplementation(async url => {
    if (!url.endsWith('/region-expenses')) throw Error(`Unexpected cost map request: ${url}`)
    return { data: { expenses, total_cost: 80, start_date: '2026-11-01', end_date: '2026-11-30' } }
  })
  vi.stubGlobal('fetch', vi.fn(async () => ({
    ok: true,
    json: async () => ({
      type: 'Topology', arcs: [], objects: { countries: { type: 'GeometryCollection', geometries: [] } },
    }),
  })))
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(<QueryClientProvider client={client}><MemoryRouter><CostMap /></MemoryRouter></QueryClientProvider>)

  const map = await screen.findByRole('region', { name: 'Cloud Region Spend' })
  const london = await within(map).findByRole('button', { name: 'London · Alibaba Cloud · eu-west-1' })
  const ireland = within(map).getByRole('button', { name: /Ireland · .* · eu-west-1/ })
  const londonColor = (london.firstElementChild as HTMLElement).style.backgroundColor
  const irelandColor = (ireland.firstElementChild as HTMLElement).style.backgroundColor
  expect(londonColor).not.toBe('')
  expect(irelandColor).not.toBe('')
  expect(londonColor).not.toBe(irelandColor)
  expect(within(map).queryByRole('button', { name: /North America/ })).not.toBeInTheDocument()
  await userEvent.click(london)
  expect(london).toHaveAttribute('aria-pressed', 'true')
  expect(within(map).getByText(yuan.format(40))).toBeVisible()
  expect(screen.getByText(yuan.format(80))).toBeVisible()
  expect(within(map).getByRole('link', { name: 'Region Breakdown' })).toHaveAttribute('href', '#cost-map-regions')

  await chooseOption(within(map).getByRole('combobox', { name: 'Cloud provider' }), 'Alibaba Cloud')
  expect(ireland).not.toBeInTheDocument()
  const breakdown = screen.getByRole('table', { name: 'Region Breakdown' })
  const area = within(breakdown).getByRole('button', { name: 'North America · Alibaba Cloud · NA' })
  expect(within(breakdown).getByText('Billing area')).toBeVisible()
  await userEvent.click(area)
  expect(area).toHaveAttribute('aria-pressed', 'true')
  expect(within(map).getByRole('heading', { name: 'Region details' })).toHaveFocus()
  expect(within(map).getByText(yuan.format(10))).toBeVisible()
})

it('uses authorized account currencies and keeps budget organization selection in the current tab', async () => {
  const workspace = { id: 'billing-workspace', name: 'Billing' }
  const pre = { id: 'pre-org', slug: 'pre', name: 'Pre-production', workspace }
  const prod = { id: 'prod-org', slug: 'prod', name: 'Production', workspace }
  useOrgStore.getState().setMemberships([pre, prod], [workspace])
  useOrgStore.getState().setCurrentOrg(pre)
  setOrgCurrency('CNY')
  vi.mocked(api.get).mockImplementation(async url => {
    if (url.endsWith('/expense-accounts')) return { data: { data: [
      { id: 'pre', name: 'Pre-production', currency: 'CNY' },
      { id: 'prod', name: 'Production', currency: 'USD' },
    ] } }
    if (url.endsWith('/region-expenses')) return { data: { expenses: [], total_cost: 0 } }
    if (url.endsWith('/pools/budget-matrix')) return { data: { data: [] } }
    throw Error(`Unexpected cost map request: ${url}`)
  })
  vi.stubGlobal('fetch', vi.fn(async () => ({
    ok: true,
    json: async () => ({ type: 'Topology', arcs: [], objects: { countries: { type: 'GeometryCollection', geometries: [] } } }),
  })))
  render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <FinancialWorkspaceContext.Provider value={workspace}><CostMap /></FinancialWorkspaceContext.Provider>
  </QueryClientProvider>)

  await chooseOption(await screen.findByRole('combobox', { name: 'Cloud account' }), 'Production')
  await waitFor(() => expect(api.get).toHaveBeenCalledWith('/workspaces/billing-workspace/expenses/region-expenses',
    expect.objectContaining({ params: expect.objectContaining({ cloud_account_id: 'prod', currency: 'USD' }) })))

  const budgetTab = screen.getByRole('tab', { name: 'Budget Matrix' })
  await userEvent.click(budgetTab)
  await chooseOption(await screen.findByRole('combobox', { name: 'Resource scope for this operation' }), 'Production')
  expect(budgetTab).toHaveAttribute('aria-selected', 'true')
  await waitFor(() => expect(api.get).toHaveBeenCalledWith('/orgs/prod-org/pools/budget-matrix', expect.anything()))
})
