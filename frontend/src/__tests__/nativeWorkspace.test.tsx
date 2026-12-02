import { beforeEach, expect, it, vi } from 'vitest'
import { QueryClientProvider } from '@tanstack/react-query'
import { LinkProvider, type LinkComponentProps } from '@cloudflare/kumo/utils'
import { MemoryRouter, Routes, Route, Link, useLocation } from 'react-router-dom'
import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { forwardRef, Suspense } from 'react'
import Layout from '../components/Layout'
import WorkspaceRoute from '../features/workspace/WorkspaceRoute'
import { routeForPath } from '../app/routeCatalog'
import K8sRightsizing from '../pages/K8sRightsizing'
import { useOrgStore } from '../store/orgStore'
import { chooseOption } from '../test/chooseOption'
import { queryClient } from '../lib/queryClient'
import api, { paginatedGet } from '../lib/api'
import { fmtMoney } from '../lib/format'
vi.mock('../lib/api', () => ({default:{get:vi.fn()},paginatedGet:vi.fn()}))
vi.mock('../components/CopilotPanel',()=>({default:()=>null}))
vi.mock('../components/copilot/CopilotFab',()=>({default:()=>null}))
vi.mock('../components/NotificationBell',()=>({default:()=>null}))
vi.mock('../components/BackgroundJobsIndicator',()=>({default:()=>null}))
vi.mock('../components/GlobalSearch',()=>({default:()=>null}))
const w={id:'one',name:'Test workspace'}
const orgs=(['pre','prod'] as const).map(env=>({id:env,name:'Partition '+env,slug:env,workspace:{...w,environment:env},settings:{currency:'USD'}}))
const topologyRoutes = ['/model-topology', '/ci-topology'].map(path => routeForPath(path)!)
const RouterLink = forwardRef<HTMLAnchorElement, LinkComponentProps>(({ href, ...props }, ref) =>
  <Link ref={ref} to={href ?? '/'} {...props} />,
)
function LocalTool(){
  const org=useOrgStore(s=>s.currentOrg)
  return <><p>active target {org?.id}</p><Link to="/cmdb">Workspace inventory</Link></>
}
function TestLocation(){return <output data-testid="where">{useLocation().search}</output>}
function open(path:string){
  render(<QueryClientProvider client={queryClient}><MemoryRouter initialEntries={[path]}><LinkProvider component={RouterLink}><Suspense fallback={null}><Routes><Route element={<Layout/>}>
    <Route path="/expenses" element={<><TestLocation/><WorkspaceRoute><LocalTool/></WorkspaceRoute></>}/>
    <Route path="/cmdb" element={<WorkspaceRoute view="inventory"><LocalTool/></WorkspaceRoute>}/>
    <Route path="/k8s-rightsizing" element={<WorkspaceRoute view={routeForPath('/k8s-rightsizing')?.workspaceView}><K8sRightsizing/></WorkspaceRoute>}/>
    {topologyRoutes.map(({ path, component: Page, workspaceView }) => <Route key={path} path={path}
      element={<><TestLocation/><WorkspaceRoute view={workspaceView}><Page/></WorkspaceRoute></>}/>)}
  </Route></Routes></Suspense></LinkProvider></MemoryRouter></QueryClientProvider>)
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
    else if(url==='/workspaces/one/k8s/summary')return {data:{cluster_count:2,workload_count:0,evaluated_workload_count:0,currency_totals:[],top_namespaces:[],cluster_totals:{}}}
    else if(url.endsWith('/topology'))data={products:[],deployments:[],services:[]}
    else if(url==='/workspaces/one/relationships')data={services:0,nodes:[],groups:[]}
    else if(url==='/orgs/prod/cis')data=[]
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
it('keeps converted PRE savings visible and marks PROD estimates awaiting a rate in the owner currency',async()=>{
  const otherRequests = vi.mocked(api.get).getMockImplementation()!
  const clusterTotals = {
    east:{currency:'CNY',workload_count:1,evaluated_workload_count:1,total_savings:36.25,missing_rate_count:0},
    west:{currency:'CNY',workload_count:1,evaluated_workload_count:1,total_savings:null,missing_rate_count:1},
  }
  vi.mocked(api.get).mockImplementation(async (url, config) => {
    if (!url.endsWith('/k8s/summary')) return otherRequests(url, config)
    const selected = (config?.params as { cluster_id?: keyof typeof clusterTotals } | undefined)?.cluster_id
    const scope = selected ? {[selected]:clusterTotals[selected]} : clusterTotals
    return {data:{
      cluster_count:Object.keys(scope).length, workload_count:Object.keys(scope).length,
      evaluated_workload_count:Object.keys(scope).length, top_namespaces:[], cluster_totals:scope,
      currency_totals:[{
        currency:'CNY', total_cost:selected==='west'?null:181.25, total_savings:selected==='west'?null:36.25,
        missing_rate_count:selected==='east'?0:1,
      }],
    }}
  })
  const workloads = [
    {id:'checkout',cluster_id:'east',cluster_name:'Hong Kong PRE',namespace:'apps',workload_name:'Checkout',
      workload_type:'deployment',currency:'CNY',currency_unavailable:false,monthly_cost:181.25,potential_savings:36.25},
    {id:'orders',cluster_id:'west',cluster_name:'Hong Kong PROD',namespace:'apps',workload_name:'Orders',
      workload_type:'deployment',currency:'CNY',currency_unavailable:true,monthly_cost:null,potential_savings:null},
  ]
  vi.mocked(paginatedGet).mockImplementation(async (_path, params) => {
    const data = workloads.filter(row => !params?.cluster_id || row.cluster_id === params.cluster_id)
    return {data,meta:{page:1,per_page:50,total:data.length,total_pages:1}}
  })

  open('/k8s-rightsizing')
  expect(await screen.findByText(/Converted potential savings\/mo/i)).toBeVisible()
  expect(screen.getAllByText(fmtMoney(36.25, 'CNY')).length).toBeGreaterThan(1)
  expect(screen.getByText(`of ${fmtMoney(181.25, 'CNY')}/mo in converted costs`)).toBeVisible()
  expect((await screen.findAllByText('Pending conversion (CNY)')).length).toBeGreaterThan(0)
  expect(screen.getAllByText('Missing exchange rate for 1 workload.').length).toBeGreaterThan(0)

  const picker=screen.getByRole('combobox',{name:/^Cluster$/})
  await chooseOption(picker,'Hong Kong PROD · Production')
  expect(await screen.findByText('Hong Kong PROD')).toBeVisible()
  expect(screen.queryByText(fmtMoney(36.25, 'CNY'))).not.toBeInTheDocument()
  expect((await screen.findAllByText('Pending conversion (CNY)')).length).toBeGreaterThan(0)
  await userEvent.click(screen.getByRole('button',{name:'Table'}))
  const prodRow = await screen.findByRole('row',{name:/Orders/})
  expect(within(prodRow).getByText('Pending conversion (CNY)')).toBeVisible()
  expect(prodRow).not.toHaveTextContent(/\$\d/)

  await chooseOption(picker,'All Clusters')
  const preRow = await screen.findByRole('row',{name:/Checkout/})
  expect(within(preRow).getByText(fmtMoney(36.25, 'CNY'))).toBeVisible()
  expect(within(screen.getByRole('row',{name:/Orders/})).getByText('Pending conversion (CNY)')).toBeVisible()
  expect(api.get).toHaveBeenCalledWith('/workspaces/one/k8s/summary', expect.objectContaining({
    params: expect.objectContaining({currency_mode:'organization',cluster_id:'west'}),
  }))
  expect(paginatedGet).toHaveBeenCalledWith('/workspaces/one/k8s/workloads',
    expect.objectContaining({currency_mode:'organization',cluster_id:'west'}), expect.any(AbortSignal))
})
it('displays separate rightsizing totals for different owner currencies',async()=>{
  const otherRequests = vi.mocked(api.get).getMockImplementation()!
  vi.mocked(api.get).mockImplementation((url, config) => url.endsWith('/k8s/summary') ? Promise.resolve({
    data:{cluster_count:2,workload_count:2,evaluated_workload_count:2,top_namespaces:[],
      currency_totals:[
        {currency:'CNY',total_cost:181.25,total_savings:36.25,missing_rate_count:0},
        {currency:'EUR',total_cost:90,total_savings:5,missing_rate_count:0},
      ],
      cluster_totals:{
        east:{currency:'CNY',workload_count:1,evaluated_workload_count:1,total_savings:36.25,missing_rate_count:0},
        west:{currency:'EUR',workload_count:1,evaluated_workload_count:1,total_savings:5,missing_rate_count:0},
      },
    },
  }) : otherRequests(url, config))
  open('/k8s-rightsizing')
  expect(await screen.findByText(`of ${fmtMoney(181.25, 'CNY')}/mo total`)).toBeVisible()
  expect(screen.getByText(`of ${fmtMoney(90, 'EUR')}/mo total`)).toBeVisible()
  expect(screen.getAllByText(fmtMoney(36.25, 'CNY')).length).toBeGreaterThan(1)
  expect(screen.getAllByText(fmtMoney(5, 'EUR')).length).toBeGreaterThan(1)
  for (const currency of ['CNY','EUR','USD']) {
    expect(screen.queryByText(fmtMoney(41.25, currency))).not.toBeInTheDocument()
  }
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
it('keeps the workspace relationship overview distinct from the source-scoped CI explorer',async()=>{
  open('/model-topology')
  const relationshipCounts={name:'0 models · 0 recorded relationships'}
  expect(await screen.findByRole('heading',relationshipCounts)).toBeVisible()
  expect(screen.queryByRole('combobox',{name:'Resource scope for this operation'})).not.toBeInTheDocument()
  const navigation=within(screen.getByRole('navigation',{name:'Primary navigation'}))
  const modelLink=navigation.getByRole('link',{name:/^Relationship Overview$/})
  const ciLink=navigation.getByRole('link',{name:/^CI Topology$/})
  expect(modelLink).toHaveAttribute('href','/model-topology')
  expect(ciLink).toHaveAttribute('href','/ci-topology')
  expect(modelLink).toHaveAttribute('aria-current','page')

  await userEvent.click(ciLink)
  expect(await screen.findByRole('heading',{name:'CI Topology',level:1})).toBeVisible()
  expect(ciLink).toHaveAttribute('aria-current','page')
  expect(screen.queryByRole('heading',relationshipCounts)).not.toBeInTheDocument()
  const scope=await screen.findByRole('combobox',{name:'Resource scope for this operation'})
  await chooseOption(scope,'Account prod · Partition prod')
  expect(await screen.findByRole('heading',{name:'Choose a starting CI'})).toBeVisible()
  expect(screen.getByRole('tab',{name:'Hierarchy tree'})).toBeVisible()
  expect(screen.getByTestId('where')).toHaveTextContent('org=prod')
  await waitFor(()=>expect(api.get).toHaveBeenCalledWith('/orgs/prod/cis',expect.anything()))

  await userEvent.click(modelLink)
  expect(await screen.findByRole('heading',relationshipCounts)).toBeVisible()
  expect(screen.queryByRole('combobox',{name:'Resource scope for this operation'})).not.toBeInTheDocument()
  expect(modelLink).toHaveAttribute('aria-current','page')
})
