import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router-dom'
import { beforeEach, expect, it, vi } from 'vitest'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import HostPool from '../features/host-pool/HostPool'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), post: vi.fn(), delete: vi.fn() } }))
const inventory = {
  writable: true,
  items: [{ id: 'h', name: 'Host A', stage: 'idle', business_id: 'biz', ci_type_id: 'type', version: 1 }],
  stages: { idle: 1 },
  businesses: [{ id: 'pay', name: 'Payments' }, { id: 'ship', name: 'Shipping' }],
  directories: [],
  rules: [],
  templates: [{ id: 'template', name: 'CPU baseline' }],
  deployments: [
    { id: 'one', name: 'Web', business_id: 'pay' },
    { id: 'two', name: 'Web', business_id: 'ship' },
  ],
  host_types: [{ id: 'type', name: 'Host' }],
}
function mount(writable = true) {
  vi.mocked(api.get).mockResolvedValue({
    data: { data: { ...inventory, writable }, meta: { total: 1, total_pages: 1, page: 1, per_page: 20 } },
  })
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <MemoryRouter>
      <QueryClientProvider client={client}>
        <HostPool />
      </QueryClientProvider>
    </MemoryRouter>
  )
}
beforeEach(() => {
  vi.resetAllMocks()
  useOrgStore.getState().setCurrentOrg({ id: 'org', name: 'Test', slug: 'test' })
})
it('requires a fresh preview after changing target and disables apply on rule conflicts', async () => {
  const user = userEvent.setup()
  vi.mocked(api.post).mockImplementation(async (_url, body) => {
    const id = (body as { target: { deployment_id: string } }).target.deployment_id
    return {
      data: {
        data: {
          operation_id: 'operation-' + id,
          items: [
            {
              ci_id: 'h',
              name: 'Host A',
              before: { stage: 'idle', business_id: id === 'one' ? 'pay' : 'ship' },
              target: { stage: 'deployed', deployment_id: id },
              changes: [{
                field: 'cpu_count', before: 2, after: id === 'two' ? null : 4,
                sources: id === 'two'
                  ? [{ value: 8, rule_id: 'rule-two', deployment_id: id, revision: 2 },
                     { value: 4, rule_id: 'rule-template', template_id: 'template', revision: 1 }]
                  : [{ value: 4, rule_id: 'rule-one', deployment_id: id, revision: 1 }],
              }],
              conflicts: id === 'two' ? [{ code: 'rule_conflict', field: 'cpu_count' }] : [],
            },
          ],
        },
      },
    }
  })
  mount()
  await user.click(await screen.findByRole('checkbox', { name: 'Host A' }))
  await chooseOption(screen.getByRole('combobox', { name: 'Destination type' }), 'Assigned deployment')
  await chooseOption(screen.getByRole('combobox', { name: 'Target' }), 'Payments · Web')
  await user.click(screen.getByRole('button', { name: 'Preview changes' }))
  expect(await screen.findByRole('button', { name: 'Apply preview' })).toBeEnabled()
  await chooseOption(screen.getByRole('combobox', { name: 'Target' }), 'Shipping · Web')
  expect(screen.queryByRole('button', { name: 'Apply preview' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Preview changes' }))
  expect(await screen.findByRole('button', { name: 'Apply preview' })).toBeDisabled()
  expect(screen.getByText('Business idle pool · Shipping → Assigned deployment · Shipping · Web')).toBeInTheDocument()
  expect(screen.getByText(/Shipping · Web v2 · 8/)).toBeInTheDocument()
  expect(screen.getByText(/CPU baseline v1 · 4/)).toBeInTheDocument()
  expect(screen.queryByText(/2 → (4|8)/)).toBeNull()
  expect(screen.getByText(/2 → Conflicting rule values/)).toBeInTheDocument()
  expect(screen.getByText(/Rules specify conflicting values/)).toBeInTheDocument()
  expect(vi.mocked(api.post).mock.calls.every(([url]) => url.endsWith('/preview'))).toBe(true)
}, 20000)
it('keeps host inventory available to whole-environment readers without editing controls', async () => {
  mount(false)
  expect(await screen.findByRole('link', { name: 'Host A' })).toHaveAttribute(
    'href',
    '/ci-topology?view=graph&ci=h'
  )
  expect(screen.queryByRole('checkbox')).toBeNull()
  expect(screen.queryByRole('tab', { name: 'Public directories' })).toBeNull()
})
