import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router-dom'
import { beforeEach, expect, it, vi } from 'vitest'
import type { ReactNode } from 'react'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import CloudAccounts from '../pages/CloudAccounts'
import { BusinessDirectory } from '../features/workspace/BusinessDirectory'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))
const ws = { id: 'workspace', name: 'Directory' }
const base = '/workspaces/' + ws.id
const service = { id: 'gw', name: 'Gateway', product_id: 'p' }
const products = [{ id: 'p', name: 'API', full_business: true }]
const deployments = [
  { id: 'hk', name: 'a', display_name: 'Hong Kong', service_id: 'gw', set_name: 'HK', bk_set_env: 2 },
  { id: 'new', name: 'b', display_name: 'New installation', service_id: 'gw' },
]
const gatewayPath = {
  id: 'route',
  environment: 2,
  source: { deployment_id: 'hk', name: 'Hong Kong gateway deployment', region: 'cn-hongkong', ingress: { id: 'hk-ci', name: 'HK inner' } },
  target: { deployment_id: 'new', name: 'US gateway deployment', region: 'us-west-1', ingress: { id: 'us-ci', name: 'US inner' } },
  evidence: 'The HK gateway forwards US targets to the US gateway.',
}
let gatewayPaths: Array<typeof gatewayPath>
function show(children: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(<MemoryRouter><QueryClientProvider client={client}>{children}</QueryClientProvider></MemoryRouter>)
}
beforeEach(() => {
  gatewayPaths = []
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
    if (url === base + '/topology/services/' + service.id + '/gateway-paths') return { data: { data: gatewayPaths } }
    if (url === base + '/topology/deployments/hk') return { data: { data: { items: [], can_manage: false } } }
    if (url === base + '/topology/deployments/hk/dependencies') return { data: { data: [], meta: { total: 0, total_pages: 1 } } }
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
  show(<BusinessDirectory workspace={ws} canOpenCatalog={false} />)
  const search = await screen.findByRole('searchbox')
  await userEvent.type(search, 'gateway')
  expect(screen.getAllByRole('button', { name: /gateway/i })).toHaveLength(1)
  expect(screen.getByText('Hong Kong')).toBeVisible()
  expect(screen.getByText('New installation')).toBeVisible()
  expect(screen.getByText('No deployments mapped to a production Set')).toBeVisible()
  expect(screen.queryByRole('heading', { name: 'Internal gateway path' })).toBeNull()
})

it('links from the workspace service directory to the dependency topology for the selected product', async () => {
  function CurrentSearch() {
    return <output data-testid="current-search">{useLocation().search}</output>
  }
  show(<><BusinessDirectory workspace={ws} canOpenCatalog /><CurrentSearch /></>)
  expect(screen.getByRole('link', { name: 'Browse dependency topology' }))
    .toHaveAttribute('href', '/services?view=topology')
  expect(screen.queryByRole('link', { name: 'View product dependencies' })).toBeNull()

  const picker = await screen.findByRole('combobox', { name: 'Business (product)' })
  await chooseOption(picker, 'API')
  const productLink = screen.getByRole('link', { name: 'View product dependencies' })
  const target = new URL(productLink.getAttribute('href')!, 'http://localhost')
  expect(target.pathname).toBe('/services')
  expect(Object.fromEntries(target.searchParams)).toEqual({
    view: 'topology',
    by: 'product',
    subject: 'p',
    tab: 'dependencies',
    network_mode: 'forwarding',
  })

  await userEvent.click(screen.getByRole('button', { name: /^Gateway/ }))
  const search = new URLSearchParams(screen.getByTestId('current-search').textContent ?? '')
  expect(search.get('productId')).toBe('p')
  expect(search.get('serviceId')).toBe('gw')
  expect(productLink).toBeVisible()

  await chooseOption(picker, 'All visible businesses')
  expect(screen.queryByRole('link', { name: 'View product dependencies' })).toBeNull()
})

it('keeps organization topology links out of the workspace-only directory', async () => {
  show(<BusinessDirectory workspace={ws} canOpenCatalog={false} />)
  const picker = await screen.findByRole('combobox', { name: 'Business (product)' })
  await chooseOption(picker, 'API')
  expect(screen.queryByRole('link', { name: 'Browse dependency topology' })).toBeNull()
  expect(screen.queryByRole('link', { name: 'View product dependencies' })).toBeNull()
})

it('shows distinct sources of evidence for all three segments of a declared gateway path', async () => {
  gatewayPaths = [gatewayPath]
  show(<BusinessDirectory workspace={ws} canOpenCatalog={false} />)
  await screen.findByRole('heading', { name: 'Internal gateway path' })
  const graph = screen.getByRole('list', { name: 'Internal gateway path' })
  expect(within(graph).getAllByRole('listitem').map(item => item.textContent)).toEqual([
    'Hong Kong service',
    'Access gateway',
    'Hong Kong gateway',
    'Cross-region forwarding',
    'United States gateway',
    'Route to target',
    'United States target service',
  ])
  expect(screen.getByText(gatewayPath.evidence)).toBeVisible()
  expect(screen.getByRole('link', { name: 'HK inner' })).toHaveAttribute('href', '/cmdb?ci_id=hk-ci')
  expect(screen.getByRole('link', { name: 'US inner' })).toHaveAttribute('href', '/cmdb?ci_id=us-ci')

  const entry = screen.getByRole('button', { name: 'Access gateway' })
  entry.focus()
  await userEvent.keyboard('[Space]')
  expect(entry).toHaveAttribute('aria-pressed', 'true')
  expect(screen.getByText('Registered entry point binding for the source gateway deployment.')).toBeVisible()
  expect(screen.queryByRole('link', { name: 'US inner' })).toBeNull()

  await userEvent.click(screen.getByRole('button', { name: 'Route to target' }))
  expect(screen.getByText(/target deployment and a request trace have yet to be recorded/i)).toBeVisible()
  expect(screen.getByRole('link', { name: 'US inner' })).toBeVisible()
  expect(screen.queryByRole('link', { name: 'HK inner' })).toBeNull()

  const environment = screen.getByRole('combobox', { name: 'Set environment' })
  await chooseOption(environment, 'Experience (pre-release)')
  expect(screen.getByRole('heading', { name: 'Internal gateway path' })).toBeVisible()
  await chooseOption(environment, 'Production')
  expect(screen.queryByRole('heading', { name: 'Internal gateway path' })).toBeNull()
})
