import { expect, it } from 'vitest'
import type { RelationEdge, RelationNode } from './graph'
import { RelationLayout, worldPoint } from './relationLayout'

const node = (id: string): RelationNode => ({ id, name: id, lifecycle_state: 'active' })
const edge = (id: string, source: string, target: string, kindId = 'contains'): RelationEdge => ({
  id, source, target, kindId, kindKey: kindId, kindBuiltin: true, label: kindId, directed: true, origin: 'discovery',
})

it('keeps the focus and known neighbors fixed when expanding a cycle and toggling a filter', () => {
  const layout = new RelationLayout('pod')
  const first = ['pod', 'worker', 'workload'].map(node)
  const links = [edge('run', 'pod', 'worker', 'run_on'), edge('owner', 'workload', 'pod')]
  layout.extend(first, links)
  expect(worldPoint(layout.cells.get('pod')!)).toEqual({ x: 0, y: 0, z: 0 })
  const placed = new Map(layout.cells)
  const all = [...first, node('sibling')]
  const expanded = [...links, edge('run2', 'sibling', 'worker', 'run_on'), edge('owner2', 'workload', 'sibling'), edge('mirror', 'pod', 'worker', 'custom')]
  layout.extend(all, expanded)
  for (const [id, cell] of placed) expect(layout.cells.get(id)).toBe(cell)
  const sibling = layout.cells.get('sibling')!
  expect(layout.cells.size).toBe(4)
  layout.extend(first, links.slice(0, 1))
  layout.extend(all, expanded)
  expect(layout.cells.get('sibling')).toBe(sibling)
})

it('uses distinct slots for a high-degree focus across multiple pages in stable relationship order', () => {
  const leaves = Array.from({ length: 100 }, (_, n) => node(`child-${n}`))
  const links = leaves.map(n => edge(n.id, 'root', n.id))
  const layout = new RelationLayout('root')
  const repeat = new RelationLayout('root')
  for (let i = 20; i <= 100; i += 20) {
    layout.extend([node('root'), ...leaves.slice(0, i)], links.slice(0, i))
    repeat.extend([node('root'), ...leaves.slice(0, i).reverse()], links.slice(0, i).reverse())
  }
  expect(repeat.cells).toEqual(layout.cells)
  expect(new Set([...layout.cells.values()].map(({ q, r }) => `${q}/${r}`)).size).toBe(101)
})
