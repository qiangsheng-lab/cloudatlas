import { useQuery } from '@tanstack/react-query'
import api from '../../lib/api'
import type { ShowbackReport } from '../../types'

export interface SettlementVersion {
  version: number
  closed_at: string
  closed_by: string
  reopened_at: string | null
  reopen_reason: string | null
}

export interface Settlement {
  status: 'open' | 'closed'
  version: number | null
  latest_version: number
  versions: SettlementVersion[]
}

export interface Adjustment {
  id: string
  posting_date: string
  amount: number | string
  currency: string
  cost_center_id: string | null
  cost_center_name?: string
  reason: string
  reference: string
  related_month: string | null
  created_at?: string
  created_by?: string
}

export interface LedgerReport extends ShowbackReport {
  start_date?: string
  end_date?: string
  can_manage?: boolean
  adjustment_total?: number
  adjustments?: Adjustment[]
  rule_version?: string
  assignment_revisions?: Assignment[]
  settlement?: Settlement
}

interface Choice {
  id: string
  name: string
}

export interface Assignment {
  id: string
  service_id: string
  cost_center_id: string | null
  effective_from: string
  revision: number
  service_name?: string
  cost_center_name?: string | null
  source: string
}

interface RuleDirectory {
  assignments: Assignment[]
  services: Choice[]
  cost_centers: Choice[]
}

export function useAssignments(orgId: string | undefined, enabled = true) {
  return useQuery({
    queryKey: ['showback-assignments', orgId],
    enabled: !!orgId && enabled,
    queryFn: async ({ signal }) => {
      const response = await api.get<{ data: RuleDirectory }>(`/orgs/${orgId}/showback/assignments`, { signal })
      return response.data.data
    },
  })
}
