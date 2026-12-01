import { createContext, useContext, useMemo } from 'react'
import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import type { Organization } from '../types'

export interface WorkspaceIdentity {
  id: string
  name: string
}
interface OrgState {
  workspaceId: string | null
  directories: WorkspaceIdentity[]
  organizations: Organization[]
  currentOrg: Organization | null
  membershipsReady: boolean
  selectWorkspace: (id: string) => void
  setMemberships: (orgs: Organization[], directories: WorkspaceIdentity[]) => void
  setCurrentOrg: (org: Organization) => void
  setOrganizations: (orgs: Organization[]) => void
  clearOrg: () => void
}

export const workspaceKey = (org: Organization) => org.workspace?.id || org.id
export function workspaceChoices(orgs: Organization[], directories: WorkspaceIdentity[]) {
  const byId = new Map<string, WorkspaceIdentity>()
  for (const org of orgs) byId.set(workspaceKey(org), org.workspace || { id: org.id, name: org.name })
  for (const dir of directories) byId.set(dir.id, dir)
  return Array.from(byId.values())
}
function select(id: string | null, orgs: Organization[], directories: WorkspaceIdentity[]) {
  const choices = workspaceChoices(orgs, directories)
  const workspaceId = choices.find((w) => w.id === id)?.id ?? choices[0]?.id ?? null
  const members = orgs.filter((o) => workspaceKey(o) === workspaceId)
  // An operation can use its only authorized organization implicitly. When there
  // are several, the operation's URL selects the target for that page only.
  return { workspaceId, currentOrg: members.length === 1 ? members[0] : null }
}
const empty = { workspaceId: null, directories: [], organizations: [], currentOrg: null, membershipsReady: false }
const useMemberships = create<OrgState>()(
  persist(
    (set) => ({
      ...empty,
      selectWorkspace: (id) =>
        set((s) => {
          if (!workspaceChoices(s.organizations, s.directories).some((w) => w.id === id)) return s
          return select(id, s.organizations, s.directories)
        }),
      setMemberships: (organizations, directories) =>
        set((s) => ({
          organizations,
          directories,
          membershipsReady: true,
          ...select(s.workspaceId || (s.currentOrg && workspaceKey(s.currentOrg)), organizations, directories),
        })),
      setCurrentOrg: (org) =>
        set((s) => {
          if (!s.organizations.some((o) => o.id === org.id)) {
            return s.membershipsReady ? s : { workspaceId: workspaceKey(org), currentOrg: org }
          }
          const organizations = s.organizations.map((o) => (o.id === org.id ? org : o))
          return { organizations, ...select(workspaceKey(org), organizations, s.directories) }
        }),
      setOrganizations: (organizations) =>
        set((s) => ({
          organizations,
          ...select(s.workspaceId || (s.currentOrg && workspaceKey(s.currentOrg)), organizations, s.directories),
        })),
      clearOrg: () => set(empty),
    }),
    {
      name: 'cloudatlas-org',
      version: 1,
      partialize: (state) => ({ workspaceId: state.workspaceId }),
      migrate: (old: unknown) => {
        const saved = old as { currentOrg?: Organization; workspaceId?: string } | null
        return { workspaceId: saved?.workspaceId || (saved?.currentOrg ? workspaceKey(saved.currentOrg) : null) }
      },
    },
  ),
)

export const OperationOrganization = createContext<Organization | null | undefined>(undefined)
function useOrganizationState(): OrgState
function useOrganizationState<T>(pick: (state: OrgState) => T): T
function useOrganizationState<T>(pick?: (state: OrgState) => T) {
  const store = useMemberships()
  const operation = useContext(OperationOrganization)
  const state = useMemo(
    () =>
      operation === undefined || operation === store.currentOrg ? store : { ...store, currentOrg: operation },
    [store, operation],
  )
  return pick ? pick(state) : state
}
export const useOrgStore = Object.assign(useOrganizationState, useMemberships)
