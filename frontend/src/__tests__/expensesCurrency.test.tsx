import { afterEach, describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import Expenses from '../pages/Expenses'
import { setOrgCurrency } from '../lib/format'
import { useOrgStore } from '../store/orgStore'
import { FinancialWorkspaceContext } from '../features/workspace/financialAccounts'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({
  default: { get: vi.fn() },
  paginatedGet: vi.fn(),
}))

import api, { paginatedGet } from '../lib/api'

describe('Expenses currency', () => {
  afterEach(() => {
    act(() => {
      useOrgStore.getState().clearOrg()
      setOrgCurrency('USD')
    })
    vi.clearAllMocks()
  })

  it('displays the workspace currency and preserves the line item currency', async () => {
    act(() => {
      useOrgStore.getState().setCurrentOrg({ id: 'org-001', name: 'Acme', slug: 'acme' })
      setOrgCurrency('CNY')
    })
    vi.mocked(api.get).mockImplementation(async (url: string) => ({
      data: { data: url.includes('/summary?') ? { total_cost: 123.45 } : [] },
    }))
    vi.mocked(paginatedGet).mockResolvedValue({
      data: [{ id: '1', date: '2026-10-01', cloud_resource_id: 'i-1', resource_name: 'server', service_name: 'ECS', cloud_region: 'cn-hangzhou', cost: 123.45, currency: 'CNY' }],
      meta: { total: 1, page: 1, per_page: 50, total_pages: 1 },
    })
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(<QueryClientProvider client={client}><Expenses /></QueryClientProvider>)

    const row = (await screen.findByText('server')).closest('tr')!
    expect(within(row).getByText(/¥123\.45/)).toBeInTheDocument()
    expect(screen.getAllByText(/¥123\.45/).length).toBeGreaterThan(1)

    act(() => setOrgCurrency('USD'))
    expect(screen.getAllByText(/\$123\.45/).length).toBeGreaterThan(0)
    expect(within(row).getByText(/¥123\.45/)).toBeInTheDocument()
  })

  it('uses the financial directory and updates line items and both comparison periods when selecting production', async () => {
    const workspace = { id: 'workspace', name: 'Business' }
    const accountId = (params: unknown) => (params as { cloud_account_id?: string } | undefined)?.cloud_account_id
    useOrgStore.getState().setMemberships([{ id: 'legacy-pre', name: 'Operations', slug: 'ops', workspace }], [workspace])
    const base = '/workspaces/workspace/expenses'
    vi.mocked(api.get).mockImplementation(async (url, options) => {
      if (url === '/workspaces/workspace/expense-accounts') return { data: { data: [
        { id: 'pre', name: 'Pre-production', currency: 'CNY' }, { id: 'prod', name: 'Production', currency: 'CNY' },
      ] } }
      if (!url.startsWith(base)) throw Error('Unexpected reporting scope')
      return { data: { data: url.includes('/summary?') ? { total_cost: accountId(options?.params) ? 11 : 22 } : [] } }
    })
    vi.mocked(paginatedGet).mockImplementation(async (_url, params) => ({
      data: [{ id: 'row', date: '2026-10-01', cloud_resource_id: 'r', resource_name: params?.cloud_account_id === 'prod' ? 'Production charge' : 'All charges',
        cost: 11, currency: 'CNY' }], meta: { total: 1, page: 1, per_page: 50, total_pages: 1 },
    }) as Awaited<ReturnType<typeof paginatedGet>>)
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <FinancialWorkspaceContext.Provider value={workspace}><Expenses /></FinancialWorkspaceContext.Provider>
    </QueryClientProvider>)
    await screen.findByText('All charges')
    await chooseOption(screen.getByRole('combobox', { name: 'All Cloud Accounts' }), 'Production')
    expect(await screen.findByText('Production charge')).toBeInTheDocument()
    expect(screen.queryByText('All charges')).not.toBeInTheDocument()
    expect(paginatedGet).toHaveBeenLastCalledWith(base, expect.objectContaining({ cloud_account_id: 'prod', currency: 'CNY', page: 1 }))
    await waitFor(() => expect(vi.mocked(api.get).mock.calls.filter(([url, config]) =>
      url.startsWith(base + '/summary?') && accountId(config?.params) === 'prod')).toHaveLength(2))
  })
})
