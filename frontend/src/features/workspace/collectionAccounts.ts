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

/** The org tools keep local permissions but selectors must include every available page. */
export async function listOrgCloudAccounts<T>(org: string, signal?: AbortSignal): Promise<T[]> {
  const rows: T[] = []
  for (let page = 1; ; page++) {
    const { data } = await api.get<{ data: T[]; meta?: { total_pages: number } }>(
      `/orgs/${org}/cloud-accounts`, { params: { page, per_page: 200 }, signal },
    )
    rows.push(...data.data)
    if (page >= (data.meta?.total_pages ?? 1)) return rows
  }
}
