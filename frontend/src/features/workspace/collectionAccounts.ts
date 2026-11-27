import { useQuery } from '@tanstack/react-query'
import api from '../../lib/api'
export interface CollectionAccount {
  id: string
  name: string
  provider: string
  is_active: boolean
  legacy_org_id?: string | null
  can_manage: boolean
}
export function supportsBilling(provider: string) {
  return ['alibaba', 'aliyun', 'aws'].includes(provider)
}
export function useWorkspaceAccounts(ws: string | undefined, enabled = true) {
  return useQuery({
    queryKey: ['ws-sources', ws],
    enabled: !!ws && enabled,
    queryFn: async ({ signal }) => {
      const accounts: CollectionAccount[] = []
      let page = 1
      while (true) {
        const response = await api.get<{ data: CollectionAccount[]; meta: { total_pages: number } }>(
          `/workspaces/${ws}/cloud-accounts`,
          { params: { page, per_page: 200 }, signal },
        )
        accounts.push(...response.data.data)
        if (page >= response.data.meta.total_pages) return accounts
        page++
      }
    },
  })
}
