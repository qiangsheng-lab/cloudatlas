import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { render, screen, within, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import api, { paginatedGet } from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import CMDB from '../pages/CMDB'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() }, paginatedGet: vi.fn() }))
const ci = {
  id: 'ci',
  ci_type_id: 'type',
  name: 'node-07',
  display_name: 'Node 07',
  lifecycle_state: 'active',
  cloud_provider: 'alibaba',
  cloud_region: 'cn',
  tags: {},
  meta: {},
}
const org = { id: 'org', name: 'Pre', slug: 'pre' }
beforeEach(() => {
  useOrgStore.setState({ currentOrg: org })
  vi.mocked(paginatedGet).mockResolvedValue({ data: [ci], meta: { page: 1, per_page: 50, total_pages: 1, total: 1 } })
})
afterEach(() => {
  useOrgStore.setState({ currentOrg: null })
  vi.clearAllMocks()
})
function show(manage: boolean | 'failed', url: string) {
  vi.mocked(api.get).mockImplementation(async path => {
    if (path.endsWith('/cmdb/visibility')) {
      if (manage === 'failed') throw Error('offline')
      return { data: { data: 'fingerprint', meta: { can_manage: manage } } }
    }
    if (path.endsWith('/cis/ci')) return { data: { data: ci } }
    if (path.endsWith('/impact')) return { data: { data: { impacted_cis: [] } } }
    if (path.endsWith('/columns')) return { data: { data: { revision: 0, columns: ['provider'] } } }
    return { data: { data: [] } }
  })
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={[url]}>
        <CMDB />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}
it.each([false, 'failed'] as const)(
  'retains inventory and personal layout while concealing write controls for %s',
  async capability => {
    show(capability, '/cmdb?ci_type_id=type')
    expect(await screen.findByRole('link', { name: 'Node 07' })).toBeVisible()
    expect(await screen.findByText('My columns for this CI type')).toBeVisible()
    expect(screen.getByRole('button', { name: 'Export CSV' })).toBeVisible()
    expect(screen.queryByRole('button', { name: 'Trigger Discovery' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '+ New CI' })).not.toBeInTheDocument()
    expect(screen.queryByTestId('ci-transition-ci')).not.toBeInTheDocument()
  },
)
it.each([false, true])('gates the drawer editor and association writes on server capability %s', async manage => {
  show(manage, '/cmdb?ci=ci')
  const drawer = await screen.findByRole('dialog',{name:'Node 07'})
  await waitFor(() => expect(within(drawer).getByRole('link', { name: 'Open relationship graph' })).toBeVisible())
  const edit = within(drawer).queryByRole('button', { name: 'Edit model attributes' })
  if (manage) expect(edit).toBeVisible()
  else expect(edit).not.toBeInTheDocument()
  expect(!!within(drawer).queryByRole('button', { name: /delete ci/i })).toBe(manage)
})
