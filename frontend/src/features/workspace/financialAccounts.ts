import { useQuery } from '@tanstack/react-query'
import api from '../../lib/api'
import { createContext, useContext } from 'react'
import type { Workspace } from './directory'
import { listOrgCloudAccounts } from './collectionAccounts'

export interface FinancialAccount { id: string; name: string; provider: string; currency: string }

export const FinancialWorkspaceContext = createContext<(Workspace & { visibilityRevision?: string }) | null>(null)
export function useFinancialContext() { return useContext(FinancialWorkspaceContext) }

export function useFinancialAccounts(ws?: string, org?: string, visibilityRevision?: string) {
  return useQuery({
    queryKey: [ws ? 'ws-expense-accounts' : 'org-expense-accounts', ws ?? org, visibilityRevision],
    enabled: !!(ws || org),
    queryFn: async ({ signal }): Promise<FinancialAccount[]> => ws
      ? (await api.get<{ data: FinancialAccount[] }>(`/workspaces/${ws}/expense-accounts`, { signal })).data.data
      : listOrgCloudAccounts<FinancialAccount>(org!, signal),
  })
}

export function reportingCurrency(accounts: FinancialAccount[], accountId: string, choice: string, preferred: string) {
  const currencies = Array.from(new Set(accounts.map(a => a.currency).filter(Boolean))).sort()
  const currency = accounts.find(a => a.id === accountId)?.currency ||
    (currencies.includes(choice) ? choice : currencies.includes(preferred) ? preferred : currencies[0] || preferred)
  return { currency, currencies }
}
