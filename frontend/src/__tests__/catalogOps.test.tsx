import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import api from '../lib/api'
import { buildBusinessTree } from '../features/service-catalog/businessTree'
import type { CatalogData } from '../features/service-catalog/types'
import { ClusterTemplates } from '../features/service-catalog/ClusterTemplates'
import { ProcessInstances } from '../features/service-catalog/ProcessInventory'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), post: vi.fn() } }))
const get = vi.mocked(api.get),
  post = vi.mocked(api.post)
afterEach(() => {
  cleanup()
  get.mockReset()
  post.mockReset()
})
function show(component: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  return render(<QueryClientProvider client={client}>{component}</QueryClientProvider>)
}
it('retains service and deployment IDs when an intermediate directory level is introduced', () => {
  const data: CatalogData = {
    teams: [{ id: 't', name: 'T' }],
    products: [{ id: 'p', name: 'P', team_id: 't' }],
    applications: [{ id: 'a', name: 'A', product_id: 'p' }],
    services: [{ id: 's', name: 'S', application_id: 'a' }],
    deployments: [{ id: 'd', catalog_service_id: 's', name: 'D', ci_count: 0, is_default: false }],
    can_edit_catalog: true,
    can_edit_deployments: true,
    hierarchy: {
      version: 1,
      levels: [{ id: 'l', name: 'Domain', boundary: 'application_service' }],
      nodes: [{ id: 'n', name: 'Operations', anchor_id: 'a', level_id: 'l', parent_id: null }],
      placements: [{ node_id: 'n', child_id: 's' }],
    },
  }
  const { nodes } = buildBusinessTree(data, { root: 'Root', noApp: 'N/A', unmapped: 'Unmapped' })
  expect(nodes.get('service/s')?.parent?.key).toBe('node/n')
  expect(nodes.get('node/n')?.parent?.key).toBe('application/a')
  expect(nodes.get('deployment/d')?.parent?.key).toBe('service/s')
})
it('refuses to apply stale user selections and only applies the reviewed cluster batch', async () => {
  get.mockImplementation(async (url) =>
    url.endsWith('/revisions')
      ? {
          data: {
            data: {
              revisions: [
                { id: 'r', revision: 1, modules: [{ key: 'api', name: 'API', service_revision_id: 'sr' }] },
              ],
              instances: [{ id: 'blue', name: 'Blue', deployments: { api: 'd' } }],
            },
          },
        }
      : {
          data: {
            data: {
              templates: [{ id: 'c', name: 'Stack' }],
              service_revisions: [{ id: 'sr', name: 'API', revision: 1 }],
              deployments: [{ id: 'd', name: 'Orders' }],
            },
          },
        },
  )
  post.mockImplementation(async (url) => ({
    data: {
      data: url.endsWith('/preview')
        ? {
            operation_id: 'op',
            fingerprint: 'reviewed',
            blocked: false,
            targets: [
              { id: 'blue', name: 'Blue', modules: [{ key: 'api', name: 'API', action: 'update', instances: 1 }] },
            ],
          }
        : { applied: 1 },
    },
  }))
  show(<ClusterTemplates org="o" canManage />)
  await userEvent.click(screen.getByText('Cluster templates'))
  await chooseOption(await screen.findByRole('combobox', { name: 'Cluster templates' }), 'Stack')
  await userEvent.click(await screen.findByRole('checkbox', { name: 'Blue' }))
  const preview = screen.getByRole('button', { name: 'Preview changes' })
  await userEvent.click(preview)
  const apply = await screen.findByRole('button', { name: 'Apply reviewed batch' })
  await userEvent.type(screen.getByLabelText('Cluster instance name'), ' revised')
  expect(apply).not.toBeInTheDocument()
  await userEvent.click(preview)
  await userEvent.click(await screen.findByRole('button', { name: 'Apply reviewed batch' }))
  await waitFor(() =>
    expect(post).toHaveBeenCalledWith('/orgs/o/cmdb/cluster-templates/c/revisions/r/apply', {
      operation_id: 'op',
      fingerprint: 'reviewed',
      targets: [{ id: 'blue', name: 'Blue revised', deployments: { api: 'd' } }],
    }),
  )
})
it('renders absent evidence explicitly and distinguishes a verified listener', async () => {
  get.mockResolvedValue({
    data: {
      data: {
        hosts: 1,
        definitions: 1,
        revision: 2,
        items: [
          {
            ci_id: 'h',
            display_name: 'Host',
            expected: { key: 'api', address: '*', protocol: 'tcp', binary: 'orders', port: 9443 },
            actual: [{ protocol: 'tcp', address: '::1', port: 9443, pid: 3 }],
            status: 'matched',
            key_fingerprint: 'abcdef',
            observed_at: '2026-11-25T02:00:00Z',
          },
        ],
      },
      meta: { page: 1, per_page: 20, total: 1, total_pages: 1 },
    },
  })
  show(<ProcessInstances org="o" deployment="d" />)
  expect(await screen.findByText('Matched')).toBeVisible()
  expect(screen.getByText(/Observed tcp \[::1\]:9443/)).toHaveTextContent('PID 3')
  expect(screen.getByText('abcdef')).toBeVisible()
})
it('reviews an explicitly proposed deployment for a logical service before creating it', async () => {
  get.mockImplementation(async (url) =>
    url.endsWith('/revisions')
      ? {
          data: {
            data: {
              revisions: [
                { id: 'r', revision: 1, modules: [{ key: 'api', name: 'API', service_revision_id: 'sr' }] },
              ],
              instances: [],
            },
          },
        }
      : {
          data: {
            data: {
              templates: [{ id: 'c', name: 'Stack' }],
              service_revisions: [{ id: 'sr', name: 'Service', revision: 1 }],
              deployments: [],
              logical_services: [{ id: 's', name: 'Checkout' }],
            },
          },
        },
  )
  post.mockImplementation(async (url, body) => {
    const slot = (
      body as { targets: { create_deployments?: Record<string, { name: string; catalog_service_id: string }> }[] }
    ).targets[0]
    return {
      data: {
        data: url.endsWith('/preview')
          ? {
              operation_id: 'first',
              fingerprint: 'ready',
              blocked: false,
              targets: [
                {
                  id: 'c',
                  name: 'First',
                  modules: [
                    {
                      key: 'api',
                      name: 'API',
                      action: 'add',
                      instances: 0,
                      create_deployment: slot.create_deployments?.api,
                    },
                  ],
                },
              ],
            }
          : { applied: 1 },
      },
    }
  })
  show(<ClusterTemplates org="o" canManage />)
  await userEvent.click(screen.getByText('Cluster templates'))
  await chooseOption(await screen.findByRole('combobox', { name: 'Cluster templates' }), 'Stack')
  await userEvent.click(await screen.findByRole('button', { name: 'Add target cluster' }))
  await userEvent.type(screen.getByLabelText('Cluster instance name'), 'First')
  await chooseOption(
    screen.getByRole('combobox', { name: 'API · Deployment' }),
    'Create a CMDB deployment',
  )
  await userEvent.type(screen.getByLabelText('New deployment name'), 'checkout-pre')
  await chooseOption(screen.getByRole('combobox', { name: 'Owning catalog service' }), 'Checkout')
  await userEvent.click(screen.getByRole('button', { name: 'Preview changes' }))
  expect(await screen.findByText(/Create deployment for Checkout/)).toBeVisible()
  const first = (post.mock.calls[0][1] as { targets: { id: string; deployments: Record<string, string> }[] })
    .targets
  expect(first[0].deployments.api).toMatch(/^[a-f0-9-]{36}$/)
  await userEvent.click(screen.getByRole('button', { name: 'Apply reviewed batch' }))
  await waitFor(() =>
    expect(post).toHaveBeenCalledWith('/orgs/o/cmdb/cluster-templates/c/revisions/r/apply', {
      targets: first,
      operation_id: 'first',
      fingerprint: 'ready',
    }),
  )
})
