export type CatalogLevel = 'teams' | 'products' | 'applications' | 'services'

export interface CatalogEntry {
  id: string
  name: string
  code?: string | null
  team_id?: string | null
  product_id?: string | null
  application_id?: string | null
  enum_values?: Record<string, string>
  service_class?: string
  default_contact_id?: string | null
  system_name?: string | null
}

export interface Deployment {
  id: string
  name: string
  display_name?: string
  description?: string
  catalog_service_id: string | null
  is_default: boolean
  ci_count: number
}

export type Boundary = 'team_product' | 'product_application' | 'application_service'
export interface Hierarchy {
  version: number
  levels: { id:string; name:string; boundary:Boundary }[]
  nodes: { id:string; name:string; level_id:string; anchor_id:string; parent_id:string|null }[]
  placements: {node_id:string; child_id:string}[]
}
export interface CatalogData {
  hierarchy?: Hierarchy
  teams: CatalogEntry[]
  products?: CatalogEntry[]
  applications?: CatalogEntry[]
  services: CatalogEntry[]
  deployments: Deployment[]
  can_manage_grants?: boolean
  can_edit_catalog: boolean
  can_edit_deployments: boolean
}

export type Editor =
  | { kind: 'entry'; level: CatalogLevel; value?: CatalogEntry; parentId?: string }
  | { kind: 'bind'; service: CatalogEntry }
  | { kind: 'map'; deployment: Deployment }
  | { kind: 'delete'; resource: CatalogLevel; value: CatalogEntry }

export const catalogLabels = {
  teams: { new: 'catalog.newTeam', edit: 'catalog.editTeam' },
  products: { new: 'catalog.newProduct', edit: 'catalog.editProduct' },
  applications: { new: 'catalog.newApplication', edit: 'catalog.editApplication' },
  services: { new: 'services.newService', edit: 'services.editService' },
} as const

export function catalogLabel(entry: CatalogEntry) {
  return entry.code && entry.code !== entry.name ? `${entry.code} · ${entry.name}` : entry.name
}
