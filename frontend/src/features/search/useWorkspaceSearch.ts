import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import api from '../../lib/api'

export interface WorkspaceSearchResults {
  cis: Array<{ id: string; name: string; display_name: string }>
  resources: Array<{ id: string; name: string | null; resource_type: string | null; cost: number }>
  recommendations: Array<{ id: string; title: string; rec_type: string; savings: number }>
  services: Array<{ id: string; name: string; display_name: string }>
  pools: Array<{ id: string; name: string }>
}

export const EMPTY_RESULTS: WorkspaceSearchResults = {
  cis: [], resources: [], recommendations: [], services: [], pools: [],
}

/** Query identity includes the workspace and term; cancellation prevents stale results. */
export function useWorkspaceSearch(orgId: string | undefined, term: string, open: boolean, workspaceId?: string) {
  const query = term.trim()
  const [debounced, setDebounced] = useState('')
  useEffect(() => {
    if (!open) { setDebounced(''); return }
    const timer = setTimeout(() => setDebounced(query), 200)
    return () => clearTimeout(timer)
  }, [query, open])
  const ready = open && !!(workspaceId || orgId) && query.length >= 2 && debounced === query
  const result = useQuery({
    queryKey: ['workspace-search', orgId, query],
    enabled: ready && !!orgId,
    queryFn: async ({ signal }) => {
      const response = await api.get<{ data: WorkspaceSearchResults }>(
        `/orgs/${orgId}/search`, { params: { q: query }, signal },
      )
      return response.data.data
    },
    retry: false,
    staleTime: 15_000,
  })
  const directory = useQuery({
    queryKey:['ws-search',workspaceId,query], enabled:ready && !!workspaceId, staleTime:0,retry:false,
    queryFn:async({signal})=>(await api.get<{data:Pick<WorkspaceSearchResults,'cis'|'services'>}>(`/workspaces/${workspaceId}/search`,{params:{q:query},signal})).data.data,
  })
  const local = orgId ? result.data : undefined
  return {
    results: !ready ? EMPTY_RESULTS : workspaceId
      ? {...(local||EMPTY_RESULTS),cis:directory.data?.cis||[],services:directory.data?.services||[]}
      : local || EMPTY_RESULTS,
    loading: open && !!(workspaceId||orgId) && query.length>=2 && (!ready || (!!workspaceId&&directory.isPending) || (!!orgId&&result.isPending)),
    failed: ready && ((!!workspaceId&&directory.isError) || (!!orgId&&result.isError)),
    retry:()=>{if(workspaceId)void directory.refetch();if(orgId)void result.refetch()},
  }
}
