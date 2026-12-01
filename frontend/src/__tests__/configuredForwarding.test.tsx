import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { expect, it, vi } from 'vitest'
import api from '../lib/api'
import { ForwardingOverview } from '../features/cmdb/ForwardingOverview'
import { NetworkEvidence } from '../features/cmdb/NetworkEvidence'

vi.mock('../lib/api',()=>({default:{get:vi.fn()}}))
function show(node:React.ReactNode){
 return render(<MemoryRouter initialEntries={['/services?direction=both&hops=3']}><QueryClientProvider client={new QueryClient({defaultOptions:{queries:{retry:false}}})}>{node}</QueryClientProvider></MemoryRouter>)
}
const page={page:1,total_pages:1,per_page:6,total:1}
it('links a configured target to reverse impact and fetches listener evidence on demand',async()=>{
 const get=vi.mocked(api.get)
 get.mockImplementation(async url=>{
   if(url.endsWith('forwarding'))return {data:{data:[{deployment_id:'d',deployment_name:'Payments pre',lb_id:'lb',lb_name:'Primary ingress',edge_id:'edge',target_id:'pod',target_name:'payments-pod',coverage:'complete'}],meta:page}}
   if(url.endsWith('/edges/edge/evidence'))return {data:{data:[{id:'m',group_kind:'alb',group_id:'group-fixture',target_type:'Eni',forwarding:true,status:'confirmed',resolution:'resolved',bindings:[{kind:'rule',listener_id:'listener-fixture',listener_port:443}]}],meta:{...page,coverage:'complete'}}}
   throw Error(url)
 })
 show(<ForwardingOverview orgId="org" by="service" subject="s"/>)
 const link=await screen.findByRole('link',{name:/payments-pod/i})
 const url=new URL(link.getAttribute('href')!, 'http://local')
 expect(Object.fromEntries(url.searchParams)).toMatchObject({ci:'pod',org:'org',panel:'impact',network_mode:'forwarding',direction:'both',hops:'3'})
 expect(get).not.toHaveBeenCalledWith(expect.stringContaining('/edges/'),expect.anything())
 const details=screen.getByText('Configured forwarding evidence').closest('details')!
 details.open=true;fireEvent(details,new Event('toggle'))
 expect(await screen.findByText(/listener-fixture/)).toBeInTheDocument()
})
it('distinguishes an incomplete scan with a reason from a complete empty group',async()=>{
 const get=vi.mocked(api.get)
 get.mockResolvedValue({data:{data:[],meta:{...page,coverage:'partial',pending:1,issues:['AccessDenied']}}})
 show(<NetworkEvidence orgId="org" ciId="lb"/>)
 const details=screen.getByText('Configured forwarding evidence').closest('details')!
 details.open=true;fireEvent(details,new Event('toggle'))
 await waitFor(()=>expect(screen.getByText(/AccessDenied/)).toBeInTheDocument())
 expect(screen.getByText('Collection incomplete')).toBeInTheDocument()
 expect(screen.queryByText('Complete collection found no forwarding backends')).not.toBeInTheDocument()
})
