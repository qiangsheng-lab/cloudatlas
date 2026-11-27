import { cleanup, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'
import CMDB from '../pages/CMDB'
import api from '../lib/api'
import { attributeChanges, type AttributeDef } from '../features/cmdb/AttributeFields'
import { useOrgStore } from '../store/orgStore'

vi.mock('../lib/api', () => ({
  default: { get: vi.fn(), put: vi.fn() },
  paginatedGet: vi.fn(async () => ({ data: [], meta: { total: 0, page: 1, per_page: 50, total_pages: 0 } })),
}))
afterEach(() => {
  cleanup()
  vi.mocked(api.get).mockReset()
})
const ci = {
  id: 'disk',
  name: 'disk-10',
  display_name: 'Off-page disk',
  ci_type_id: 'volume',
  lifecycle_state: 'active',
  tags: {},
  meta: {},
}
function show(fail: boolean) {
  useOrgStore.getState().setCurrentOrg({ id: 'env', slug: 'env', name: 'Environment' })
  vi.mocked(api.get).mockImplementation(async (url) => {
    if (url === '/orgs/env/cis/disk') return { data: { data: ci } }
    if (url.endsWith('/impact')) {
      if (fail) throw new Error('offline')
      return {
        data: {
          data: {
            impacted_cis: [
              {
                id: 'snapshot',
                name: 'Snapshot A',
                ci_type_name: 'Cloud snapshot',
                association_kind: 'backed_by',
                direction: 'in',
                depth: 1,
              },
            ],
          },
        },
      }
    }
    if (url.endsWith('/history') || url.includes('/history?')) return { data: { data: [] } }
    if (url.endsWith('/business-impact'))
      return {
        data: {
          data: { summary: { services: 0, deployments: 0, unmapped_deployments: 0 }, items: [] },
          meta: { page: 1, total: 0, total_pages: 0 },
        },
      }
    return { data: { data: [] } }
  })
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={['/cmdb?ci=disk&org=env']}>
        <Routes>
          <Route path="/cmdb" element={<CMDB />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  )
}
it('opens an off-page CI and uses the persisted relation type and direction', async () => {
  show(false)
  const drawer = await screen.findByRole('dialog', { name: 'Off-page disk' })
  expect(await within(drawer).findByText('Cloud snapshot')).toBeInTheDocument()
  expect(within(drawer).getByText('Incoming')).toBeInTheDocument()
  await userEvent.click(within(drawer).getByRole('tab', { name: 'Business impact' }))
  expect(vi.mocked(api.get).mock.calls.some(([path]) => path.endsWith('/cis/disk/business-impact'))).toBe(true)
})
it('offers retry when impact is unavailable', async () => {
  show(true)
  const drawer = await screen.findByRole('dialog', { name: 'Off-page disk' })
  expect(await within(drawer).findByRole('alert')).toBeInTheDocument()
  expect(within(drawer).getByRole('button', { name: /retry/i })).toBeInTheDocument()
})
it('encodes only edited fields, including false, zero, structured JSON and clearing', () => {
  const defs = ['boolean', 'integer', 'json', 'string', 'datetime', 'float'].map(
    (k) => ({ id: k, name: k, display_name: k, attribute_type: k, is_required: false }) satisfies AttributeDef,
  )
  expect(attributeChanges(defs, { boolean: 'false', integer: '0', json: '{"a":["b"]}', string: '' })).toEqual({
    boolean: false,
    integer: 0,
    json: { a: ['b'] },
    string: null,
  })
  expect(attributeChanges(defs, { integer: '9223372036854775807' }).integer).toBe('9223372036854775807')
  expect(() => attributeChanges(defs, { json: '{' })).toThrow()
})
