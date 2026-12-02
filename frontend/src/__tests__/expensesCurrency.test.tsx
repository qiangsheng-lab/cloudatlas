import { afterEach, describe, expect, it, vi } from 'vitest'
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router-dom'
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
    render(<QueryClientProvider client={client}><MemoryRouter><Expenses /></MemoryRouter></QueryClientProvider>)

    const row = (await screen.findByText('server')).closest('tr')!
    expect(within(row).getByText(/¥123\.45/)).toBeInTheDocument()
    expect(screen.getAllByText(/¥123\.45/).length).toBeGreaterThan(1)

    act(() => setOrgCurrency('USD'))
    await waitFor(() => expect(screen.getAllByText(/\$123\.45/).length).toBeGreaterThan(0))
    expect(within(screen.getByText('server').closest('tr')!).getByText(/¥123\.45/)).toBeInTheDocument()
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
      <FinancialWorkspaceContext.Provider value={workspace}><MemoryRouter><Expenses /></MemoryRouter></FinancialWorkspaceContext.Provider>
    </QueryClientProvider>)
    await screen.findByText('All charges')
    await chooseOption(screen.getByRole('combobox', { name: 'All Cloud Accounts' }), 'Production')
    expect(await screen.findByText('Production charge')).toBeInTheDocument()
    expect(screen.queryByText('All charges')).not.toBeInTheDocument()
    expect(paginatedGet).toHaveBeenLastCalledWith(base, expect.objectContaining({ cloud_account_id: 'prod', currency: 'CNY', page: 1 }), expect.any(AbortSignal))
    await waitFor(() => expect(vi.mocked(api.get).mock.calls.filter(([url, config]) =>
      url.startsWith(base + '/summary?') && accountId(config?.params) === 'prod')).toHaveLength(2))
  })

  it('loads a fresh financial account directory when permission visibility changes', async () => {
    const workspace = { id: 'workspace', name: 'Business' }
    let authorized = true
    vi.mocked(api.get).mockImplementation(async (url: string) => ({
      data: { data: url.endsWith('/expense-accounts') && authorized
        ? [{ id: 'account', name: 'Account', currency: 'CNY' }]
        : url.endsWith('/facets') ? { services: [], types: [], regions: [] } : [] },
    }))
    vi.mocked(paginatedGet).mockResolvedValue({
      data: [{ id: '1', date: '2026-10-01', cloud_resource_id: 'resource-7', resource_name: 'Authorized charge', cost: 11, currency: 'CNY' }],
      meta: { total: 1, page: 1, per_page: 50, total_pages: 1 },
    })
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } })
    const view = (visibilityRevision: string) => <QueryClientProvider client={queryClient}><MemoryRouter>
      <FinancialWorkspaceContext.Provider value={{ ...workspace, visibilityRevision }}>
        <Expenses />
      </FinancialWorkspaceContext.Provider>
    </MemoryRouter></QueryClientProvider>
    const test = render(view('v1'))
    await screen.findByText('Authorized charge')
    authorized = false
    test.rerender(view('v2'))
    expect(screen.queryByText('Authorized charge')).not.toBeInTheDocument()
    await waitFor(() => expect(vi.mocked(api.get).mock.calls.filter(([url]) => url.endsWith('/expense-accounts'))).toHaveLength(2))
  })

  it('uses the deep-linked service and keeps rows in-place until a resource search resolves', async () => {
    const workspace = { id: 'workspace', name: 'Business', visibilityRevision: 'v1' }
    const base = '/workspaces/workspace/expenses'
    let completeSearch: (() => void) | undefined
    const page = (name: string) => ({
      data: [{ id: name, date: '2026-10-01', cloud_resource_id: 'resource-7',
        resource_name: name, service_name: 'oss', cost: 11, currency: 'CNY' }],
      meta: { total: 1, page: 1, per_page: 50, total_pages: 1 },
    })
    vi.mocked(api.get).mockImplementation(async url => ({
      data: { data: url.endsWith('/expense-accounts')
        ? [{ id: 'account', name: 'Account', currency: 'CNY' }]
        : url.endsWith('/facets') ? { services: ['oss', 'ecs'], types: [], regions: [] }
          : url.includes('/summary?') ? { total_cost: 11 } : [] },
    }))
    vi.mocked(paginatedGet).mockImplementation(async (_url, params) => {
      if (params?.q) {
        await new Promise<void>(resolve => { completeSearch = resolve })
        return page('Search result') as Awaited<ReturnType<typeof paginatedGet>>
      }
      return page('Original line') as Awaited<ReturnType<typeof paginatedGet>>
    })
    function CurrentUrl() {
      return <output aria-label="Current query">{useLocation().search}</output>
    }
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <FinancialWorkspaceContext.Provider value={workspace}>
        <MemoryRouter initialEntries={['/expenses?service_name=oss']}><Expenses /><CurrentUrl /></MemoryRouter>
      </FinancialWorkspaceContext.Provider>
    </QueryClientProvider>)
    const firstRow = await screen.findByText('Original line')
    const servicePicker = screen.getByRole('combobox', { name: 'Cloud service' })
    expect(paginatedGet).toHaveBeenCalledWith(base, expect.objectContaining({ service_name: 'oss' }), expect.any(AbortSignal))
    const search = screen.getByRole('searchbox', { name: 'Resource name or ID' })
    fireEvent.change(search, { target: { value: 'resource-7' } })
    fireEvent.submit(search.closest('form')!)
    await waitFor(() => expect(completeSearch).toBeDefined())
    expect(screen.getByRole('combobox', { name: 'Cloud service' })).toBe(servicePicker)
    expect(firstRow).toBeInTheDocument()
    expect((firstRow.closest('[aria-busy="true"]') as HTMLElement).inert).toBe(true)
    expect(screen.getByLabelText('Current query')).toHaveTextContent('service_name=oss&q=resource-7')
    await act(async () => completeSearch?.())
    expect(await screen.findByText('Search result')).toBeInTheDocument()
    expect(screen.queryByText('Original line')).not.toBeInTheDocument()
  })

  it('applies custom dates only after a valid confirmation and resets the active filters', async () => {
    useOrgStore.getState().setCurrentOrg({ id: 'org-001', name: 'Acme', slug: 'acme' })
    vi.mocked(api.get).mockImplementation(async (url: string) => ({
      data: { data: url.includes('/summary?') ? { total_cost: 0 } : [] },
    }))
    vi.mocked(paginatedGet).mockResolvedValue({
      data: [], meta: { total: 0, page: 1, per_page: 50, total_pages: 0 },
    })
    function CurrentUrl() {
      return <output aria-label="Current query">{useLocation().search}</output>
    }
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={['/expenses?start_date=2026-10-01&end_date=2026-10-07&service_name=oss']}>
        <Expenses /><CurrentUrl />
      </MemoryRouter>
    </QueryClientProvider>)

    fireEvent.click(await screen.findByRole('button', { name: /Custom dates/ }))
    const dialog = screen.getByRole('dialog', { name: 'Custom dates' }) as HTMLDialogElement
    fireEvent.change(within(dialog).getByLabelText(/end date/i), { target: { value: '2026-09-30' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Apply dates' }))
    expect(within(dialog).getByRole('alert')).toHaveTextContent('Enter a valid date range')
    expect(screen.getByLabelText('Current query')).toHaveTextContent('end_date=2026-10-07')

    act(() => dialog.close())
    await waitFor(() => expect(dialog).not.toBeInTheDocument())
    fireEvent.click(screen.getByRole('button', { name: /Custom dates/ }))
    const reopened = screen.getByRole('dialog', { name: 'Custom dates' })
    const endDate = within(reopened).getByLabelText(/end date/i)
    expect(endDate).toHaveValue('2026-10-07')
    fireEvent.change(endDate, { target: { value: '2026-10-14' } })
    fireEvent.click(within(reopened).getByRole('button', { name: 'Apply dates' }))
    await waitFor(() => expect(paginatedGet).toHaveBeenLastCalledWith('/orgs/org-001/expenses/explorer',
      expect.objectContaining({ start_date: '2026-10-01', end_date: '2026-10-14', service_name: 'oss' }), expect.any(AbortSignal)))
    expect(screen.getByRole('button', { name: 'Remove custom dates' })).toHaveTextContent('2026-10-14')

    fireEvent.click(screen.getByRole('button', { name: 'Reset filters' }))
    await waitFor(() => expect(screen.getByLabelText('Current query')).toBeEmptyDOMElement())
    expect(screen.queryByRole('button', { name: 'Remove custom dates' })).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: '30d' })).toHaveAttribute('aria-pressed', 'true')
  })

  it('restores the previous-period chart and filters the charge list by a ranked account', async () => {
    const workspace = { id: 'workspace', name: 'Business', visibilityRevision: 'v1' }
    const base = '/workspaces/workspace/expenses'
    vi.mocked(api.get).mockImplementation(async url => {
      if (url.endsWith('/expense-accounts')) {
        return { data: { data: [{ id: 'prod', name: 'Production', currency: 'CNY' }] } }
      }
      if (url.includes('/by-service?')) return { data: { data: [{ service_name: 'oss', cost: 22 }] } }
      if (url.includes('/by-cloud?')) return { data: { data: [{ cloud_account_id: 'prod', account_name: 'Production', cost: 22 }] } }
      if (url.includes('/summary?')) return { data: { data: { total_cost: 22 } } }
      if (url.includes('/trend?')) {
        return { data: { data: [{ date: url.includes('2026-09-24') ? '2026-09-24' : '2026-10-01', cost: 22 }] } }
      }
      return { data: { data: { services: ['oss'], types: [], regions: [] } } }
    })
    vi.mocked(paginatedGet).mockResolvedValue({ data: [], meta: { total: 0, page: 1, per_page: 50, total_pages: 0 } })
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <FinancialWorkspaceContext.Provider value={workspace}>
        <MemoryRouter initialEntries={['/expenses?start_date=2026-10-01&end_date=2026-10-07']}><Expenses /></MemoryRouter>
      </FinancialWorkspaceContext.Provider>
    </QueryClientProvider>)

    const comparison = await screen.findByRole('button', { name: 'Previous period' })
    await waitFor(() => expect(api.get).toHaveBeenCalledWith(
      base + '/trend?start_date=2026-09-24&end_date=2026-09-30',
      expect.objectContaining({ params: expect.objectContaining({ currency: 'CNY' }) }),
    ))
    expect(comparison).toHaveAttribute('aria-pressed', 'true')
    fireEvent.click(comparison)
    expect(comparison).toHaveAttribute('aria-pressed', 'false')
    fireEvent.click(screen.getByRole('button', { name: 'Week' }))
    expect(screen.getByRole('button', { name: 'Week' })).toHaveAttribute('aria-pressed', 'true')

    const breakdown = screen.getByRole('region', { name: 'Spend breakdown' })
    await chooseOption(within(breakdown).getByRole('combobox', { name: 'Breakdown dimension' }), 'Cloud account')
    fireEvent.click(await within(breakdown).findByRole('button', { name: 'Filter by Production' }))
    await waitFor(() => expect(paginatedGet).toHaveBeenLastCalledWith(base, expect.objectContaining({
      cloud_account_id: 'prod', currency: 'CNY', page: 1, start_date: '2026-10-01', end_date: '2026-10-07',
    }), expect.any(AbortSignal)))
  })

})
