import type { ModelType } from '../../lib/modelTopology'
import type { PageMeta } from '../../types'
import type { EndpointPair, RecordedGroup, RecordedOverview } from './topologyTypes'

export const dimensions = ['service', 'application', 'product', 'team', 'deployment', 'set', 'node'] as const
export type Dimension = (typeof dimensions)[number]
export const dimensionForCatalog = {
  teams: 'team',
  products: 'product',
  applications: 'application',
  services: 'service',
} as const
export function perspectiveLink(by: Dimension, subject: string) {
  return `/model-topology?${new URLSearchParams({ layer: 'perspective', by, subject })}`
}

export interface Subject {
  id: string
  name: string
  code?: string | null
}
export interface SubjectOption extends Subject {
  deployments: number
}
export interface PathStep
  extends EndpointPair, Pick<RecordedGroup, 'channel' | 'kind' | 'label' | 'source' | 'target' | 'directed'> {
  evidence?: import('./RelationEvidenceList').RelationEvidence[]
  reversed: boolean
}
export interface ReachedCI {
  id: string
  name: string
  ci_type_id: ModelType['id']
  cloud_resource_id: string | null
  depth: number
  path: PathStep[]
}
export interface DependencyReport extends RecordedOverview {
  subject: Subject
  direct: number
  total_cis: number
  items: ReachedCI[]
}
export interface DependencyResponse {
  data: DependencyReport
  meta: PageMeta
}
