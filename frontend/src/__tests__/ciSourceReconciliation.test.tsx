import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, expect, it, vi } from 'vitest'
import type { ReactNode } from 'react'
import { Reconciliation } from '../features/cmdb/Reconciliation'
import { FieldAuthorities } from '../features/cmdb/FieldAuthorities'
import CIImport from '../pages/CIImport'
import api from '../lib/api'
import { useOrgStore } from '../store/orgStore'
import { chooseOption } from '../test/chooseOption'

function mount(element: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  return render(<MemoryRouter><QueryClientProvider client={client}>{element}</QueryClientProvider></MemoryRouter>)
}
afterEach(() => vi.restoreAllMocks())

it('requires an explicit candidate and rationale for a versioned identity decision', async () => {
  const user = userEvent.setup()
  const observation = {
    id: 'review-1', name: 'orders-db', source: 'external:import-a', external_id: '42', status: 'pending',
    reason: 'name_match', version: 3, observation: { region: 'east' },
    candidates: [
      { id: 'ci-a', name: 'orders-db', cloud_account_id: 'account-a', cloud_resource_id: 'db-1' },
      { id: 'ci-b', name: 'orders-db', cloud_account_id: 'account-b', cloud_resource_id: 'db-1' },
    ],
  }
  const post = vi.spyOn(api, 'post').mockResolvedValue({ data: {} })
  vi.spyOn(api, 'get').mockImplementation(async () => ({
    data: { data: post.mock.calls.length ? [] : [observation], meta: { total: post.mock.calls.length ? 0 : 1, total_pages: 1 } },
  }))
  mount(<Reconciliation org="org" connections={[{ id: 'import-a', name: 'Production inventory' }]} />)
  await user.click(await screen.findByText(/orders-db · Production inventory · 42/))
  const submit = screen.getByRole('button', { name: 'Record decision' })
  expect(submit).toBeDisabled()
  await chooseOption(screen.getByRole('combobox', { name: 'Decision' }), 'Link to an existing CI')
  await chooseOption(screen.getByRole('combobox', { name: 'Target CI' }), 'orders-db · db-1 · account-b · ci-b')
  expect(submit).toBeDisabled()
  await user.type(screen.getByRole('textbox', { name: 'Reason for this decision' }), 'Account verified')
  await user.click(submit)
  await waitFor(() => expect(post).toHaveBeenCalledWith('/orgs/org/cmdb/reconciliation/review-1/decision', {
    version: 3, action: 'link', ci_id: 'ci-b', reason: 'Account verified',
  }))
  expect(await screen.findByText('No reviews in this view.')).toBeVisible()
})

it('sends the original field policy with an edit and offers model-specific sources', async () => {
  const user = userEvent.setup()
  const rules = { serial: 'manual' }
  vi.spyOn(api, 'get').mockImplementation(async url => {
    if (url.endsWith('/ci-types')) return { data: { data: [{ id: 'model', name: 'Host', display_name: 'Host' }] } }
    if (url.endsWith('/attributes')) return { data: { data: [{ name: 'serial', display_name: 'Serial number' }] } }
    return { data: { data: { fields: rules } } }
  })
  const put = vi.spyOn(api, 'put').mockResolvedValue({ data: {} })
  mount(<FieldAuthorities org="org" connections={[{ id: 'inventory', name: 'Inventory connector', ci_type_id: 'model' }]} />)
  await user.click(screen.getByText('Field authority by CI type'))
  await chooseOption(await screen.findByRole('combobox', { name: /CI type/i }), 'Host')
  await chooseOption(await screen.findByRole('combobox', { name: 'Field' }), 'Serial number')
  await chooseOption(screen.getByRole('combobox', { name: 'Authoritative source' }), 'Inventory connector')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(put).toHaveBeenCalledWith('/orgs/org/ci-types/model/field-authorities', {
    expected_fields: rules, fields: { serial: 'external:inventory' },
  })
})

it('uploads a named CSV source and points ambiguous rows at the same environment review queue', async () => {
  const user = userEvent.setup()
  useOrgStore.setState({ currentOrg: { id: 'org-a', name: 'Env', slug: 'env' } })
  vi.spyOn(api, 'get').mockResolvedValue({ data: { data: [{ id: 'model', name: 'Host', display_name: 'Host' }] } })
  const post = vi.spyOn(api, 'post').mockResolvedValue({ data: { data: {
    created: 0, updated: 0, skipped: 0, failed: 0, results: [{ row: 2, name: 'orders-db', status: 'pending' }],
  } } })
  const view = mount(<CIImport />)
  await chooseOption(await screen.findByTestId('ciimport-type-select'), 'Host')
  await user.type(screen.getByRole('textbox', { name: 'CSV source name' }), 'asset-register')
  fireEvent.change(view.container.querySelector('input[type="file"]')!, { target: {
    files: [new File(['name,source_id\norders-db,42'], 'records.csv', { type: 'text/csv' })],
  } })
  expect(await screen.findByRole('link', { name: 'Identity review' })).toHaveAttribute('href', '/external-cmdb?org=org-a#reconciliation')
  expect((post.mock.calls[0][1] as FormData).get('source_name')).toBe('asset-register')
})
