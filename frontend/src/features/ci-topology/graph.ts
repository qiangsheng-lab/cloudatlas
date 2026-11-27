import type { RelationEvidence } from '../cmdb/RelationEvidenceList'

/** CI summary shared by the root detail request and the endpoints of a recorded association. */
export interface RelationNode {
  id: string
  name: string
  display_name?: string | null
  ci_type_id?: string | null
  ci_type_key?: string | null
  ci_type_name?: string | null
  lifecycle_state: string
  cloud_region?: string | null
}

/** Fields consumed from GET /orgs/{org}/cis/{ci}/associations. */
export interface AssociationRecord {
  id: string
  association_kind_id: string
  association_kind_key: string
  association_kind_name: string
  association_kind_builtin: boolean
  is_directional: boolean
  source: string
  evidence?: RelationEvidence[]
  src_ci: RelationNode
  dst_ci: RelationNode
}

export interface RelationEdge {
  id: string
  source: string
  target: string
  kindId: string
  kindKey: string
  kindBuiltin: boolean
  label: string
  directed: boolean
  origin: string
  evidence?: RelationEvidence[]
}

export type GraphSelection = { type: 'node' | 'edge'; id: string }

export function mergeNeighborhoods(root: RelationNode, pages: ReadonlyArray<ReadonlyArray<AssociationRecord>>) {
  const nodes = new Map([[root.id, root]])
  const edges = new Map<string, RelationEdge>()
  for (const rows of pages) {
    for (const row of rows) {
      // Expanding either endpoint can return the same recording. Other kinds between this pair stay distinct.
      if (edges.has(row.id)) continue
      nodes.set(row.src_ci.id, row.src_ci)
      nodes.set(row.dst_ci.id, row.dst_ci)
      edges.set(row.id, {
        id: row.id,
        source: row.src_ci.id,
        target: row.dst_ci.id,
        kindId: row.association_kind_id,
        kindKey: row.association_kind_key,
        kindBuiltin: row.association_kind_builtin,
        label: row.association_kind_name,
        directed: row.is_directional,
        origin: row.source,
        evidence: row.evidence,
      })
    }
  }
  return { nodes: [...nodes.values()], edges: [...edges.values()] }
}
