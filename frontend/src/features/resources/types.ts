export interface Owner {
  service_id: string
  service_name: string
  system_name: string | null
  team_name: string | null
  deployment_id: string
  deployment_name: string
  is_default: boolean
}
export interface NameTeam {
  team_id: string
  team_name: string
  token: string
  catalog_kind: 'product' | 'application' | 'service' | 'team'
  catalog_name: string
}
export interface ReviewedProject {
  product_id: string
  product_name: string
  application_id: string | null
  application_name: string | null
  team_id: string | null
  team_name: string | null
  team_source: 'review' | 'catalog' | 'pending'
  database_names?: string[]
}

export interface ResourceAttribution {
  project_uses?: ReviewedProject[]
  owners?: Owner[]
  name_teams?: NameTeam[]
  attributed_cost?: {
    currency: string
    total: number | null
    recent: number | null
    latest: string | null
    bill_days: number
    method: 'bucket' | 'native_id'
    history: { date: string; cost: number }[]
  }
}
