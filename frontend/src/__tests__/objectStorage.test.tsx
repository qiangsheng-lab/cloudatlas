import i18n from '../i18n'
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { beforeEach, expect, it, vi } from 'vitest'
import api from '../lib/api'
import ObjectStorage from '../pages/ObjectStorage'
import { Bills } from '../features/object-storage/Billing'
import { useOrgStore } from '../store/orgStore'
import { cloudServiceLabel } from '../lib/objectStorage'
import { recommendationTitle } from '../lib/recommendations'

vi.mock('../lib/api', () => ({ default: { get: vi.fn() } }))
const get=vi.mocked(api.get)
const org=(scope:'pre'|'prod')=>({id:scope,name:scope,slug:scope,workspace:{id:'shared',name:'Shared catalog',environment:scope}})
const bucket={id:'bucket-1',name:'finance-reports',ci_id:'ci-1',cloud_account_id:'account',account_name:'First account',provider:'alibaba',region:'cn-hongkong',owners:[],cost:0}
const overview={buckets:[bucket,{...bucket,id:'bucket-2',name:'archive-reports',cost:null}],accounts:[{id:'account',name:'First account'}],allocation:[],bucket_count:2,unclaimed_count:2,billed_count:1,period_cost:0,allocated_cost:0,unallocated_cost:0,excluded_currency_rows:0,currency:'CNY',can_bind:false,can_import:false,can_allocate:false}
const details={...bucket,environment:'pre',cloud_resource_id:bucket.name,last_seen:'2026-10-01T00:00:00Z',tags:{env:'pre'},usage:{object_count:null,size_bytes:null,covered_objects:null,covered_bytes:null,latest_at:null,full_at:null},trend:[],breakdown:[],imports:[],rules:[],service_costs:[]}
function show(url='/object-storage'){
 const qc=new QueryClient({defaultOptions:{queries:{retry:false}}})
 return render(<QueryClientProvider client={qc}><MemoryRouter initialEntries={[url]}><ObjectStorage/></MemoryRouter></QueryClientProvider>)
}
beforeEach(()=>{
 useOrgStore.getState().setCurrentOrg(org('pre'))
 get.mockReset().mockImplementation(async url=>{
   const meta={page:1,total_pages:1,per_page:20,total:2}
   if(url==='/orgs/pre/object-storage')return {data:{data:overview,meta}}
   if(url==='/orgs/pre/object-storage/buckets/bucket-1')return {data:{data:details}}
   if(url.endsWith('/opportunities'))return {data:{data:{groups:[],names:[],currency:'CNY'},meta}}
   if(url.endsWith('/bills'))return {data:{data:[],meta}}
   if(url==='/orgs/prod/object-storage')return {data:{data:{...overview,buckets:[],accounts:[],bucket_count:0,unclaimed_count:0,billed_count:0,period_cost:null},meta}}
   throw Error('Unexpected API call')
 })
})
it('shows actual zero and missing bills separately, and leaves duplicate analysis on demand', async()=>{
 show('/object-storage?service=shared-service')
 const table=await screen.findByRole('table')
 expect(within(table).getByRole('row',{name:/finance-reports/})).toHaveTextContent('0.00')
 expect(within(table).getByRole('row',{name:/archive-reports/})).toHaveTextContent('No matched bill')
 expect(get.mock.calls.some(([url])=>url.includes('duplicates')||url.includes('opportunities'))).toBe(false)
 expect(get.mock.calls[0][1]).toMatchObject({params:{service_id:'shared-service'}})
 await userEvent.click(within(table).getByRole('button',{name:'finance-reports'}))
 const dialog=await screen.findByRole('dialog')
 expect(await within(dialog).findByText('This bucket has no business service assigned.')).toBeInTheDocument()
 expect(within(dialog).queryByRole('button',{name:'Link service'})).not.toBeInTheDocument()
 await userEvent.click(within(dialog).getByRole('button',{name:'Cost and usage'}))
 expect(within(dialog).getAllByText('Not collected')).toHaveLength(2)
 await userEvent.click(within(dialog).getByRole('button',{name:'Opportunities'}))
 await within(dialog).findByText('Import an object inventory to evaluate duplicate content.')
 expect(within(dialog).queryByRole('button',{name:'Import inventory'})).not.toBeInTheDocument()
})
it('loads an independent empty inventory for the other environment',async()=>{
 show();await screen.findByRole('button',{name:'finance-reports'})
 act(()=>useOrgStore.getState().setCurrentOrg(org('prod')))
 await screen.findByText('No object storage buckets have been discovered in this scope.')
 await waitFor(()=>expect(screen.queryByText('finance-reports')).not.toBeInTheDocument())
})

it('shows tentative team evidence and the bucket split receipt separately from the daily bill', async () => {
  const nameTeam = {
    team_id: 'team-1', team_name: 'Example Finance', token: 'finance',
    catalog_kind: 'product', catalog_name: 'Example Ledger',
  }
  const matchedBucket = { ...bucket, name_teams: [nameTeam] }
  const meta = { page: 1, total_pages: 1, per_page: 20, total: 1 }
  get.mockImplementation(async url => {
    if (url === '/orgs/pre/object-storage') {
      return { data: { data: { ...overview, buckets: [matchedBucket], team_count: 1 }, meta } }
    }
    if (url === '/orgs/pre/object-storage/buckets/bucket-1') {
      return { data: { data: { ...details, name_teams: [nameTeam] } } }
    }
    if (url === '/orgs/pre/object-storage/bills') {
      return { data: { data: [{
        expense_id: 'expense-1', seq: 1, account_name: 'First account',
        cloud_resource_id: 'oss-account-meter', date: '2026-10-01',
        billed_bucket_name: matchedBucket.name, bill_source: 'ListSplitSummary',
        cost: 0.000014, currency: 'CNY', category: 'requests', allocation: 'unclaimed',
      }], meta } }
    }
    throw Error('Unexpected API call')
  })

  show()
  const row = await screen.findByRole('row', { name: /finance-reports/ })
  expect(row).toHaveTextContent('Bucket name match · finance')
  await userEvent.click(within(row).getByRole('button', { name: matchedBucket.name }))
  const dialog = await screen.findByRole('dialog')
  expect(await within(dialog).findByText('Catalog match · Example Ledger')).toBeInTheDocument()
  expect(within(dialog).getByText('This bucket has no business service assigned.')).toBeInTheDocument()

  await userEvent.click(within(dialog).getByRole('button', { name: 'Cost and usage' }))
  const bill = await within(dialog).findByRole('row', { name: /oss-account-meter/ })
  expect(bill).toHaveTextContent('Split bill bucket · finance-reports')
  expect(bill).toHaveTextContent('0.000014')
  await userEvent.click(within(bill).getByText('View source'))
  expect(within(bill).getByText('Alibaba Cloud split bill · ListSplitSummary')).toBeVisible()
})

it('debounces bucket search and keeps only inert results while the request is pending', async () => {
  const meta = { page: 1, total_pages: 1, per_page: 20, total: 2 }
  const searched = { ...overview, buckets: [bucket] }
  let finishSearch!: () => void
  get.mockImplementation(async (_url, config) => {
    if (config?.params.search) {
      await new Promise<void>(resolve => { finishSearch = resolve })
      return { data: { data: searched, meta } }
    }
    return { data: { data: overview, meta } }
  })

  show()
  const oldResult = await screen.findByRole('button', { name: 'archive-reports' })
  const search = screen.getByRole('searchbox')
  fireEvent.change(search, { target: { value: 'f' } })
  fireEvent.change(search, { target: { value: 'fin' } })
  fireEvent.change(search, { target: { value: '  finance  ' } })
  expect(get).toHaveBeenCalledTimes(1)
  await waitFor(() => expect(get).toHaveBeenCalledTimes(2))
  expect(get).toHaveBeenLastCalledWith('/orgs/pre/object-storage',
    expect.objectContaining({ params: expect.objectContaining({ search: 'finance', page: 1 }) }))
  expect(await screen.findByText('Updating results…')).toBeInTheDocument()
  expect((oldResult.closest('[aria-busy="true"]') as HTMLElement).inert).toBe(true)
  expect(search).toBeEnabled()
  await act(async () => finishSearch())
  await waitFor(() => expect(screen.queryByText('archive-reports')).not.toBeInTheDocument())
  expect(screen.getByRole('button', { name: 'finance-reports' })).toBeEnabled()
})

it('keeps bill rows during pagination and resets them when access changes', async () => {
  const period = { start_date: '2026-10-01', end_date: '2026-10-31' }
  const bill = {
    expense_id: 'row-1', seq: 1, account_name: 'First account',
    cloud_resource_id: 'old-meter', date: '2026-10-01',
    cost: 0, currency: 'CNY', category: 'requests', allocation: 'unclaimed',
  }
  let finishPage!: () => void
  let finishRevision!: () => void
  get.mockResolvedValueOnce({ data: { data: [bill], meta: { page: 1, total_pages: 2, per_page: 10, total: 11 } } })
  get.mockImplementationOnce(async () => {
    await new Promise<void>(resolve => { finishPage = resolve })
    return { data: { data: [bill], meta: { page: 2, total_pages: 2, per_page: 10, total: 11 } } }
  })
  get.mockImplementationOnce(async () => {
    await new Promise<void>(resolve => { finishRevision = resolve })
    return {
      data: { data: [{ ...bill, cloud_resource_id: 'new-meter' }],
        meta: { page: 1, total_pages: 1, per_page: 10, total: 1 } },
    }
  })

  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const view = (revision: string) => (
    <QueryClientProvider client={client}>
      <Bills scopeId="shared" workspace visibilityRevision={revision} period={period} currency="CNY" />
    </QueryClientProvider>
  )
  const { rerender } = render(view('old-revision'))
  const oldBill = await screen.findByText('old-meter')
  await userEvent.click(screen.getByRole('button', { name: 'Next' }))
  expect(await screen.findByText('Updating results…')).toBeInTheDocument()
  expect((oldBill.closest('[aria-busy="true"]') as HTMLElement).inert).toBe(true)
  expect(get).toHaveBeenLastCalledWith('/workspaces/shared/object-storage/bills',
    expect.objectContaining({ params: expect.objectContaining({ page: 2 }) }))

  rerender(view('new-revision'))
  await waitFor(() => expect(get).toHaveBeenCalledTimes(3))
  expect(get).toHaveBeenLastCalledWith('/workspaces/shared/object-storage/bills',
    expect.objectContaining({ params: expect.objectContaining({ page: 1 }) }))
  expect(screen.queryByText('old-meter')).not.toBeInTheDocument()
  await act(async () => { finishPage(); finishRevision() })
  expect(await screen.findByText('new-meter')).toBeVisible()
  expect(screen.queryByText('old-meter')).not.toBeInTheDocument()
})

it('localizes provider product labels without editing identifiers inside a resource name',()=>{
 expect(cloudServiceLabel('Aliyun OSS')).toContain('Object Storage')
 expect(cloudServiceLabel('Amazon S3')).toContain('AWS')
 expect(cloudServiceLabel('OSS-archive-account')).toBe('OSS-archive-account')
 expect(recommendationTitle(i18n.getFixedT('en'), {rec_type:'abandoned_s3_bucket',title:'Abandoned S3 Bucket: finance-S3-archive'})).toBe('Idle object storage bucket · finance-S3-archive')
})
