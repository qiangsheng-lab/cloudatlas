import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter, useSearchParams } from 'react-router-dom'
import { expect, it, vi } from 'vitest'
import api from '../lib/api'
import CITopology from '../pages/CITopology'
import { useOrgStore } from '../store/orgStore'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))
const renderGraph = vi.fn()
vi.mock('../features/ci-topology/RelationExplorer', () => ({
  default: function Explorer({ orgId }: { orgId: string }) {
    const [params] = useSearchParams()
    renderGraph(orgId, params.get('ci'))
    return <p>{params.get('ci') ?? 'Choose CI'}</p>
  },
}))

it('opens the editable hierarchy directly and scopes a node deep link to its original workspace', async () => {
  useOrgStore.getState().setCurrentOrg({ id: 'pre', name: 'Pre', slug: 'pre' })
  const forest = { total_nodes: 1, roots: [{ id: 'east', name: 'East cluster', children: [], lifecycle_state: 'active' }] }
  vi.mocked(api.get).mockImplementation(async url => ({ data: { data: url.endsWith('/ci-forest') ? forest : [] } }))
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(<QueryClientProvider client={client}><MemoryRouter initialEntries={['/ci-topology?view=tree']}>
    <CITopology />
  </MemoryRouter></QueryClientProvider>)
  expect(await screen.findByRole('button', { name: 'Set parent' })).toBeVisible()
  expect(renderGraph).not.toHaveBeenCalled()
  await userEvent.click(screen.getByRole('button', { name: /East cluster/ }))
  const link = screen.getByRole('link', { name: 'Open relationship graph' })
  expect(link).toHaveAttribute('href', '/ci-topology?ci=east')
  await userEvent.click(link)
  expect(await screen.findByText('east')).toBeVisible()
  expect(screen.getByRole('tab', { name: 'Relationship graph' })).toHaveAttribute('aria-selected', 'true')

  act(() => useOrgStore.getState().setCurrentOrg({ id: 'prod', name: 'Prod', slug: 'prod' }))
  expect(await screen.findByText('Choose CI')).toBeVisible()
  expect(renderGraph).toHaveBeenCalledWith('prod', null)
  expect(renderGraph).not.toHaveBeenCalledWith('prod', 'east')
})
