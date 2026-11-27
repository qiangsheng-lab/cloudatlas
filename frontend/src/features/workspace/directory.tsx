import { useEffect, useRef } from 'react'
import { queryOptions, useQuery, useQueryClient } from '@tanstack/react-query'
import { useOrgStore } from '../../store/orgStore'
import api from '../../lib/api'

export interface Workspace {
  id: string
  name: string
}
export const availableWorkspaces = queryOptions({
  queryKey: ['available-workspaces'],
  queryFn: async ({ signal }) => (await api.get<{ data: Workspace[] }>('/workspaces', { signal })).data.data,
})
export function useDirectoryWorkspace() {
  const { currentOrg: org, workspaceId, directories, membershipsReady } = useOrgStore()
  const query = useQuery({...availableWorkspaces,enabled:!membershipsReady})
  const all = membershipsReady ? directories : query.data || directories
  const workspace =
    all.find((w) => w.id === workspaceId) ||
    (org?.workspace && (!workspaceId || org.workspace.id === workspaceId) ? org.workspace : undefined) ||
    (!workspaceId && !org ? all[0] : undefined)
  return { workspace, query, org }
}
export function useWorkspaceRevision(w?: string) {
  const client = useQueryClient(),
    prev = useRef<{ w: string; rev: string }>()
  const data = useQuery({
    queryKey: ['ws-visibility', w],
    enabled: !!w,
    retry: false,
    staleTime: 0,
    refetchInterval: 10000,
    refetchOnWindowFocus: 'always',
    queryFn: async ({ signal }) =>
      (
        await api.get<{ data: { revision: string; access_admin: boolean } }>('/workspaces/' + w + '/visibility', {
          signal,
        })
      ).data.data,
  })
  const revision = data.isError ? 'denied' : data.data?.revision
  useEffect(() => {
    if (!w || !revision) return
    if (prev.current?.w === w && prev.current.rev !== revision) {
      void client.resetQueries({
        predicate: (q) =>
          q.queryKey[1] === w && String(q.queryKey[0]).startsWith('ws-') && q.queryKey[0] !== 'ws-visibility',
      })
    }
    prev.current = { w, rev: revision }
  }, [w, revision, client])
  return data
}
