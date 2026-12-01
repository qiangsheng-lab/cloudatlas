import type { CatalogData } from './types'
import type { Dimension } from '../cmdb/perspective'

export interface BusinessNode {
  key: string
  by: Dimension | 'root' | 'folder'
  id: string
  name: string
  code?: string | null
  parent?: BusinessNode
  children: BusinessNode[]
}

export function buildBusinessTree(data: CatalogData, names: { root: string; noApp: string; unmapped: string }) {
  const nodes = new Map<string, BusinessNode>()
  const root: BusinessNode = { key: 'root', id: '', name: names.root, by: 'root', children: [] }
  nodes.set(root.key, root)
  function put(
    by: BusinessNode['by'],
    id: string,
    name: string,
    parent: BusinessNode = root,
    code?: string | null,
  ) {
    const key = by + '/' + id
    const node: BusinessNode = { key, by, id, name, code, parent, children: [] }
    parent.children.push(node)
    nodes.set(key, node)
    return node
  }
  function folder(parent: BusinessNode, label: string, slug: string) {
    const id = parent.key + '/' + slug
    return nodes.get('folder/' + id) || put('folder', id, label, parent)
  }
  for (const team of data.teams) put('team', team.id, team.name)
  for (const p of data.products ?? []) put('product', p.id, p.name, nodes.get('team/' + p.team_id), p.code)
  for (const app of data.applications ?? [])
    put('application', app.id, app.name, nodes.get('product/' + app.product_id), app.code)
  for (const service of data.services) {
    const parent =
      nodes.get('application/' + service.application_id) ||
      folder(nodes.get('team/' + service.team_id) || root, names.noApp, 'no-app')
    put('service', service.id, service.name, parent, service.code || service.system_name)
  }
  for (const d of data.deployments) {
    const parent = nodes.get('service/' + d.catalog_service_id) || folder(root, names.unmapped, 'unmapped')
    put('deployment', d.id, d.display_name || d.name, parent, d.name)
  }
  if (data.hierarchy) {
    for (const level of data.hierarchy.levels) {
      const [parentType] = level.boundary.split('_')
      for (const n of data.hierarchy.nodes.filter((n) => n.level_id === level.id)) {
        const parent = nodes.get(n.parent_id ? 'node/' + n.parent_id : parentType + '/' + n.anchor_id)
        if (parent) put('node', n.id, n.name, parent, level.name)
      }
    }
    const groups = new Map(data.hierarchy.nodes.map((n) => [n.id, n]))
    const levels = new Map(data.hierarchy.levels.map((l) => [l.id, l]))
    for (const placement of data.hierarchy.placements) {
      const group = groups.get(placement.node_id),
        parent = nodes.get('node/' + placement.node_id)
      if (!group || !parent) continue
      const childType = levels.get(group.level_id)?.boundary.split('_')[1]
      const child = nodes.get(childType + '/' + placement.child_id)
      if (!child?.parent || child.parent.id !== group.anchor_id) continue
      child.parent.children = child.parent.children.filter((n) => n !== child)
      child.parent = parent
      parent.children.push(child)
    }
  }
  return { root, nodes }
}

export function ancestors(node: BusinessNode) {
  const path = []
  for (let current: BusinessNode | undefined = node; current; current = current.parent) path.unshift(current)
  return path
}
