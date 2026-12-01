import { queryOptions } from '@tanstack/react-query'
import api from '../../lib/api'
import type { DependencyResponse, Dimension } from './perspective'

export function dependencyOptions({
  orgId,
  by,
  subject,
  direction,
  hops,
  type,
  distance,
  search,
  page,
  perPage,
  networkMode,
}: {
  orgId: string
  by: Dimension
  subject: string
  direction: string
  hops: string
  type: string
  distance: string
  search: string
  page: number
  perPage: number
  networkMode?: 'forwarding'
}) {
  return queryOptions({
    queryKey: ['cmdb-dependencies', orgId, by, subject, direction, hops, type, distance, search, page, perPage, networkMode],
    queryFn: async ({ signal }) =>
      (
        await api.get<DependencyResponse>(`/orgs/${orgId}/cmdb/relationship-overview/dependencies`, {
          params: {
            by,
            subject,
            direction,
            hops,
            ci_type_id: type || undefined,
            distance,
            search: search || undefined,
            page,
            per_page: perPage,
            network_mode: networkMode,
          },
          signal,
        })
      ).data,
  })
}
