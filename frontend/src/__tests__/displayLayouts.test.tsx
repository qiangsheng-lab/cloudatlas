import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { render, screen, within, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { it, expect, vi } from 'vitest'
import api from '../lib/api'
import { AttributeFields } from '../features/cmdb/AttributeFields'
import { ColumnEditor, FieldGroupEditor, fieldGroupId } from '../features/cmdb/DisplayLayouts'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), put: vi.fn() } }))
const attribute = { id: 'a', name: 'enabled', display_name: 'Enabled', attribute_type: 'boolean', is_required: false }
function withClient(element: React.ReactNode) {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      {element}
    </QueryClientProvider>,
  )
}
it('renders sections from the model definition while retaining ungrouped fields and legacy values', () => {
  render(
    <AttributeFields
      defs={[
        { ...attribute, group_id: 'g', group_name: 'Runtime' },
        { ...attribute, id: 'b', name: 'other', display_name: 'Other' },
      ]}
      draft={{ enabled: 'false' }}
      onChange={() => {}}
    />,
  )
  expect(
    within(screen.getByRole('group', { name: 'Runtime' })).getByRole('combobox', { name: /^Enabled/ }),
  ).toHaveTextContent('No')
  expect(
    within(screen.getByRole('group', { name: 'Ungrouped' })).getByRole('combobox', { name: /^Other/ }),
  ).toBeVisible()
})
it('saves selected columns in presentation order without changing the underlying CI', async () => {
  vi.mocked(api.put).mockResolvedValue({ data: { data: { revision: 2, columns: ['attr:a', 'region'] } } })
  withClient(
    <ColumnEditor
      org="org"
      type="type"
      defs={[attribute]}
      initial={{ revision: 1, columns: ['region', 'attr:a'] }}
      reload={() => {}}
    />,
  )
  await userEvent.click(screen.getByText('My columns for this CI type'))
  await userEvent.click(screen.getByRole('button', { name: 'Move Enabled up' }))
  await userEvent.click(screen.getByRole('button', { name: 'Save' }))
  expect(api.put).toHaveBeenCalledWith('/orgs/org/ci-types/type/columns', {
    revision: 1,
    columns: ['attr:a', 'region'],
  })
})
it('assigns model fields to named groups and leaves conflicting saves editable', async () => {
  const group = { id: 'g', name: 'Runtime', attributes: [] }
  vi.mocked(api.get).mockResolvedValue({ data: { data: { revision: 3, groups: [group], can_edit: true } } })
  vi.mocked(api.put).mockRejectedValue(new Error('conflicting revision'))
  withClient(<FieldGroupEditor org="org" type="type" defs={[attribute]} />)
  await userEvent.click(screen.getByText('Field groups'))
  await chooseOption(await screen.findByRole('combobox', { name: /^Enabled/ }), 'Runtime')
  await userEvent.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() =>
    expect(api.put).toHaveBeenCalledWith('/orgs/org/ci-types/type/field-groups', {
      revision: 3,
      groups: [{ ...group, attributes: ['a'] }],
    }),
  )
  expect(await screen.findByRole('alert')).toHaveTextContent('conflicting revision')
  expect(screen.getByRole('combobox', { name: /^Enabled/ })).toHaveTextContent('Runtime')
})

it('creates RFC 4122 v4 group IDs over LAN HTTP using Web Crypto random bytes', () => {
  const getRandomValues = crypto.getRandomValues.bind(crypto)
  vi.stubGlobal('crypto', {getRandomValues})
  try {
    const id = fieldGroupId()
    expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/)
    expect(fieldGroupId()).not.toBe(id)
  } finally {
    vi.unstubAllGlobals()
  }
})
