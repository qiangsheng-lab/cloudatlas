import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter, useLocation } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'
import ModelTopology from '../pages/ModelTopology'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))
const get = vi.mocked(api.get)
const org = { id: 'pre', name: 'Pre-production', slug: 'pre' }
const subject = { id: 'pay', name: 'Payment service', code: 'billing-api', deployments: 1 }
const type = { id: 'pod', name: 'k8s_pod', display_name: 'Pod', is_builtin: true, classification: 'container', ci_count: 1 }
const binding = { id: 'binding', channel: 'service', kind: 'service', label: 'primary', directed: true, reversed: false,
  source: 'services', source_id: 'deploy', source_name: 'Pre deployment', target: 'pod', target_id: 'root', target_name: 'Bound workload' }
const upstream = { ...binding, id: 'edge', channel: 'parent', kind: 'parent', label: 'Parent of', reversed: true,
  source: 'pod', source_id: 'leaf', source_name: 'Upstream pod', target_id: 'root' }
const item = { id: 'leaf', name: 'Upstream pod', ci_type_id: type.id, depth: 1, path: [binding, upstream] }
const report = { subject, services: 1, direct: 1, total_cis: 2, nodes: [type],
  groups: [{ channel: 'service', source: 'services', target: 'pod', relation: 'binding', kind: 'service', label: 'primary', directed: true, count: 1 }],
  items: [item] }

function CurrentUrl() {
  return <output data-testid="url">{useLocation().search}</output>
}
function show(search: string) {
  useOrgStore.getState().setCurrentOrg(org)
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(<MemoryRouter initialEntries={['/model-topology?layer=perspective' + search]}>
    <QueryClientProvider client={client}><ModelTopology /><CurrentUrl /></QueryClientProvider>
  </MemoryRouter>)
}
afterEach(() => { cleanup(); get.mockReset() })

it('preserves the actual intermediate CI and stored direction in a filtered, shareable path', async () => {
  get.mockImplementation(async (url, config) => {
    if (url.endsWith('/subjects')) return { data: { data: [subject] } }
    if (!url.endsWith('/dependencies')) throw new Error('Unexpected query')
    const filters = config?.params as { search?: string } | undefined
    const matched = filters?.search !== 'missing'
    return { data: { data: { ...report, items: matched ? [item] : [] }, meta: { total: +matched, page: 1, total_pages: +matched, per_page: 20 } } }
  })
  show('&org=pre&by=service&subject=pay&direction=upstream&hops=1&ciType=pod&distance=indirect&pathCI=leaf')
  const path = await screen.findByRole('list', { name: 'One shortest dependency path' })
  expect(within(path).getByText('Pre deployment')).toBeInTheDocument()
  expect(within(path).getByRole('link', { name: 'Bound workload' })).toHaveAttribute('href', '/ci-topology?view=graph&ci=root&org=pre')
  expect(within(path).getByText('Parent of')).toHaveTextContent('← Parent of · Upstream')
  expect(within(path).getByRole('link', { name: 'Upstream pod' })).toHaveAttribute('href', '/ci-topology?view=graph&ci=leaf&org=pre')
  expect(get).toHaveBeenCalledWith(expect.stringContaining('/orgs/pre/'), expect.objectContaining({
    params: expect.objectContaining({ direction: 'upstream', hops: '1', ci_type_id: 'pod', distance: 'indirect', by: 'service', subject: 'pay' }),
  }))
  const search = screen.getByRole('searchbox', { name: 'Find a CI' })
  await userEvent.type(search, 'missing')
  expect(await screen.findByText('No CIs match these filters.')).toBeInTheDocument()
  expect(search).toHaveFocus()
  expect(screen.getByTestId('url')).toHaveTextContent('match=missing')
  expect(screen.getByTestId('url')).not.toHaveTextContent('pathCI=')
  await userEvent.click(screen.getByRole('button', { name: 'Clear result filters' }))
  expect(await screen.findByRole('link', { name: 'Upstream pod' })).toBeInTheDocument()
  expect(screen.getByTestId('url')).toHaveTextContent('subject=pay')
  expect(screen.getByTestId('url')).not.toHaveTextContent('ciType')
  const figure = screen.getByRole('figure', { name: 'Dependencies by CI type' })
  await userEvent.click(await within(figure).findByRole('button', { name: 'Deployments · Primary asset · Pod' }))
  expect(screen.getByTestId('url')).toHaveTextContent('ciType=pod')
})

it('waits for a starting point and distinguishes failed requests from an empty catalog scope', async () => {
  let failed = true
  get.mockImplementation(async url => {
    if (url.endsWith('/subjects')) return { data: { data: [subject] } }
    if (failed) throw new Error('Unavailable')
    return { data: { data: { ...report, services: 0, direct: 0, total_cis: 0, nodes: [], items: [] }, meta: { total: 0 } } }
  })
  show('&by=application')
  await userEvent.click(await screen.findByRole('button', { name: 'Payment service' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not load CI dependencies')
  expect(screen.queryByText('This object has no visible linked deployments.')).not.toBeInTheDocument()
  failed = false
  await userEvent.click(within(screen.getByRole('alert')).getByRole('button'))
  expect(await screen.findByText('This object has no visible linked deployments.')).toBeInTheDocument()
  await waitFor(() => expect(screen.getByTestId('url')).toHaveTextContent('by=application&subject=pay'))
})
