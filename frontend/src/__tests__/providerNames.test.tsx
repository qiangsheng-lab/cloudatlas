import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { ProviderBadge } from '../components/shared/ProviderBadge'
import i18n from '../i18n'
import api from '../lib/api'
import { providerChartColor } from '../lib/chartTheme'
import { providerLabel } from '../lib/providers'
import CostMap from '../pages/CostMap'
import { useOrgStore } from '../store/orgStore'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))

afterEach(async () => {
  vi.unstubAllGlobals()
  vi.clearAllMocks()
  await act(async () => { await i18n.changeLanguage('en') })
})

describe('cloud provider names', () => {
  it('translates known aliases and preserves unrecognized names and account labels', () => {
    const en = i18n.getFixedT('en'), zh = i18n.getFixedT('zh')
    for (const value of ['alibaba', ' ALIBABA ', 'Aliyun', 'alicloud', 'alibaba_cloud', 'Alibaba Cloud', '阿里云']) {
      expect(providerLabel(value, zh)).toBe('阿里云')
      expect(providerLabel(value, en)).toBe('Alibaba Cloud')
    }
    expect(providerLabel('亚马逊云科技（AWS）', en)).toBe('AWS')
    expect(providerLabel('GCP', zh)).toBe('谷歌云')
    expect(providerLabel('K8s', en)).toBe('Kubernetes')
    expect(providerLabel('Unknown', zh)).toBe('未知云厂商')
    expect(providerLabel('  ', en)).toBe('—')
    expect(providerLabel(null, zh)).toBe('—')
    expect(providerLabel('Aliyun production', zh)).toBe('Aliyun production')
    expect(providerLabel('Private Cloud', en)).toBe('Private Cloud')
  })

  it('updates an already visible provider badge when the language changes', async () => {
    await i18n.changeLanguage('en')
    render(<ProviderBadge provider="ALIYUN" />)
    expect(screen.getByText('Alibaba Cloud')).toBeVisible()
    await act(async () => { await i18n.changeLanguage('zh') })
    expect(screen.getByText('阿里云')).toBeVisible()
  })

  it('assigns distinct chart colors to the providers shown in the cost map legend', () => {
    const colors = ['AWS', 'Alibaba Cloud', 'Azure', 'GCP', 'Kubernetes'].map(providerChartColor)
    expect(new Set(colors).size).toBe(colors.length)
    expect(providerChartColor('Aliyun')).toBe(providerChartColor('alibaba'))
  })

  it('translates the cost map legend and drill-down label while sending the original filter value', async () => {
    await i18n.changeLanguage('zh')
    const org = { id: 'provider-display', name: 'Example', slug: 'example' }
    useOrgStore.setState({ currentOrg: org, organizations: [org] })
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue({
      ok: true, json: async () => ({ type: 'Topology', arcs: [], objects: { countries: { type: 'GeometryCollection', geometries: [] } } }),
    }))
    vi.mocked(api.get).mockImplementation(async (url, config) => {
      if (url.endsWith('/region-expenses')) return { data: { total_cost: 10, expenses: [
        {
          cloud_type: 'ALIBABA', region: 'cn-hongkong', total_cost: 10, resource_count: 1, pct: 100,
          coordinates: { lat: 22.32, lon: 114.17 }, label: 'Hong Kong', label_zh: '中国香港',
        },
      ] } }
      const primary = (config?.params as { primary_dim?: string } | undefined)?.primary_dim
      return { data: {
        dims: { primary, secondary: null }, total_cost: 10,
        nodes: primary === 'cloud' ? [{ key: 'ALIBABA', label: 'ALIBABA', cost: 10, pct: 100, resource_count: 1 }] : [],
      } }
    })
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(<QueryClientProvider client={client}><CostMap /></QueryClientProvider>)
    expect(within(await screen.findByRole('list')).getByText('阿里云')).toBeVisible()
    expect(screen.getByRole('button', { name: '7 天' })).toBeVisible()
    expect(screen.getByRole('button', { name: '本月至今' })).toBeVisible()
    expect(screen.getByRole('combobox', { name: '云厂商' })).toHaveTextContent(/^全部$/)
    expect(screen.getByRole('combobox', { name: '区域' })).toHaveTextContent(/^全部$/)
    expect(screen.queryByText('ALIBABA')).toBeNull()
    await userEvent.click(screen.getByRole('tab', { name: '矩形树图' }))
    await chooseOption(screen.getByRole('combobox', { name: '分组依据' }), '云厂商')
    await userEvent.click(await screen.findByRole('cell', { name: '阿里云' }))
    await waitFor(() => expect(api.get).toHaveBeenCalledWith('/orgs/provider-display/expenses/cost-map',
      expect.objectContaining({ params: expect.objectContaining({ filter_dim: 'cloud', filter_val: 'ALIBABA' }) })))
    expect(screen.getByText('云厂商: 阿里云')).toBeVisible()
    await act(async () => { await i18n.changeLanguage('en') })
    expect(await screen.findByText('Cloud provider: Alibaba Cloud')).toBeVisible()
  })
})

it('retains the cost map report during a date refresh within the same access scope', async () => {
  const org = { id: 'map-refresh', name: 'Example', slug: 'example' }
  useOrgStore.setState({ currentOrg: org, organizations: [org] })
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue({
    ok: true, json: async () => ({ type: 'Topology', arcs: [], objects: { countries: { type: 'GeometryCollection', geometries: [] } } }),
  }))
  const report = (region: string) => ({ data: {
    total_cost: 10, start_date: '2026-11-01', end_date: '2026-11-07',
    expenses: [{ cloud_type: 'AWS', region, label: 'Example region', total_cost: 10, resource_count: 1, pct: 100, coordinates: null }],
  } })
  let completeRange: (value: ReturnType<typeof report>) => void = () => {}
  let completeAccess: (value: ReturnType<typeof report>) => void = () => {}
  const rangeRequest = new Promise<ReturnType<typeof report>>(resolve => { completeRange = resolve })
  const accessRequest = new Promise<ReturnType<typeof report>>(resolve => { completeAccess = resolve })
  vi.mocked(api.get).mockResolvedValueOnce(report('initial-region'))
    .mockReturnValueOnce(rangeRequest).mockReturnValueOnce(accessRequest)

  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const accessKey = ['cmdb-visibility', org.id]
  client.setQueryData(accessKey, { data: 'initial', meta: { access_revision: 'reader' } })
  render(<QueryClientProvider client={client}><CostMap /></QueryClientProvider>)
  await screen.findByRole('cell', { name: 'initial-region' })

  const date = screen.getByRole('button', { name: '7d' })
  await userEvent.click(date)
  expect(await screen.findByText('Updating results…')).toBeVisible()
  expect(screen.getByText('initial-region').closest('[aria-busy="true"]')).toBeInTheDocument()
  expect(date).toBeEnabled()
  await act(async () => completeRange(report('new-range')))
  expect(await screen.findByRole('cell', { name: 'new-range' })).toBeVisible()

  act(() => client.setQueryData(accessKey, { data: 'changed', meta: { access_revision: 'limited' } }))
  await waitFor(() => expect(screen.queryByText('new-range')).not.toBeInTheDocument())
  expect(screen.queryByText('Updating results…')).not.toBeInTheDocument()
  await act(async () => completeAccess(report('limited-region')))
  expect(await screen.findByRole('cell', { name: 'limited-region' })).toBeVisible()
})
