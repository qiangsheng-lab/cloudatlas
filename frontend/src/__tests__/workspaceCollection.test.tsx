import { QueryClient,QueryClientProvider } from '@tanstack/react-query'
import { render,screen,within,waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { MemoryRouter } from 'react-router-dom'
import { beforeEach,expect,it,vi } from 'vitest'
import CloudAccounts from '../pages/CloudAccounts'
import BillingImport from '../pages/BillingImport'
import { useOrgStore } from '../store/orgStore'
import api from '../lib/api'
import { chooseOption } from '../test/chooseOption'

vi.mock('../lib/api',async(importOriginal)=>{
  const real=await importOriginal<typeof import('../lib/api')>()
  return {...real,default:{get:vi.fn(),post:vi.fn(),put:vi.fn(),delete:vi.fn()},listWorkspaceJobs:vi.fn(async()=>[]),
    getWorkspaceJob:vi.fn(async()=>({id:'new-job',cloud_account_id:'b',account_name:'Aliyun production',status:'succeeded',
      job_kind:'billing_import',result:{raw_rows_inserted:8,days_imported:1,provider:'alibaba'}}))}
})
const ws={id:'w',name:'Business'},org={id:'legacy-pre',name:'Operations',slug:'local',workspace:ws}
const accounts=['Aliyun pre-production','Aliyun production'].map((name,i)=>({id:i?'b':'a',name,provider:'alibaba',is_active:true,can_manage:!i,
  credential_status:'configured',currency:'CNY',resource_count:10,last_sync_at:null}))
function show(page:'accounts'|'billing'){
  render(<MemoryRouter initialEntries={[page==='billing'?'/billing-import?account=b':'/cloud-accounts']}><QueryClientProvider client={new QueryClient({defaultOptions:{queries:{retry:false}}})}>
      {page==='accounts'?<CloudAccounts/>:<BillingImport/>}
  </QueryClientProvider></MemoryRouter>)
}
beforeEach(()=>{
  vi.clearAllMocks();useOrgStore.getState().setMemberships([org],[ws])
  vi.mocked(api.get).mockImplementation(async path=>{
    if(path.endsWith('/visibility'))return {data:{data:{revision:'test'}}}
    if(path==='/workspaces/w/cloud-accounts')return {data:{data:accounts,meta:{total_pages:1},can_maintain:true,can_create:false}}
    if(path.endsWith('/billing/history'))return {data:{data:accounts.map(a=>({cloud_account_id:a.id,account_name:a.name,provider:'alibaba',raw_rows:8,expense_rows:8})),meta:{total_pages:1}}}
    throw new Error('Unexpected read '+path)
  })
  vi.mocked(api.post).mockResolvedValue({data:{data:{id:'new-job'}}})
})
it('shows identical collection controls and limits credential maintenance to the original connection',async()=>{
  show('accounts')
  for(const a of accounts){
    const row=(await screen.findByRole('cell',{name:a.name})).closest('tr')!
    expect(within(row).getAllByRole('button').map(b=>b.textContent)).toEqual(['Test','Sync'])
    expect(within(row).getByRole('link',{name:'Billing Import'})).toHaveAttribute('href','/billing-import?account='+a.id)
  }
  await userEvent.click(screen.getByRole('button',{name:'Connection maintenance'}))
  const dialog=await screen.findByRole('dialog')
  await userEvent.click(await within(dialog).findByRole('combobox'))
  expect(await screen.findByRole('option',{name:accounts[0].name})).toBeVisible()
  expect(screen.queryByRole('option',{name:accounts[1].name})).toBeNull()
})
it('opens the linked production account and submits its workspace import without production organization membership',async()=>{
  show('billing')
  const picker=await screen.findByRole('combobox',{name:'Cloud account'})
  await waitFor(()=>expect(picker).toHaveTextContent('Aliyun production'))
  await chooseOption(picker,/Aliyun pre-production/);await chooseOption(picker,/Aliyun production/)
  const days=screen.getByRole('spinbutton');await userEvent.clear(days);await userEvent.type(days,'1')
  await userEvent.click(screen.getByRole('button',{name:'Run Import'}))
  expect(api.post).toHaveBeenCalledWith('/workspaces/w/billing/import',{cloud_account_id:'b',days:1})
  expect(await screen.findByTestId('billing-result-box')).toHaveTextContent('8')
  expect(vi.mocked(api.get).mock.calls.map(([path])=>path).some(path=>path.startsWith('/orgs/'))).toBe(false)
})
