import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { beforeEach, expect, it, vi } from 'vitest'
import type { ReactNode } from 'react'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import CloudAccounts from '../pages/CloudAccounts'
import { BusinessDirectory } from '../features/workspace/BusinessDirectory'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))
const ws = { id: 'workspace', name: 'Directory' }
const base = '/workspaces/' + ws.id
const service = { id: 'gw', name: 'Gateway', product_id: 'p' }
const products = [{ id: 'p', name: 'API', full_business: true }]
const deployments = [
  { id: 'hk', name: 'a', display_name: 'Hong Kong', service_id: 'gw', set_name: 'HK', bk_set_env: 2 },
  { id: 'new', name: 'b', display_name: 'New installation', service_id: 'gw' },
]
function show(children: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(<MemoryRouter><QueryClientProvider client={client}>{children}</QueryClientProvider></MemoryRouter>)
}
beforeEach(() => {
  useOrgStore.setState({ currentOrg: null, organizations: [] })
  vi.mocked(api.get).mockImplementation(async url => {
    if (url === '/workspaces') return { data: { data: [ws] } }
    if (url === base + '/visibility') return { data: { data: { revision: 'one' } } }
    if (url === base + '/cloud-accounts') {
      const data = ['Pre', 'Production'].map((name, i) => ({
        id: String(i), name, provider: 'alibaba', is_active: true, credential_status: 'configured',
        access_key_tail: i ? '4321' : '1234', can_manage: false,
      }))
      return { data: { data, can_create: false, can_grant: false } }
    }
    if (url === base + '/topology') return { data: { data: { products, services: [service], deployments } } }
    throw new Error('Unexpected request: ' + url)
  })
})

it('offers identical read-only collection actions while keeping local maintenance private', async () => {
  show(<CloudAccounts />)
  for (const [name, tail] of [['Pre', '1234'], ['Production', '4321']]) {
    const row = (await screen.findByRole('cell', { name })).closest('tr')!
    expect(within(row).getByText(new RegExp(tail))).toBeVisible()
    expect(within(row).getByRole('button', { name: 'Test' })).toBeVisible()
    expect(within(row).getByRole('button', { name: 'Sync' })).toBeVisible()
    expect(within(row).getByRole('link', { name: 'Billing Import' })).toHaveAttribute('href','/billing-import?account='+(name==='Pre'?'0':'1'))
    expect(within(row).queryByRole('button', { name: /edit|delete/i })).toBeNull()
  }
  expect(screen.queryByRole('button', { name: /add account/i })).toBeNull()
  expect(screen.queryByRole('combobox')).toBeNull()
  expect(screen.queryByRole('button',{name:'Connection maintenance'})).toBeNull()
})
it('finds a single logical service and preserves the deployment without a Set', async () => {
  show(<BusinessDirectory workspace={ws} legacy={false} />)
  const search = await screen.findByRole('searchbox')
  await userEvent.type(search, 'gateway')
  expect(screen.getAllByRole('button', { name: /gateway/i })).toHaveLength(1)
  expect(screen.getByText('Hong Kong')).toBeVisible()
  expect(screen.getByText('New installation')).toBeVisible()
  expect(screen.getByText('No deployments mapped to a production Set')).toBeVisible()
})
