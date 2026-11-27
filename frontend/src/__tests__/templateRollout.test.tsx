import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { MemoryRouter } from 'react-router-dom'
import api from '../lib/api'
import { TemplateRollout } from '../features/service-catalog/TemplateRollout'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), post: vi.fn() } }))
const get = vi.mocked(api.get)
const post = vi.mocked(api.post)
function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  render(<QueryClientProvider client={client}><MemoryRouter><TemplateRollout org="pre" template="template" active /></MemoryRouter></QueryClientProvider>)
}
afterEach(() => { cleanup(); get.mockReset(); post.mockReset() })

it('publishes a draft, compares one deployment, and pins its revision with a fingerprint', async () => {
  let published = false
  let applied = false
  get.mockImplementation(async url => {
    if (url.endsWith('/revisions')) return { data: { data: published ? [{ id: 'rev', revision: 1 }] : [], can_manage: true } }
    if (url.endsWith('/subjects')) return { data: { data: [{ id: 'deploy', name: 'Pre gateway' }] } }
    if (url.endsWith('/rev/deployments/deploy/diff')) return { data: { data: { operation_id: 'preparation-id', revision: 1, current_revision: applied ? 'rev' : null,
      fingerprint: applied ? 'new' : 'scope', items: [{ item: { id: 'root', ci_type_id: 'pod', ci_type_display: 'Pod', role: 'primary',
        is_required: true, min_count: 1, max_count: 1 }, count: 1, missing: 0, excess: 0,
        bindings: [{ ci_id: 'instance', name: 'Gateway pod' }] }], additional_bindings: [] } } }
    throw new Error('Unexpected query')
  })
  post.mockImplementation(async url => {
    if (url.endsWith('/revisions')) { published = true; return { data: { data: { id: 'rev', revision: 1 } } } }
    if (url.endsWith('/apply')) { applied = true; return { data: { data: { changed: true } } } }
    throw new Error('Unexpected write')
  })
  show()
  await userEvent.click(await screen.findByRole('button', { name: 'Publish current template' }))
  await userEvent.click(await screen.findByRole('combobox', { name: 'Deployment' }))
  await userEvent.click(await screen.findByRole('option', { name: 'Pre gateway' }))
  expect(await screen.findByRole('link', { name: 'Gateway pod' })).toHaveAttribute('href', '/ci-topology?view=graph&ci=instance')
  await userEvent.click(screen.getByRole('button', { name: /Apply revision 1/ }))
  await waitFor(() => expect(post).toHaveBeenCalledWith('/orgs/pre/service-templates/template/revisions/rev/deployments/deploy/apply',
    expect.objectContaining({ fingerprint: 'scope', bindings: [], operation_id: 'preparation-id' })))
  expect(await screen.findByText('This revision is applied and its binding counts are satisfied.')).toBeInTheDocument()
})

it('shows an unpublished template to a reader without offering writes', async () => {
  get.mockResolvedValue({ data: { data: [], can_manage: false } })
  show()
  expect(await screen.findByText('This template has no published revisions.')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Publish current template' })).not.toBeInTheDocument()
})
