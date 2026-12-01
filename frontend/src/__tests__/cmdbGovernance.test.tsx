import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router-dom'
import type { ReactNode } from 'react'
import { afterEach, expect, it, vi } from 'vitest'
import { QualityQueues } from '../features/cmdb-governance/QualityQueues'
import { ScopeOperations } from '../features/cmdb-governance/ScopeOperations'
import { chooseOption } from '../test/chooseOption'
import api from '../lib/api'
import i18n from '../i18n'

vi.mock('../lib/api', () => ({ default: { get: vi.fn(), put: vi.fn(), post: vi.fn() } }))
function mount(node: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <MemoryRouter>
      <QueryClientProvider client={client}>{node}</QueryClientProvider>
    </MemoryRouter>
  )
}
afterEach(() => vi.resetAllMocks())

it('shows the exact drill-down filter and requires a reviewed preview before modifying a binding', async () => {
  const get = vi.mocked(api.get),
    post = vi.mocked(api.post)
  get.mockImplementation(async (url, options) => {
    if (url.endsWith('/cmdb/quality'))
      return {
        data: {
          data: {
            can_edit: true,
            calculated_at: '2026-11-25T00:00:00Z',
            metrics: [{ metric: 'ownership', counts: { issue: 1, eligible: 1, unknown: 0, exempt: 0 } }],
          },
        },
      }
    if (url.endsWith('/quality/items'))
      return {
        data: {
          data: [{ kind: 'ci', id: 'asset', name: 'Host A', status: 'issue', reason: 'unbound' }],
          meta: { total: 1, page: 1, total_pages: 1, per_page: 20 },
        },
      }
    if (url.endsWith('/policies') || url.endsWith('/cloud-accounts')) return { data: { data: [] } }
    if (url.endsWith('/subjects') && options) return { data: { data: [{ id: 'deploy', name: 'API deploy' }] } }
    throw new Error('Unexpected request ' + url)
  })
  post.mockImplementation(async (url) => {
    if (url.endsWith('/preview'))
      return {
        data: {
          data: {
            operation_id: 'preview-id',
            target: 'deploy',
            creates_default: false,
            rows: [{ ci_id: 'asset', name: 'Host A', reason: null, before: [] }],
          },
        },
      }
    if (url.endsWith('/apply'))
      return { data: { data: { results: [{ ci_id: 'asset', status: 'applied', reason: null }] } } }
    throw new Error('Unexpected request')
  })
  mount(<QualityQueues orgId="pre" grouped />)
  const user = userEvent.setup()
  await user.click(await screen.findByRole('checkbox', { name: 'Host A' }))
  await screen.findByRole('combobox', { name: 'Target' })
  await chooseOption(screen.getByRole('combobox', { name: 'Target' }), 'API deploy')
  expect(screen.queryByRole('button', { name: 'Apply preview' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Preview changes' }))
  await user.click(await screen.findByRole('button', { name: 'Apply preview' }))
  await waitFor(() =>
    expect(post).toHaveBeenCalledWith('/orgs/pre/cmdb/ownership/apply', { operation_id: 'preview-id' })
  )
  expect(get).toHaveBeenCalledWith(
    '/orgs/pre/cmdb/quality/items',
    expect.objectContaining({ params: expect.objectContaining({ metric: 'ownership', status: 'issue' }) })
  )
})

it('distinguishes no matching bills from matched zero-cost rows', async () => {
  vi.mocked(api.get).mockResolvedValueOnce({
    data: {
      data: {
        amount: null,
        currency: 'USD',
        from: '2026-10-26',
        through: '2026-11-25',
        matched_cis: 0,
        direct_cis: 3,
        other_currency_bills: 0,
      },
    },
  })
  mount(<ScopeOperations orgId="pre" by="product" subject="product-id" panel="costs" />)
  expect(await screen.findByText('No billing rows in this currency')).toBeInTheDocument()
  expect(screen.queryByText('$0.00')).toBeNull()
})

it('shows attributed costs and coverage separately from direct billing', async () => {
  vi.mocked(api.get).mockResolvedValueOnce({
    data: {
      data: {
        basis: 'service_cost',
        amount: 91,
        billed_amount: 91,
        service_cost: 0,
        currency: 'USD',
        from: '2026-11-01',
        through: '2026-12-01',
        matched_cis: 1,
        direct_cis: 6,
        other_currency_bills: 0,
        breakdown: { direct: -2, amortized_prepaid: null, allocated_k8s: 2 },
        coverage: { prepaid_unresolved: 1, unallocated_cluster_workloads: 2 },
      },
    },
  })
  mount(<ScopeOperations orgId="pre" by="service" subject="service-id" panel="costs" />)
  expect(await screen.findByRole('heading', { name: 'Attributed service cost' })).toBeInTheDocument()
  expect(screen.getByText('$0.00')).toBeInTheDocument()
  expect(screen.getByText('Amortized prepaid cost')).toBeInTheDocument()
  expect(screen.getByText('No entries')).toBeInTheDocument()
  expect(screen.getByText('Directly billed amount for this period')).toBeInTheDocument()
  expect(screen.getByText('$91.00')).toBeInTheDocument()
  expect(screen.getByText('1 prepaid resource needs verified amortization data.')).toBeInTheDocument()
  expect(screen.getByText('2 ACK workloads have no allocated cluster charges.')).toBeInTheDocument()

  try {
    await act(async () => { await i18n.changeLanguage('zh') })
    expect(screen.getByRole('heading', { name: '已归属服务成本' })).toBeInTheDocument()
    expect(screen.getByText('ACK 集群分摊')).toBeInTheDocument()
    expect(screen.getByText('无记录')).toBeInTheDocument()
    expect(screen.getByText('2 个 ACK 工作负载暂无集群费用分摊。')).toBeInTheDocument()
  } finally {
    await act(async () => { await i18n.changeLanguage('en') })
  }
})

it('leaves service cost unresolved when the period contains only billed amounts without cost attribution', async () => {
  vi.mocked(api.get).mockResolvedValueOnce({
    data: {
      data: {
        basis: 'service_cost',
        amount: 91,
        billed_amount: 91,
        service_cost: null,
        currency: 'USD',
        matched_cis: 1,
        direct_cis: 1,
        other_currency_bills: 0,
        breakdown: { direct: null, amortized_prepaid: null, allocated_k8s: null },
        coverage: { prepaid_unresolved: 1, unallocated_cluster_workloads: 0 },
      },
    },
  })
  mount(<ScopeOperations orgId="pre" by="service" subject="service-id" panel="costs" />)
  expect(await screen.findByText('No service cost attributed for this period')).toBeInTheDocument()
  expect(screen.getByText('$91.00')).toBeInTheDocument()
  expect(screen.queryByText('$0.00')).toBeNull()
})
