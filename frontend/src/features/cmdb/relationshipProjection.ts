import { Graph, layout } from '@dagrejs/dagre'
import type { Diagram, DiagramEdge } from './topologyTypes'
export type { Diagram, DiagramEdge, DiagramNode } from './topologyTypes'

interface Point { x: number; y: number }
interface Placement extends Point { id: string }
interface Route { edge: DiagramEdge; points: Point[]; label: Point }
export interface Frame {
  nodes: Placement[]
  edges: { edge: DiagramEdge; path: string; label: Point }[]
  scale: number
  zoom: number
  cardWidth: number
  cardHeight: number
}

// Dagre reserves space for labels and routes parallel links, cycles and self-links separately.
function arrange(diagram: Diagram, vertical: boolean) {
  const cardWidth = vertical ? 130 : 148
  const cardHeight = 58
  const graph = new Graph({ multigraph: true })
  graph.setGraph({ rankdir: vertical ? 'TB' : 'LR', ranksep: vertical ? 28 : 30, nodesep: 26, edgesep: 18, marginx: 8, marginy: 8 })
  for (const n of diagram.nodes) graph.setNode(n.id, { width: cardWidth, height: cardHeight })
  for (const edge of diagram.edges) {
    const textWidth = Array.from(edge.label).reduce((px, c) => px + (c.charCodeAt(0) > 255 ? 12 : 6.5), 0)
    const countWidth = edge.count === undefined ? 0 : String(edge.count).length * 7 + 13
    graph.setEdge(edge.source, edge.target, { width: Math.max(32, Math.min(116, textWidth + 12) + countWidth), height: 21, labelpos: 'c' }, edge.id)
  }
  layout(graph)
  const { width, height } = graph.graph()
  const nodes: Placement[] = diagram.nodes.map(n => {
    const pos = graph.node(n.id)
    return { id: n.id, x: pos.x, y: pos.y }
  })
  const routes: Route[] = diagram.edges.map(edge => {
    const route = graph.edge({ v: edge.source, w: edge.target, name: edge.id })
    return { edge, points: route.points, label: { x: route.x, y: route.y } }
  })
  return { width, height, nodes, routes, cardWidth, cardHeight }
}

function curve(points: Point[]) {
  const [first, ...rest] = points
  let path = `M${first.x} ${first.y}`
  for (let i = 0; i < rest.length - 1; i++) {
    const p = rest[i], next = rest[i + 1]
    path += ` Q${p.x} ${p.y} ${(p.x + next.x) / 2} ${(p.y + next.y) / 2}`
  }
  const last = rest[rest.length - 1]
  return `${path} L${last.x} ${last.y}`
}

function port(node: Point, toward: Point, w: number, h: number): Point {
  const dx = toward.x - node.x, dy = toward.y - node.y
  const length = Math.max(Math.abs(dx) / w, Math.abs(dy) / h) || 1
  return { x: node.x + dx / length, y: node.y + dy / length }
}

export function projectRelationships(host: HTMLDivElement, diagram: Diagram, publish: (frame: Frame) => void) {
  let vertical = host.clientWidth < 620
  let plan = arrange(diagram, vertical)
  let width = 0, height = 0, fit = 1, frame = 0
  let zoomLevel = 1
  let center = { x: plan.width / 2, y: plan.height / 2 }
  let drag: { pointer: number; x: number; y: number } | undefined

  function schedule() { if (!frame) frame = requestAnimationFrame(draw) }
  function project(p: Point): Point {
    const scale = fit * zoomLevel
    return { x: (p.x - center.x) * scale + width / 2, y: (p.y - center.y) * scale + height / 2 }
  }
  function draw() {
    frame = 0
    const scale = fit * zoomLevel
    const nodes = plan.nodes.map(n => ({ id: n.id, ...project(n) }))
    const byId = new Map(nodes.map(n => [n.id, n]))
    const edges = plan.routes.map(({ edge, points, label }) => {
      const a = byId.get(edge.source)!, b = byId.get(edge.target)!
      const bends = points.slice(1, -1).map(project)
      const w = plan.cardWidth * scale / 2 + 1, h = plan.cardHeight * scale / 2 + 1
      const start = port(a, bends[0] ?? b, w, h)
      const end = port(b, bends[bends.length - 1] ?? a, w, h)
      return { edge, path: curve([start, ...bends, end]), label: project(label) }
    })
    publish({ nodes, edges, scale, zoom: Math.round(zoomLevel * 100), cardWidth: plan.cardWidth, cardHeight: plan.cardHeight })
  }
  function reset() {
    center = { x: plan.width / 2, y: plan.height / 2 }
    zoomLevel = 1
    schedule()
  }
  function resize() {
    const nextWidth = Math.max(1, host.clientWidth)
    const nextHeight = Math.max(1, host.clientHeight)
    if (nextWidth === width && nextHeight === height) return

    width = nextWidth
    height = nextHeight
    if ((width < 620) !== vertical) {
      vertical = width < 620
      plan = arrange(diagram, vertical)
      reset()
    }
    fit = Math.min(1.12, (width - Math.min(48, width * 0.08)) / Math.max(1, plan.width), (height - Math.min(38, height * 0.08)) / Math.max(1, plan.height))
    schedule()
  }
  function zoom(factor: number, pivotX = 0, pivotY = 0) {
    const nextZoom = Math.max(0.5, Math.min(Math.max(4, 2 / fit), zoomLevel * factor))
    const shift = (1 / zoomLevel - 1 / nextZoom) / fit
    center.x += pivotX * shift
    center.y += pivotY * shift
    zoomLevel = nextZoom
    schedule()
  }
  function pan(dx: number, dy: number) {
    center.x -= dx / (fit * zoomLevel)
    center.y -= dy / (fit * zoomLevel)
    schedule()
  }
  function wheel(event: WheelEvent) {
    if (!event.ctrlKey && !event.metaKey) return
    event.preventDefault()
    const rect = host.getBoundingClientRect()
    const delta = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? height : 1)
    zoom(Math.exp(-Math.max(-120, Math.min(120, delta)) * 0.0025), event.clientX - rect.left - width / 2, event.clientY - rect.top - height / 2)
  }
  function pointerDown(event: PointerEvent) {
    if (event.button !== 0 || !event.isPrimary) return
    host.setPointerCapture(event.pointerId)
    drag = { pointer: event.pointerId, x: event.clientX, y: event.clientY }
  }
  function pointerMove(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.pointer) return
    pan(event.clientX - drag.x, event.clientY - drag.y)
    drag.x = event.clientX
    drag.y = event.clientY
  }
  function endDrag(event: PointerEvent) {
    if (drag?.pointer === event.pointerId) drag = undefined
  }
  function keyboard(event: KeyboardEvent) {
    if (event.altKey || event.ctrlKey || event.metaKey) return
    switch (event.key) {
      case 'Home': reset(); break
      case 'ArrowLeft': pan(45, 0); break
      case 'ArrowRight': pan(-45, 0); break
      case 'ArrowUp': pan(0, 45); break
      case 'ArrowDown': pan(0, -45); break
      default: return
    }
    event.preventDefault()
  }
  const observer = new ResizeObserver(resize)
  observer.observe(host)
  host.addEventListener('keydown', keyboard)
  host.addEventListener('wheel', wheel, { passive: false })
  host.addEventListener('pointerdown', pointerDown)
  host.addEventListener('pointermove', pointerMove)
  host.addEventListener('lostpointercapture', endDrag)
  resize()
  return {
    reset,
    zoom: (inward: boolean) => zoom(inward ? 1.25 : 0.8),
    reveal(id: string, link: boolean) {
      const anchor = link ? plan.routes.find(r => r.edge.id === id)?.label : plan.nodes.find(n => n.id === id)
      if (!anchor) return
      const screen = project(anchor)
      const margin = link ? 18 : plan.cardWidth * fit * zoomLevel / 2
      if (screen.x >= margin && screen.x <= width - margin && screen.y >= 24 && screen.y <= height - 24) return
      center = { x: anchor.x, y: anchor.y }
      schedule()
    },
    dispose() {
      host.removeEventListener('keydown', keyboard)
      host.removeEventListener('wheel', wheel)
      host.removeEventListener('pointerdown', pointerDown)
      host.removeEventListener('pointermove', pointerMove)
      host.removeEventListener('lostpointercapture', endDrag)
      observer.disconnect()
      cancelAnimationFrame(frame)
    },
  }
}
