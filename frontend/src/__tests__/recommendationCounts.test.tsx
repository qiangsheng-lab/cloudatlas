import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'
import api, { paginatedGet } from '../lib/api'
import Recommendations from '../pages/Recommendations'
import { useOrgStore } from '../store/orgStore'

vi.mock('../lib/api', () => ({ default: { post: vi.fn() }, paginatedGet: vi.fn() }))

afterEach(() => {
  act(() => useOrgStore.getState().clearOrg())
  vi.clearAllMocks()
})

it('counts all matching findings, resets category paging and recovers when the last page is dismissed', async () => {
  useOrgStore.getState().setCurrentOrg({ id: 'org', name: 'Billing', slug: 'billing' })
  let idle = 51
  const group = (count: number) => ({
    count, potential_savings: count * 2, current_monthly_cost: count * 5, latest_dismissed_at: null,
  })
  vi.mocked(paginatedGet).mockImplementation(async (_url, params) => {
    const page = Number(params?.page)
    const total = params?.category === 'idle' ? idle : idle + 1
    const offset = (page - 1) * 50
    const data = Array.from({length: Math.max(0, Math.min(50, total - offset))}, (_, i) => ({
      id: String(offset + i), title: 'Finding ' + (offset + i), description: '', status: 'active',
      rec_type: offset + i < idle ? 'abandoned_instance' : 's3_intelligent_tiering',
      potential_savings: 2, current_monthly_cost: 5,
    }))
    return { data, meta: { total, page, per_page: 50, total_pages: Math.ceil(total / 50),
      categories: { all: group(idle + 1), idle: group(idle), storage: group(1) } } }
  })
  vi.mocked(api.post).mockImplementation(async () => { idle--; return { data: {} } })
  const client = new QueryClient({defaultOptions:{queries:{retry:false}}})
  render(<QueryClientProvider client={client}><MemoryRouter><Recommendations /></MemoryRouter></QueryClientProvider>)

  expect(await screen.findByText('50 on this page · 52 matching recommendations')).toBeVisible()
  fireEvent.click(screen.getByTestId('next-page'))
  expect(await screen.findByText('2 on this page · 52 matching recommendations')).toBeVisible()
  fireEvent.click(screen.getByRole('button', {name:/Idle 51/}))
  expect(await screen.findByText('Showing 1–50 of 51')).toBeVisible()
  expect(screen.getByRole('button', {name:/Storage 1/})).toBeVisible()
  expect(screen.getByRole('button', {name:/All 52/})).toBeVisible()
  fireEvent.click(screen.getByTestId('next-page'))
  expect(await screen.findByText('1 on this page · 51 matching recommendations')).toBeVisible()
  fireEvent.click(screen.getByRole('button', {name:'Dismiss'}))
  await waitFor(() => expect(screen.getByText('Showing 1–50 of 50')).toBeVisible())
  expect(screen.getByRole('button', {name:/Idle 50/})).toHaveAttribute('aria-pressed','true')
  expect(screen.getByTestId('next-page')).toBeDisabled()
})

it('keeps the displayed rows and their own totals together while a different category is loading', async () => {
  useOrgStore.getState().setCurrentOrg({ id: 'org', name: 'Billing', slug: 'billing' })
  let release!: () => void
  const pending = new Promise<void>(resolve => { release = resolve })
  vi.mocked(paginatedGet).mockImplementation(async (_url, params) => {
    const idle = params?.category === 'idle'
    if (idle) await pending
    const ids = idle ? ['one'] : ['one','two']
    const categories = {
      all: { count: 2, potential_savings: 27, current_monthly_cost: 50 },
      idle: { count: 1, potential_savings: 7, current_monthly_cost: 10 },
    }
    return { data: ids.map(id => ({ id, title: id, description: '', status: 'active', rec_type: 'abandoned_instance',
      potential_savings: id === 'one' ? 7 : 20, current_monthly_cost: id === 'one' ? 10 : 40 })),
      meta: { total: ids.length, page: 1, total_pages: 1, per_page: 50, categories } }
  })
  const client = new QueryClient({defaultOptions:{queries:{retry:false}}})
  render(<QueryClientProvider client={client}><MemoryRouter><Recommendations /></MemoryRouter></QueryClientProvider>)
  const oldCount = await screen.findByText('2 on this page · 2 matching recommendations')
  const oldRow = screen.getByRole('button', { name: 'two' })
  const filter = screen.getByRole('button', { name: 'Idle 1' })
  fireEvent.click(filter)
  await waitFor(() => expect(oldRow.closest('[aria-busy="true"]')).not.toBeNull())
  expect(oldCount).toBeVisible()
  expect(oldRow).toBeVisible()
  expect((oldRow.closest('[aria-busy]') as HTMLElement).inert).toBe(true)
  expect(screen.getByRole('status')).toHaveTextContent('Updating results')
  expect(filter).toBeEnabled()
  await act(async () => release())
  expect(await screen.findByText('1 on this page · 1 matching recommendation')).toBeVisible()
  expect(screen.queryByRole('button', { name: 'two' })).toBeNull()
  expect(filter).toBe(screen.getByRole('button', { name: 'Idle 1' }))
})
