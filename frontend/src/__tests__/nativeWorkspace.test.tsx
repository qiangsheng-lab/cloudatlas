import { beforeEach, expect, it, vi } from 'vitest'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Routes, Route, Link, useLocation } from 'react-router-dom'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { Suspense } from 'react'
import Layout from '../components/Layout'
import WorkspaceRoute from '../features/workspace/WorkspaceRoute'
import { routeForPath } from '../app/routeCatalog'
import K8sRightsizing from '../pages/K8sRightsizing'
import { useOrgStore } from '../store/orgStore'
import { chooseOption } from '../test/chooseOption'
import { queryClient } from '../lib/queryClient'
import api from '../lib/api'
vi.mock('../lib/api', () => ({default:{get:vi.fn()}}))
vi.mock('../components/CopilotPanel',()=>({default:()=>null}))
vi.mock('../components/copilot/CopilotFab',()=>({default:()=>null}))
vi.mock('../components/NotificationBell',()=>({default:()=>null}))
vi.mock('../components/BackgroundJobsIndicator',()=>({default:()=>null}))
vi.mock('../components/GlobalSearch',()=>({default:()=>null}))
const w={id:'one',name:'Test workspace'}
const orgs=(['pre','prod'] as const).map(env=>({id:env,name:'Partition '+env,slug:env,workspace:{...w,environment:env},settings:{currency:'USD'}}))
function LocalTool(){
  const org=useOrgStore(s=>s.currentOrg)
  return <><p>active target {org?.id}</p><Link to="/cmdb">Workspace inventory</Link></>
}
function TestLocation(){return <output data-testid="where">{useLocation().search}</output>}
function open(path:string){
  render(<QueryClientProvider client={queryClient}><MemoryRouter initialEntries={[path]}><Suspense fallback={null}><Routes><Route element={<Layout/>}>
    <Route path="/expenses" element={<><TestLocation/><WorkspaceRoute><LocalTool/></WorkspaceRoute></>}/>
    <Route path="/cmdb" element={<WorkspaceRoute view="inventory"><LocalTool/></WorkspaceRoute>}/>
    <Route path="/k8s-rightsizing" element={<WorkspaceRoute view={routeForPath('/k8s-rightsizing')?.workspaceView}><K8sRightsizing/></WorkspaceRoute>}/>
  </Route></Routes></Suspense></MemoryRouter></QueryClientProvider>)
}
beforeEach(()=>{
  queryClient.clear();useOrgStore.getState().clearOrg()
  vi.stubGlobal('matchMedia',vi.fn(()=>({matches:true,addEventListener:vi.fn(),removeEventListener:vi.fn()})))
  Object.defineProperty(HTMLElement.prototype,'scrollTo',{value:vi.fn(),configurable:true})
  vi.mocked(api.get).mockImplementation(async(url)=>{
    let data:unknown
    if(url==='/workspaces/context')data={organizations:orgs,workspaces:[w]}
    else if(url==='/workspaces')data=[w]
    else if(url.endsWith('/management-scopes'))data=orgs.map(o=>({id:o.id,name:o.name,accounts:['Account '+o.id]}))
    else if(url.endsWith('/cmdb/visibility'))return {data:{data:'revision',meta:{restricted:false}}}
    else if(url.endsWith('/visibility'))data={revision:'test',access_admin:false}
    else if(url==='/workspaces/one/k8s/clusters')return {data:{data:[
      {id:'east',name:'Hong Kong PRE',account_name:'Pre',namespaces:[]},
      {id:'west',name:'Hong Kong PROD',account_name:'Production',namespaces:[]},
    ],meta:{total_pages:1,per_page:50}}}
    else if(url==='/workspaces/one/k8s/summary')return {data:{cluster_count:2,workload_count:0,total_cost:0,total_savings:0,top_namespaces:[],cluster_totals:{}}}
    else if(url.endsWith('/topology'))data={products:[],deployments:[],services:[]}
    else if(url.endsWith('/cloud-accounts'))return {data:{data:[],meta:{total_pages:1}}}
    else if(url.endsWith('/inventory'))return {data:{data:[{id:'asset',name:'Across partitions',type_key:'cloud_instance',type_name:'Instance',is_builtin:true}],meta:{total:1,total_pages:1}}}
    else data={settings:{currency:'USD'}}
    return {data:{data}}
  })
})
it('shows all authorized rightsizing clusters without selecting a source organization',async()=>{
  open('/k8s-rightsizing')
  expect(await screen.findByText('Hong Kong PROD')).toBeVisible()
  expect(screen.getByText('Hong Kong PRE')).toBeVisible()
  expect(screen.queryByRole('combobox',{name:'Resource scope for this operation'})).toBeNull()
  expect(vi.mocked(api.get).mock.calls.some(([url])=>url.startsWith('/orgs/') && url.includes('/k8s/'))).toBe(false)
})
it.each(orgs)('migrates the old $id preference to one workspace without storing a source partition',async(org)=>{
  localStorage.setItem('cloudatlas-org',JSON.stringify({state:{currentOrg:org,organizations:orgs},version:0}))
  await useOrgStore.persist.rehydrate()
  open('/cmdb')
  expect(await screen.findByText('Across partitions')).toBeVisible()
  expect(JSON.parse(localStorage.getItem('cloudatlas-org')!).state).toEqual({workspaceId:w.id})
  expect(screen.queryByText('Environment',{exact:true})).toBeNull()
  expect(screen.queryByRole('combobox',{name:'Resource scope for this operation'})).toBeNull()
  expect(useOrgStore.getState().currentOrg).toBeNull()
})
it('requires a target for a local operation without changing the inventory scope',async()=>{
  open('/expenses')
  const choose=await screen.findByRole('combobox',{name:'Resource scope for this operation'})
  await chooseOption(choose,'Account prod · Partition prod')
  expect(await screen.findByText('active target prod')).toBeVisible()
  expect(screen.getByTestId('where')).toHaveTextContent('org=prod')
  await userEvent.click(screen.getByRole('link',{name:'Workspace inventory'}))
  expect(await screen.findByText('Across partitions')).toBeVisible()
  expect(useOrgStore.getState().currentOrg).toBeNull()
  expect(vi.mocked(api.get).mock.calls.some(([url])=>url==='/workspaces/one/inventory')).toBe(true)
})
it('rejects a foreign operation URL without mounting the local tool',async()=>{
  open('/expenses?org=elsewhere')
  expect(await screen.findByText('This operation target is unavailable.')).toBeVisible()
  expect(screen.queryByText(/active target/)).toBeNull()
})
