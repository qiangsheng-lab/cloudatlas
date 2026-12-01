import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'
import Alerts from '../pages/Alerts'
import QuotasBudgets from '../pages/QuotasBudgets'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import { chooseOption } from '../test/chooseOption'

afterEach(() => { cleanup(); vi.restoreAllMocks() })

it.each([['alerts', Alerts], ['budgets', QuotasBudgets]] as const)(
  'uses the selected budget and its own currency when creating an alert from %s', async (page, Page) => {
    const user = userEvent.setup()
    useOrgStore.setState({ currentOrg: { id: 'org', name: 'Test', slug: 'org' } })
    const row = { pool_id: 'shared', pool_name: 'Shared', period_start: '2026-10-01', period_end: '2026-12-31',
      budget: 200, actual: 120, utilization_pct: 60, status: 'on_track', period: 'quarterly' }
    vi.spyOn(api, 'get').mockImplementation(async url => ({ data: {
      data: url.endsWith('budget-matrix') ? [
        { ...row, budget_id: 'usd', budget_name: 'Platform dollars', currency: 'USD' },
        { ...row, budget_id: 'cny', budget_name: 'Platform yuan', currency: 'CNY' },
      ] : [],
      meta: { total: 0, page: 1, per_page: 50, total_pages: 0 },
    } }))
    const post = vi.spyOn(api, 'post').mockResolvedValue({ data: {} })
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(<MemoryRouter><QueryClientProvider client={client}><Page /></QueryClientProvider></MemoryRouter>)
    if (page === 'budgets') await user.click(await screen.findByText(/Alert Rules \(/i))
    await user.click(await screen.findByRole('button', { name: page === 'alerts' ? '+ New Alert' : '+ Add Alert Rule' }))
    const dialog = within(await screen.findByRole('dialog'))
    const select = await dialog.findByRole('combobox', { name: 'Budget' })
    await chooseOption(select, /Platform yuan/)
    await user.click(dialog.getByRole('radio', { name: /absolute/i }))
    expect(dialog.getByRole('spinbutton')).toHaveAccessibleName(/CNY/)
    await user.clear(dialog.getByRole('spinbutton'))
    await user.type(dialog.getByRole('spinbutton'), '99.5')
    await user.click(dialog.getByRole('button', { name: 'Create Alert' }))
    await waitFor(() => expect(post).toHaveBeenCalledWith('/orgs/org/alerts', {
      budget_id: 'cny', alert_type: 'absolute', threshold: 99.5, description: '',
    }))
  })
