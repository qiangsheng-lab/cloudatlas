import { fireEvent, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClientProvider, QueryClient } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { beforeEach, expect, it, vi } from 'vitest'
import { WorkspaceCatalog } from '../pages/WorkspaceCatalog'
import { chooseOption } from '../test/chooseOption'
import type { CatalogData } from '../features/service-catalog/types'
import api from '../lib/api'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), put: vi.fn(), post: vi.fn(), delete: vi.fn() } }))
const openDeployment = vi.fn()
const catalog: CatalogData = {
  teams: [{ id: 't1', name: 'Operations' }, { id: 't2', name: 'Mobile' }],
  products: [{ id: 'p1', team_id: 't1', name: 'Payments', code: 'PAY' }, { id: 'p2', team_id: 't2', name: 'Wallet', code: 'WLT' }],
  applications: [{ id: 'a1', product_id: 'p1', name: 'Billing', code: 'FIN' }],
  services: Array.from({ length: 24 }, (_, i) => ({ id: String(i), application_id: 'a1', name: 'service-' + i, code: 'service-' + i }))
    .concat([{ id: 'target', application_id: 'a1', name: 'Ledger API', code: 'LED' }]),
  deployments: [{ id: 'dep', name: 'ledger-pre', catalog_service_id: 'target', ci_count: 3, is_default: false }],
  can_edit_catalog: true, can_edit_deployments: true,
}

function show(data = catalog, url = '/services?view=catalog') {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  vi.mocked(api.get).mockResolvedValue({ data: { data } })
  return render(<QueryClientProvider client={client}><MemoryRouter initialEntries={[url]}>
    <WorkspaceCatalog org={{ id: 'env', name: 'Pre', slug: 'pre', workspace: { id: 'ws', name: 'Shared', environment: 'pre' } }}
      openDeployment={openDeployment} />
  </MemoryRouter></QueryClientProvider>)
}

beforeEach(() => vi.clearAllMocks())

it('paginates services, drills through the four levels, and matches names or codes in their ancestry', async () => {
  show()
  const table = await screen.findByRole('table', { name: 'Logical services' })
  expect(within(table).getAllByRole('row')).toHaveLength(21)
  expect(within(table).getAllByText('service-0')).toHaveLength(1)
  expect(screen.queryByText('Ledger API')).not.toBeInTheDocument()
  await userEvent.click(screen.getByTestId('next-page'))
  expect(within(table).getByText('LED')).toBeVisible()
  await userEvent.click(screen.getByText('Departments (2)'))
  await userEvent.click(screen.getByRole('button', { name: 'Operations' }))
  expect(screen.queryByRole('button', { name: 'Wallet' })).not.toBeInTheDocument()
  await userEvent.click(screen.getByRole('button', { name: 'Payments' }))
  await userEvent.click(screen.getByRole('button', { name: 'Billing' }))
  const search = screen.getByRole('searchbox', { name: 'Search' })
  fireEvent.change(search, { target: { value: 'FIN' } })
  expect(screen.getByRole('button', { name: 'service-0' })).toBeVisible()
  fireEvent.change(search, { target: { value: 'LED' } })
  expect(screen.getByRole('button', { name: 'Ledger API' })).toBeVisible()
  expect(screen.queryByText('service-0')).not.toBeInTheDocument()
})

it('opens a linked service beyond page one with deployment and storage actions for a read-only member', async () => {
  show({ ...catalog, can_edit_catalog: false, can_edit_deployments: false }, '/services?service=target')
  expect(await screen.findByRole('button', { name: 'Ledger API' })).toHaveAttribute('aria-expanded', 'true')
  expect(screen.getByRole('link', { name: 'View linked buckets' })).toHaveAttribute('href', '/object-storage?service=target')
  await userEvent.click(screen.getByRole('button', { name: /ledger-pre.*3 CIs/ }))
  expect(openDeployment).toHaveBeenCalledWith(expect.objectContaining({ id: 'dep' }), false)
  expect(screen.queryByRole('button', { name: 'Add CI' })).not.toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Edit' })).not.toBeInTheDocument()
})

it('creates a product under the selected department and allows its application to change product', async () => {
  show()
  await userEvent.click(await screen.findByText('Departments (2)'))
  await userEvent.click(screen.getByRole('button', { name: 'Operations' }))
  await userEvent.click(screen.getByRole('button', { name: 'New product' }))
  let dialog = within(screen.getByRole('dialog'))
  await userEvent.type(dialog.getByLabelText('Name'), 'Settlement')
  await userEvent.type(dialog.getByRole('textbox', { name: /^Code/ }), 'SET')
  await userEvent.click(dialog.getByRole('button', { name: 'Save' }))
  expect(api.post).toHaveBeenCalledWith('/orgs/env/catalog/products', { team_id: 't1', name: 'Settlement', code: 'SET' })
  await userEvent.click(screen.getByRole('button', { name: 'Payments' }))
  await userEvent.click(within(screen.getByRole('row', { name: /Billing.*Operations/ })).getByRole('button', { name: 'Edit' }))
  dialog = within(screen.getByRole('dialog'))
  await chooseOption(dialog.getByRole('combobox', { name: 'Product' }), 'WLT · Wallet')
  await userEvent.click(dialog.getByRole('button', { name: 'Save' }))
  expect(api.put).toHaveBeenCalledWith('/orgs/env/catalog/applications/a1', { product_id: 'p2', name: 'Billing', code: 'FIN' })
})

it('allows a product to be recorded before a department is assigned', async () => {
  show()
  await userEvent.click(await screen.findByText('Products (2)'))
  await userEvent.click(screen.getByRole('button', { name: 'New product' }))
  const dialog = within(screen.getByRole('dialog'))
  await userEvent.type(dialog.getByLabelText('Name'), 'New Ledger')
  await userEvent.type(dialog.getByRole('textbox', { name: /^Code/ }), 'NEW')
  await userEvent.click(dialog.getByRole('button', { name: 'Save' }))
  expect(api.post).toHaveBeenCalledWith('/orgs/env/catalog/products', {
    name: 'New Ledger', code: 'NEW', team_id: null,
  })
})

it('supports legacy catalog responses and keeps the service ID and deployment links when assigning an application', async () => {
  const legacy = { id: 'dns', name: 'ACK CoreDNS', team_id: 't1', system_name: 'ACK' }
  const { unmount } = show({ ...catalog, applications: undefined, products: undefined, services: [legacy] })
  const oldRow = await screen.findByRole('row', { name: /ACK CoreDNS.*Operations.*ACK/ })
  expect(within(oldRow).getByRole('button', { name: 'Edit' })).toBeVisible()
  unmount()
  show({ ...catalog, services: [legacy] })
  await userEvent.click(await screen.findByRole('button', { name: 'Edit' }))
  const dialog = within(screen.getByRole('dialog'))
  await chooseOption(dialog.getByRole('combobox', { name: 'Application' }), 'FIN · Billing')
  await userEvent.type(dialog.getByRole('textbox', { name: /^Code/ }), 'DNS')
  await userEvent.click(dialog.getByRole('button', { name: 'Save' }))
  expect(api.put).toHaveBeenCalledWith('/orgs/env/catalog/services/dns', { name: 'ACK CoreDNS', code: 'DNS', application_id: 'a1', service_class: 'standard' })
})

it('explicitly clears the application when unlinking a service and can delete a catalog record', async () => {
  show({ ...catalog, services: [{ id: 's1', name: 'Service', code: 'SVC', application_id: 'a1', team_id: 't1', system_name: 'Billing' }] })
  await userEvent.click(await screen.findByRole('button', { name: 'Edit' }))
  const dialog = within(screen.getByRole('dialog'))
  await chooseOption(dialog.getByRole('combobox', { name: 'Application' }), 'Unassigned')
  expect(dialog.getByRole('textbox', { name: /^System/ })).toHaveValue('Billing')
  await userEvent.click(dialog.getByRole('button', { name: 'Save' }))
  expect(api.put).toHaveBeenCalledWith('/orgs/env/catalog/services/s1', {
    name: 'Service', code: 'SVC', application_id: null, team_id: 't1', system_name: 'Billing', service_class: 'standard',
  })
  await userEvent.click(screen.getByText('Products (2)'))
  await userEvent.click(within(screen.getByRole('row', { name: /Wallet.*Mobile/ })).getByRole('button', { name: 'Delete' }))
  await userEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Delete' }))
  expect(api.delete).toHaveBeenCalledWith('/orgs/env/catalog/products/p2')
})
