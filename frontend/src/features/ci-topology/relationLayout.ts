import type { RelationEdge, RelationNode } from './graph'

interface Cell { q: number; r: number; depth: number }

const steps = [[1, 0], [0, 1], [-1, 1], [-1, 0], [0, -1], [1, -1]]
const turn = Math.PI * 2

export function worldPoint({ q, r, depth }: Cell) {
  return { x: (q + r / 2) * 210, y: r * 146, z: depth * 34 + r * 12 }
}

function ring(center: Cell, radius: number) {
  let q = center.q + radius
  let r = center.r
  const cells: Cell[] = []
  for (let side = 0; side < 6; side++) {
    const [dq, dr] = steps[(side + 2) % 6]
    for (let i = 0; i < radius; i++) {
      cells.push({ q, r, depth: center.depth + 1 })
      q += dq
      r += dr
    }
  }
  return cells
}

// Keep occupied cells for the life of the focus CI, including temporarily filtered nodes.
export class RelationLayout {
  readonly cells = new Map<string, Cell>()
  private occupied = new Set<string>()

  constructor(readonly rootId: string) {
    this.assign(rootId, { q: 0, r: 0, depth: 0 })
  }

  private assign(id: string, cell: Cell) {
    this.cells.set(id, cell)
    this.occupied.add(`${cell.q}/${cell.r}`)
  }

  private place(center: Cell, neighbors: string[]) {
    const origin = worldPoint(center)
    const preferred = center.depth === 0 ? 0 : Math.atan2(-origin.y, -origin.x)
    let next = 0
    for (let radius = 1; next < neighbors.length; radius++) {
      const free = ring(center, radius).filter(c => !this.occupied.has(`${c.q}/${c.r}`))
      // Prefer vacant slots toward the focus so a newly expanded branch stays
      // in view. Spread the rest evenly without moving its existing neighbors.
      const angles = free.map(c => {
        const p = worldPoint(c)
        return (Math.atan2(p.y - origin.y, p.x - origin.x) - preferred + turn) % turn
      })
      const start = angles.reduce((best, a, i) => Math.min(a, turn - a) < Math.min(angles[best], turn - angles[best]) ? i : best, 0)
      const count = Math.min(free.length, neighbors.length - next)
      for (let i = 0; i < count; i++) {
        const slot = (start + Math.floor(i * free.length / count)) % free.length
        this.assign(neighbors[next++], free[slot])
      }
    }
  }

  extend(nodes: RelationNode[], edges: RelationEdge[]) {
    const visible = new Set(nodes.map(n => n.id))
    const adjacent = new Map<string, { id: string; kind: string }[]>()
    const add = (id: string, neighbor: string, kind: string) => {
      if (!visible.has(id) || !visible.has(neighbor)) return
      const links = adjacent.get(id) ?? []
      links.push({ id: neighbor, kind })
      adjacent.set(id, links)
    }
    for (const edge of edges) {
      add(edge.source, edge.target, edge.kindId)
      add(edge.target, edge.source, edge.kindId)
    }
    const queue = [this.rootId]
    const queued = new Set(queue)
    // A filter can disconnect a known branch from the root.
    for (const id of visible) {
      if (this.cells.has(id) && !queued.has(id)) { queue.push(id); queued.add(id) }
    }
    for (const id of queue) {
      const links = (adjacent.get(id) ?? []).sort((a, b) => a.kind.localeCompare(b.kind) || a.id.localeCompare(b.id))
      const fresh: string[] = []
      for (const { id: neighbor } of links) {
        if (queued.has(neighbor)) continue
        queued.add(neighbor)
        queue.push(neighbor)
        fresh.push(neighbor)
      }
      this.place(this.cells.get(id)!, fresh)
    }
    this.place(this.cells.get(this.rootId)!, [...visible].filter(id => !this.cells.has(id)).sort())
  }
}
