import { useEffect, useState } from 'react'
import { queryOptions, useQuery } from '@tanstack/react-query'
import { isAxiosError } from 'axios'
import api from '../../lib/api'
import { queryClient } from '../../lib/queryClient'

interface Visibility {
  data: string
  meta?: { can_manage: boolean; access_revision?: string; restricted?: boolean }
}
export function visibilityOptions(org?: string) {
  return queryOptions({
    queryKey: ['cmdb-visibility', org],
    enabled: !!org,
    staleTime: 15_000,
    retry: false,
    queryFn: async ({ signal }) => (await api.get<Visibility>('/orgs/' + org + '/cmdb/visibility', { signal })).data,
  })
}
export function useCanManageCmdb(org?: string) {
  const query = useQuery(visibilityOptions(org))
  return query.isSuccess && query.data?.meta?.can_manage === true
}

// A role or business scope may be changed in another session while this tab is open.
export function useVisibilityRevision(org?: string) {
  const [generation, setGeneration] = useState(0)
  useEffect(() => {
    if (!org) return
    const abort = new AbortController()
    let previous: Visibility | undefined
    let busy = false
    function receive(next: Visibility) {
      if (abort.signal.aborted || previous?.data === next.data) return
      if (previous) {
        const catalogOnly = next.meta?.restricted === false && next.meta.access_revision
          && previous.meta?.access_revision === next.meta.access_revision
        const protectedData = { predicate: (q: { queryKey: readonly unknown[] }) => q.queryKey[0] !== 'cmdb-visibility' }
        if (catalogOnly) {
          // An editor must keep their draft to review an optimistic-concurrency conflict.
          void queryClient.invalidateQueries(protectedData)
        } else {
          void queryClient.resetQueries(protectedData)
          setGeneration((value) => value + 1)
        }
      }
      previous = next
    }
    async function check() {
      if (busy || document.hidden) return
      busy = true
      try {
        const data = await queryClient.fetchQuery({ ...visibilityOptions(org), staleTime: 0 })
        if (typeof data?.data === 'string') receive(data)
      } catch (error) {
        if (isAxiosError(error) && [401, 403].includes(error.response?.status ?? 0)) receive({ data: 'denied' })
      } finally {
        busy = false
      }
    }
    void check()
    const timer = window.setInterval(check, 15000)
    window.addEventListener('focus', check)
    document.addEventListener('visibilitychange', check)
    return () => {
      abort.abort()
      clearInterval(timer)
      window.removeEventListener('focus', check)
      document.removeEventListener('visibilitychange', check)
    }
  }, [org])
  return generation
}
