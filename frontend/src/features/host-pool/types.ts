export interface Named {
  id: string
  name: string
}
export interface Deploy extends Named {
  business_id: string
  template_id: string | null
}
export type Stage = 'public' | 'idle' | 'deployed' | 'legacy'
export interface Target {
  stage: Stage
  directory_id?: string | null
  business_id?: string | null
  deployment_id?: string | null
  name?: string
}
export interface Host extends Named, Omit<Target, 'name'> {
  ci_type_id: string
  cloud_resource_id: string | null
  version: number
}
export interface Rule {
  id: string
  ci_type_id: string
  deployment_id: string | null
  template_id: string | null
  attributes: Record<string, unknown>
  revision: number
}
export interface Inventory {
  writable: boolean
  items: Host[]
  businesses: Named[]
  deployments: Deploy[]
  directories: Named[]
  templates: Named[]
  host_types: Named[]
  rules: Rule[]
  stages: Partial<Record<Stage, number>>
}
export interface Conflict {
  code: string
  field?: string
  detail?: string
}
export interface PreviewItem {
  ci_id: string
  name?: string
  before?: Target
  target?: Target
  changes: {
    field: string
    before: unknown
    after: unknown
    sources: {
      rule_id: string
      revision?: number
      template_id?: string | null
      deployment_id?: string | null
      value: unknown
    }[]
  }[]
  conflicts: Conflict[]
  retained_bindings?: { deployment_id: string; name: string; role: string | null }[]
  adds_binding?: boolean
  removes_binding?: boolean
}
export interface Preview {
  operation_id: string
  items: PreviewItem[]
}
export const choices = (rows: Named[]) => rows.map((x) => ({ value: x.id, label: x.name }))

export function qualifiedDeployments(data: Inventory): Deploy[] {
  const businesses = new Map(data.businesses.map((b) => [b.id, b.name]))
  return data.deployments.map((deployment) => {
    const business = businesses.get(deployment.business_id)
    return { ...deployment, name: business ? `${business} · ${deployment.name}` : deployment.name }
  })
}
