import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { render, screen, within, waitFor, fireEvent } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter, Routes, Route, useLocation, useNavigate } from 'react-router-dom'
import { beforeEach, expect, it, vi } from 'vitest'
import api from '../lib/api'
import { BusinessTopology } from '../features/service-catalog/BusinessTopology'
import { BusinessImpact } from '../features/cmdb/BusinessImpact'
import { buildBusinessTree } from '../features/service-catalog/businessTree'
import type { CatalogData } from '../features/service-catalog/types'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))
vi.mock('../features/cmdb/BusinessViews', () => ({ BusinessViews: () => null }))
const get = vi.mocked(api.get)
const catalog: CatalogData = {
  teams: [{ id: 'dept', name: 'Payments' }],
  products: [{ id: 'p', name: 'Commerce', team_id: 'dept' }],
  applications: [{ id: 'a', name: 'Application', product_id: 'p' }],
  services: [
    { id: 'svc', name: 'Gateway', application_id: 'a' },
    { id: 'legacy', name: 'Legacy', team_id: 'dept' },
  ],
  deployments: [
    { id: 'deploy', name: 'gateway-pre', catalog_service_id: 'svc', is_default: false, ci_count: 1 },
    { id: 'alone', name: 'Pending', catalog_service_id: null, is_default: false, ci_count: 0 },
  ],
  can_edit_catalog: false,
  can_edit_deployments: false,
}
const rootOrg = { id: 'env', slug: 'env', name: 'Pre' }
const meta = { total: 1, page: 1, per_page: 20, total_pages: 1 }
const model = { id: 't', name: 'k8s_node', display_name: 'Node', classification: null, is_builtin: true, ci_count: 1 }
function Checkout() {
  const back = useNavigate(),
    location = useLocation()
  return (
    <>
      <p>{location.search}</p>
      <button onClick={() => back(-1)}>Return</button>
    </>
  )
}
function show(url: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[url]}>
        <Routes>
          <Route path="/services" element={<BusinessTopology org={rootOrg} data={catalog} />} />
          <Route path="/cmdb" element={<Checkout />} />
          <Route path="/impact" element={<BusinessImpact orgId="env" ciId="node" />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  )
}
beforeEach(() => {
  get.mockReset()
})
it('keeps unassigned deployments and legacy services in the environment tree', () => {
  const { nodes } = buildBusinessTree(catalog, { root: 'Root', unmapped: 'Unmapped', noApp: 'No app' })
  expect(nodes.get('service/legacy')?.parent?.parent?.id).toBe('dept')
  expect(nodes.get('deployment/alone')?.parent?.name).toBe('Unmapped')
})
it('shows isolated CIs at the root, can filter by direct binding, and restores a scoped CI drilldown on Back', async () => {
  get.mockImplementation(async (url, config) => {
    if (url.endsWith('/cis')) return { data: { data: [{ id: 'alone', name: 'Isolated' }], meta } }
    if (url.endsWith('/dependencies'))
      return {
        data: {
          data: {
            subject: { id: 'svc', name: 'Gateway' },
            direct: 0,
            total_cis: 1,
            services: 1,
            nodes: [model],
            groups: [],
            items: [{ id: 'node', name: 'node-07', ci_type_id: 't', depth: 2, path: [] }],
          },
          meta,
        },
      }
    throw Error(String(config?.params))
  })
  show('/services')
  expect(await screen.findByText('Isolated')).toBeVisible()
  await chooseOption(screen.getByRole('combobox', { name: 'Deployment binding' }), 'No direct binding')
  expect(get).toHaveBeenCalledWith(
    '/orgs/env/cis',
    expect.objectContaining({ params: expect.objectContaining({ binding: 'unbound' }) }),
  )
  const tree = screen.getByRole('navigation', { name: 'Business directory' })
  fireEvent.change(within(tree).getByRole('searchbox'), { target: { value: 'Gateway' } })
  await userEvent.click(within(tree).getByRole('link', { name: 'Gateway' }))
  await screen.findByRole('link', { name: 'Business impact of node-07' })
  await chooseOption(screen.getByRole('combobox', { name: 'Connection' }), 'Indirect CIs')
  await userEvent.click(await screen.findByRole('link', { name: 'Business impact of node-07' }))
  expect(screen.getByText(/panel=impact/)).toHaveTextContent('ci=node&org=env')
  await userEvent.click(screen.getByRole('button', { name: 'Return' }))
  expect(await screen.findByRole('link', { name: 'Business impact of node-07' })).toBeVisible()
  expect(screen.getByRole('combobox', { name: 'Connection' })).toHaveTextContent('Indirect CIs')
})
it('rejects a foreign environment link without a business query', async () => {
  show('/services?org=another&by=service&subject=svc')
  expect(screen.getByRole('alert')).toHaveTextContent('different resource scope')
  expect(get).not.toHaveBeenCalled()
})
it('loads other deployments and their evidence on expansion with independent distances', async () => {
  const step = {
    id: 'binding',
    source_id: 'deploy',
    source_name: 'gateway-pre',
    target_id: 'node',
    target_name: 'node-07',
    directed: true,
    reversed: false,
    channel: 'service',
    relation: 'primary',
    label: 'primary',
  }
  const row = {
    kind: 'service',
    id: 'svc',
    service_id: 'svc',
    name: 'Gateway',
    min_hops: 0,
    deployment_count: 2,
    team_name: 'Payments',
    witness: { deployment_name: 'gateway-pre', owner_name: 'Sara', steps: [step] },
  }
  get.mockImplementation(async (_url, options) => {
    const p = options?.params as { service_id?: string }
    return {
      data: {
        data: {
          summary: { services: 1, deployments: 2, unmapped_deployments: 0 },
          items: p.service_id ? [{ ...row, id: 'deploy', name: 'gateway-pre', kind: 'deployment' }] : [row],
        },
        meta,
      },
    }
  })
  show('/impact')
  await userEvent.click(await screen.findByText('All matching deployments (2)'))
  await waitFor(() =>
    expect(get).toHaveBeenCalledWith(
      '/orgs/env/cis/node/business-impact',
      expect.objectContaining({
        params: expect.objectContaining({ service_id: 'svc', group: 'deployment', distance: 'all' }),
      }),
    ),
  )
  await userEvent.click(await screen.findByText('View dependency path for gateway-pre'))
  const opened = screen.getByText('View dependency path for gateway-pre').closest('details')!
  expect(opened.open).toBe(true)
  expect(within(opened).getByRole('link', { name: 'node-07' })).toHaveAttribute('href', '/ci-topology?view=graph&ci=node')
})
