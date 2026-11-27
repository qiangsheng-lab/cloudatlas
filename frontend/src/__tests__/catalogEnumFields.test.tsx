import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import type { ReactNode } from 'react'
import type { Organization } from '../types'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { BusinessEnumSettings } from '../features/service-catalog/BusinessEnumFields'
import { WorkspaceCatalog } from '../pages/WorkspaceCatalog'
import { BusinessViews } from '../features/cmdb/BusinessViews'
import { chooseOption } from '../test/chooseOption'
import api from '../lib/api'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), put: vi.fn(), post: vi.fn(), delete: vi.fn() } }))
const fields = [
  {
    key: 'tier',
    label: 'Support tier',
    choices: [
      { code: 'gold', label: 'Gold' },
      { code: 'silver', label: 'Silver' },
    ],
  },
  {
    key: 'market',
    label: 'Market',
    choices: [
      { code: 'local', label: 'Domestic' },
      { code: 'global', label: 'International' },
    ],
  },
]
const defs = { version: 7, can_edit: true, fields }
const defsUrl = '/orgs/env/catalog/enum-fields'
const org: Organization = {
  id: 'env',
  name: 'Pre',
  slug: 'pre',
  workspace: { id: 'ws', name: 'Shared', environment: 'pre' },
}
const catalog = {
  teams: [{ id: 't1', name: 'Operations' }],
  products: [],
  applications: [],
  services: [
    { id: 's1', name: 'Ledger', service_class: 'critical', enum_values: { tier: 'gold', market: 'local' } },
  ],
  deployments: [],
  can_edit_catalog: true,
  can_edit_deployments: false,
}
function show(component: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={['/services?view=catalog']}>{component}</MemoryRouter>
    </QueryClientProvider>,
  )
}
const ok = (data: unknown) => ({ data: { data } })
beforeEach(() => vi.resetAllMocks())
afterEach(() => vi.restoreAllMocks())

it('adds a coded field, validates duplicate options, and submits the version that was opened', async () => {
  const u = userEvent.setup()
  vi.mocked(api.get).mockResolvedValue(ok(defs))
  vi.mocked(api.put).mockResolvedValue(ok({ ...defs, version: 8 }))
  show(<BusinessEnumSettings orgId="env" />)
  await u.click(screen.getByText('Business enum fields'))
  await u.click(await screen.findByRole('button', { name: 'Add field' }))
  const form = within(screen.getByRole('dialog'))
  await u.type(form.getByLabelText('Field key'), 'channel')
  await u.type(form.getByLabelText('Field label'), 'Channel')
  await u.type(form.getByLabelText('Option code'), 'web')
  await u.type(form.getByLabelText('Option label'), 'Website')
  await u.click(form.getByRole('button', { name: 'Add option' }))
  await u.type(form.getAllByLabelText('Option code')[1], 'web')
  await u.type(form.getAllByLabelText('Option label')[1], 'Mobile')
  await u.click(form.getByRole('button', { name: 'Save' }))
  expect(await form.findByRole('alert')).toHaveTextContent('distinct option codes')
  expect(api.put).not.toHaveBeenCalled()
  await u.clear(form.getAllByLabelText('Option code')[1])
  await u.type(form.getAllByLabelText('Option code')[1], 'app')
  await u.click(form.getByRole('button', { name: 'Save' }))
  expect(api.put).toHaveBeenCalledWith(defsUrl, {
    version: 7,
    fields: [
      ...fields,
      {
        key: 'channel',
        label: 'Channel',
        choices: [
          { code: 'web', label: 'Website' },
          { code: 'app', label: 'Mobile' },
        ],
      },
    ],
  })
})

it('keeps an in-use option conflict inline and never overwrites a newer schema with an old draft', async () => {
  const u = userEvent.setup()
  let config = defs
  vi.mocked(api.get).mockImplementation(async () => ok(config))
  vi.mocked(api.put).mockRejectedValue({
    isAxiosError: true,
    response: { status: 409, data: { error: { message: 'Gold is in use by a saved rule' } } },
  })
  show(<BusinessEnumSettings orgId="env" />)
  await u.click(screen.getByText('Business enum fields'))
  await u.click(await screen.findByRole('button', { name: 'Edit Support tier' }))
  config = { ...defs, version: 8 }
  const form = within(screen.getByRole('dialog'))
  await u.click(form.getByRole('button', { name: 'Remove option Gold' }))
  await u.clear(form.getByLabelText('Field label'))
  await u.type(form.getByLabelText('Field label'), 'Service tier')
  await u.click(form.getByRole('button', { name: 'Save' }))
  expect(await form.findByRole('alert')).toHaveTextContent('Gold is in use by a saved rule')
  expect(form.getByLabelText('Field label')).toHaveValue('Service tier')
  await u.click(form.getByRole('button', { name: 'Save' }))
  expect(vi.mocked(api.put).mock.lastCall?.[1]).toMatchObject({ version: 7 })
  await u.click(form.getByRole('button', { name: 'Cancel' }))
  await u.click(screen.getByRole('button', { name: 'Delete Support tier' }))
  await u.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Delete' }))
  expect(api.put).toHaveBeenLastCalledWith(defsUrl, { version: 8, fields: [fields[1]] })
})

it('honors definition read permissions and patches only explicitly edited service values, including a clear', async () => {
  const u = userEvent.setup()
  vi.mocked(api.get).mockImplementation(async (path) =>
    ok(path === defsUrl ? { ...defs, can_edit: false } : catalog),
  )
  vi.mocked(api.put).mockResolvedValue(ok({}))
  show(<WorkspaceCatalog org={org} openDeployment={() => {}} />)
  await u.click(await screen.findByText('Business enum fields'))
  expect(await screen.findByText('Support tier')).toBeVisible()
  expect(screen.queryByRole('button', { name: 'Add field' })).toBeNull()
  await u.click(screen.getByRole('button', { name: 'Ledger' }))
  expect(screen.getByText('Gold')).toBeVisible()
  await u.click(screen.getByRole('button', { name: 'Edit' }))
  const form = within(screen.getByRole('dialog'))
  await chooseOption(form.getByRole('combobox', { name: 'Support tier' }), 'Not set')
  await u.click(form.getByRole('button', { name: 'Save' }))
  expect(api.put).toHaveBeenCalledWith(
    '/orgs/env/catalog/services/s1',
    expect.objectContaining({ enum_values: { tier: null }, service_class: 'critical' }),
  )
})

it('previews and saves multiple options per field alongside saved department and service class conditions', async () => {
  const u = userEvent.setup()
  const legacy = { team_id: 't1', service_class: 'critical' }
  vi.mocked(api.get).mockImplementation(async (path) => {
    if (path === defsUrl) return ok(defs)
    if (path.endsWith('/catalog')) return ok(catalog)
    if (path.endsWith('/business-sets'))
      return ok([{ id: 'set1', name: 'Critical support', members: [], rule: legacy }])
    return { data: { data: [], can_manage: true, can_admin: false, restricted: false } }
  })
  vi.mocked(api.post).mockResolvedValue({ data: { data: [{ id: 's1', name: 'Ledger' }], total: 1 } })
  vi.mocked(api.put).mockResolvedValue(ok({}))
  show(<BusinessViews orgId="env" />)
  await u.click(screen.getByText('Saved views and business sets'))
  await u.click(await screen.findByRole('button', { name: 'Edit' }))
  const tier = within(await screen.findByRole('group', { name: 'Support tier' }))
  await u.click(tier.getByLabelText('Gold'))
  await u.click(tier.getByLabelText('Silver'))
  await u.click(within(screen.getByRole('group', { name: 'Market' })).getByLabelText('Domestic'))
  const rule = { ...legacy, enum_values: { tier: ['gold', 'silver'], market: ['local'] } }
  await waitFor(() =>
    expect(api.post).toHaveBeenCalledWith('/orgs/env/cmdb/business-sets/preview', rule, expect.anything()),
  )
  await u.click(
    within(screen.getByRole('form', { name: 'Create business set' })).getByRole('button', { name: 'Save' }),
  )
  expect(api.put).toHaveBeenCalledWith(
    '/orgs/env/cmdb/business-sets/set1',
    expect.objectContaining({ rule, members: [] }),
  )
})

it('allows an enum-only dynamic set and disables saving once its last selected option is cleared', async () => {
  const u = userEvent.setup()
  vi.mocked(api.get).mockImplementation(async (path) => {
    if (path === defsUrl) return ok(defs)
    if (path.endsWith('/catalog')) return ok(catalog)
    if (path.endsWith('/business-sets')) return ok([])
    return { data: { data: [], can_manage: true, can_admin: false, restricted: false } }
  })
  vi.mocked(api.post).mockResolvedValue({ data: { data: [], total: 0 } })
  show(<BusinessViews orgId="env" />)
  await u.click(screen.getByText('Saved views and business sets'))
  await u.click(await screen.findByRole('button', { name: 'Create business set' }))
  const form = within(screen.getByRole('form', { name: 'Create business set' }))
  await u.type(form.getByLabelText('Name'), 'Gold support')
  await u.click(form.getByLabelText('Dynamic business membership'))
  const gold = within(await form.findByRole('group', { name: 'Support tier' })).getByLabelText('Gold')
  const save = form.getByRole('button', { name: 'Save' })
  expect(save).toBeDisabled()
  await u.click(gold)
  expect(save).toBeEnabled()
  await u.click(gold)
  expect(save).toBeDisabled()
  await u.click(gold)
  await u.click(save)
  expect(api.post).toHaveBeenCalledWith(
    '/orgs/env/cmdb/business-sets',
    expect.objectContaining({
      members: [],
      rule: { enum_values: { tier: ['gold'] } },
    }),
  )
})
