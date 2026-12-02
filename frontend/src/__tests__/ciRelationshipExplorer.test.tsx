import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router-dom'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { AssociationRecord, RelationNode } from '../features/ci-topology/graph'
import type { Diagram } from '../features/cmdb/topologyTypes'
import api from '../lib/api'
import CITopology from '../pages/CITopology'
import { useOrgStore } from '../store/orgStore'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))
vi.mock('../features/cmdb/RelationshipGraph', () => ({
  RelationshipGraph: ({ diagram, selection, onSelect, onEdgeSelect, onUnavailable }: {
    diagram: Diagram; selection: string; onSelect: (id: string) => void; onEdgeSelect: (id: string) => void; onUnavailable: () => void
  }) => <div data-testid="diagram">
    {diagram.nodes.map(node => <button key={node.id} aria-pressed={selection === node.id} onClick={() => onSelect(node.id)}>{node.name}</button>)}
    {diagram.edges.map(edge => <button key={edge.id} aria-pressed={selection === edge.id} onClick={() => onEdgeSelect(edge.id)}>{edge.id}</button>)}
    <button onClick={onUnavailable}>Fail to load diagram</button>
  </div>,
}))

const node = (id: string): RelationNode => ({ id, name: id, lifecycle_state: 'active', cloud_region: 'east' })
const pod = node('checkout-pod'), peer = node('checkout-peer'), host = node('worker'), workload = node('checkout')
function association(id: string, src_ci: RelationNode, dst_ci: RelationNode, key: string, label: string, directed = true): AssociationRecord {
  return { id, src_ci, dst_ci, association_kind_key: key, association_kind_id: 'kind-' + key,
    association_kind_name: label, association_kind_builtin: false, is_directional: directed, source: 'discovery' }
}
const runsOn = association('runs-on-worker', pod, host, 'run_on', 'Scheduled on')
const peerOf = association('connected-worker', pod, host, 'connects_to', 'Connected to', false)
const contains = association('contains-pod', workload, pod, 'contains', 'Includes')
const sameHost = association('peer-runs-on-worker', peer, host, 'run_on', 'Scheduled on')
const get = vi.mocked(api.get)
const pageNumber = (params: unknown) => (params as { page?: number } | undefined)?.page
function page<T>(data: T[], number = 1, totalPages = 1) {
  return { data: { data, meta: { page: number, total_pages: totalPages, total: data.length, per_page: 30 } } }
}
function show(ci = pod.id) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(<QueryClientProvider client={client}><MemoryRouter initialEntries={[`/ci-topology?view=graph&ci=${ci}`]}>
    <CITopology />
  </MemoryRouter></QueryClientProvider>)
}
const setOrg = (id: string) => useOrgStore.getState().setCurrentOrg({ id, name: id, slug: id })
beforeEach(() => {
  setOrg('pre')
  get.mockReset().mockImplementation(async (url, config) => {
    if (url.endsWith('/cis')) return page([pod, host, peer, workload])
    if (url === '/orgs/pre/cis/' + pod.id) return { data: { data: pod } }
    if (url === '/orgs/pre/cis/worker') return { data: { data: host } }
    if (url === '/orgs/pre/cis/' + pod.id + '/associations') {
      return pageNumber(config?.params) === 2 ? page([contains], 2, 2) : page([runsOn, peerOf], 1, 2)
    }
    if (url === '/orgs/pre/cis/worker/associations') return page([runsOn, peerOf, sameHost])
    throw Error('Unavailable')
  })
})

describe('CI relationship explorer', () => {
  it('pages and expands recorded edges, keeping shared nodes, parallel kinds and tenant labels', async () => {
    show()
    const diagram = within(await screen.findByTestId('diagram'))
    await diagram.findByRole('button', { name: runsOn.id })
    expect(diagram.getByRole('button', { name: peerOf.id })).toBeVisible()
    await userEvent.click(screen.getByRole('button', { name: 'Load more connections' }))
    await diagram.findByRole('button', { name: contains.id })
    await userEvent.click(diagram.getByRole('button', { name: host.name }))
    await userEvent.click(screen.getByRole('button', { name: 'Expand connections' }))
    await diagram.findByRole('button', { name: peer.name })
    expect(diagram.getAllByRole('button', { name: host.name })).toHaveLength(1)
    expect(diagram.getAllByRole('button', { name: runsOn.id })).toHaveLength(1)
    await userEvent.click(diagram.getByRole('button', { name: peerOf.id }))
    await chooseOption(screen.getByRole('combobox', { name: 'Relationship type' }), 'Connected to')
    expect(diagram.queryByRole('button', { name: runsOn.id })).toBeNull()
    expect(diagram.getByRole('button', { name: peerOf.id })).toHaveAttribute('aria-pressed', 'true')
  })

  it('keeps connections accessible if the diagram fails and clears the graph on workspace change', async () => {
    show()
    const diagram = within(await screen.findByTestId('diagram'))
    await diagram.findByRole('button', { name: runsOn.id })
    await userEvent.click(diagram.getByRole('button', { name: 'Fail to load diagram' }))
    const table = await screen.findByRole('table')
    await userEvent.click(within(table).getByRole('button', { name: /Connected to/ }))
    const inspector = screen.getByRole('complementary', { name: 'Relationship details' })
    expect(within(inspector).getByText('Discovery')).toBeVisible()
    expect(within(inspector).getByText('Undirected relationship')).toBeVisible()
    expect(screen.queryByTestId('diagram')).toBeNull()
    await userEvent.click(within(inspector).getByRole('button', { name: host.name }))
    await userEvent.click(screen.getByRole('button', { name: 'Center on this CI' }))
    await screen.findByRole('heading', { name: 'Relationships around worker' })
    expect(within(await screen.findByRole('table')).getByRole('button', { name: peer.name })).toBeVisible()
    expect(screen.queryByTestId('diagram')).toBeNull()
    act(() => { setOrg('prod') })
    await waitFor(() => expect(screen.queryByRole('table')).toBeNull())
    expect(screen.queryByText('Connected to')).toBeNull()
    expect(get.mock.calls.some(([url]) => url.endsWith('/ci-forest'))).toBe(false)
  })

  it('keeps the first page usable when a later page fails and retries only that page', async () => {
    const respond = get.getMockImplementation()!
    let attempts = 0
    get.mockImplementation(async (url, config) => {
      if (url.endsWith('/associations') && pageNumber(config?.params) === 2 && ++attempts === 1) throw Error('Connection lost')
      return respond(url, config)
    })
    show()
    const diagram = within(await screen.findByTestId('diagram'))
    await userEvent.click(await screen.findByRole('button', { name: 'Load more connections' }))
    const failure = await screen.findByRole('alert')
    expect(diagram.getByRole('button', { name: peerOf.id })).toBeVisible()
    await userEvent.click(within(failure).getByRole('button', { name: 'Retry' }))
    expect(await diagram.findByRole('button', { name: contains.id })).toBeVisible()
    expect(get.mock.calls.filter(([url, cfg]) => url.endsWith('/associations') && pageNumber(cfg?.params) === 1)).toHaveLength(1)
  })
})


it('shows each edge witness and its own confirmation time and review status', async () => {
  const serve = get.getMockImplementation()!
  get.mockImplementation(async (url, config) => {
    if (url === '/orgs/pre/cis/' + pod.id + '/associations') return page([{ ...runsOn, evidence: [
      { source_key: 'manual', rule: 'manual', status: 'legacy', last_confirmed_at: null },
      { source_key: 'k8s/acct/cluster', rule: 'k8s_topology', status: 'review', last_confirmed_at: '2026-11-01T00:30:00Z' },
    ] }])
    return serve(url, config)
  })
  show()
  await userEvent.click(await screen.findByRole('button', { name: runsOn.id }))
  const panel = within(screen.getByRole('region', { name: '2 evidence sources' }))
  expect(panel.getByText('Manual confirmation')).toBeVisible()
  expect(panel.getByText('Time unknown')).toBeVisible()
  expect(panel.getByText('Needs review')).toBeVisible()
  expect(panel.getByText('k8s/acct/cluster')).toBeVisible()
  expect(screen.getByRole('region', { name: '2 evidence sources' }).querySelector('time')).toHaveAttribute('datetime', '2026-11-01T00:30:00Z')
})
