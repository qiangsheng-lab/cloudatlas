import {useState} from 'react'
import {useQuery} from '@tanstack/react-query'
import {useTranslation} from 'react-i18next'
import api from '../../lib/api'
import {ReportQueryState} from '../../components/shared/ReportQueryState'
interface Region {region:string;checked:number;complete:number;backends:number;reasons:Record<string,number>;last_complete?:string}
export function AccountNetworkCoverage({orgId,id}:{orgId:string;id:string}) {
 const {t,i18n}=useTranslation(),[open,setOpen]=useState(false)
 const q=useQuery({queryKey:['network-account-coverage',orgId,id],enabled:open,queryFn:async({signal})=>(await api.get<{data:Region[]}>('/orgs/'+orgId+'/cloud-accounts/'+id+'/network-evidence',{signal})).data.data})
 return <details className="mb-3" onToggle={e=>setOpen(e.currentTarget.open)}><summary className="cursor-pointer">{t('network.coverage')}</summary>
 {open && <ReportQueryState query={q}>{!q.data?.length && <p>{t('network.unknown')}</p>}{q.data?.map(r=><section className="border-s-2 border-edge ps-2" key={r.region}>
 <strong>{r.region}</strong><p>{t('network.checked',{count:r.checked})} · {t('network.completeCount',{count:r.complete})} · {t('network.backends',{count:r.backends})}</p>
 {r.last_complete && <p>{t('network.lastComplete')} · <time dateTime={r.last_complete}>{new Date(r.last_complete).toLocaleString(i18n.language)}</time></p>}
 {Object.entries(r.reasons).map(([v,n])=><p key={v}>{t('network.pending')} · {t('network.value.'+v,{defaultValue:v})} · {n}</p>)}</section>)}</ReportQueryState>}</details>
}
