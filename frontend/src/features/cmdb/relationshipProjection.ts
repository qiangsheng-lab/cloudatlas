import { Graph, layout } from '@dagrejs/dagre'
import { MOUSE, OrthographicCamera, TOUCH, Vector3 } from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
import type { Diagram, DiagramEdge } from './topologyTypes'
export type { Diagram, DiagramEdge, DiagramNode } from './topologyTypes'

interface Point { x: number; y: number }
interface Placement extends Point { id: string; z: number }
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
    return { id: n.id, x: pos.x, y: pos.y, z: Math.min(120, 12 * (pos.rank ?? 0)) }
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

export function projectRelationships(host: HTMLDivElement, diagram: Diagram, spatial: boolean, publish: (frame: Frame) => void) {
  const camera = new OrthographicCamera(-1, 1, 1, -1, 0.1, 100000)
  camera.position.set(0, 0, 16000)
  const controls = new OrbitControls(camera, host)
  controls.enableRotate = spatial
  controls.screenSpacePanning = true
  controls.mouseButtons.LEFT = spatial ? MOUSE.ROTATE : MOUSE.PAN
  controls.touches.ONE = spatial ? TOUCH.ROTATE : TOUCH.PAN
  controls.enableDamping = false
  const motion = window.matchMedia('(prefers-reduced-motion: reduce)')
  let plan = arrange(diagram, host.clientWidth < 620)
  let vertical = host.clientWidth < 620
  let width = 1, height = 1, fit = 1, frame = 0
  const point = new Vector3()

  function schedule() { if (!frame) frame = requestAnimationFrame(draw) }
  function project(x: number, y: number, z: number): Point {
    point.set(x - plan.width / 2, plan.height / 2 - y, spatial ? z : 0).project(camera)
    return { x: (1 + point.x) * width / 2, y: (1 - point.y) * height / 2 }
  }
  function draw() {
    controls.enableDamping = spatial && !motion.matches
    const changed = controls.update()
    camera.updateMatrixWorld()
    const scale = camera.zoom
    const nodes = plan.nodes.map(n => ({ ...n, ...project(n.x, n.y, n.z) }))
    const byId = new Map(nodes.map(n => [n.id, n]))
    const edges = plan.routes.map(({ edge, points, label }) => {
      const a = byId.get(edge.source)!, b = byId.get(edge.target)!
      const bends = points.slice(1, -1).map((p, i) => project(p.x, p.y, a.z + (b.z - a.z) * (i + 1) / (points.length - 1)))
      const w = plan.cardWidth * scale / 2 + 1, h = plan.cardHeight * scale / 2 + 1
      const start = port(a, bends[0] ?? b, w, h)
      const end = port(b, bends[bends.length - 1] ?? a, w, h)
      return { edge, path: curve([start, ...bends, end]), label: project(label.x, label.y, (a.z + b.z) / 2) }
    })
    publish({ nodes, edges, scale, zoom: Math.round(scale / fit * 100), cardWidth: plan.cardWidth, cardHeight: plan.cardHeight })
    frame = 0
    if (changed && controls.enableDamping) schedule()
  }
  function reset(readable = false) {
    controls.target.set(0, 0, 0)
    camera.position.set(spatial ? 3400 : 0, spatial ? 3300 : 0, 16000)
    camera.zoom = fit
    if (readable && spatial && vertical && diagram.layout === 'global' && fit < 0.75) {
      const degrees = new Map<string, number>()
      for (const e of diagram.edges) {
        degrees.set(e.source, (degrees.get(e.source) ?? 0) + 1)
        degrees.set(e.target, (degrees.get(e.target) ?? 0) + 1)
      }
      const hub = plan.nodes.reduce((best, n) => (degrees.get(n.id) ?? 0) > (degrees.get(best.id) ?? 0) ? n : best)
      controls.target.set(hub.x - plan.width / 2, plan.height / 2 - hub.y, hub.z)
      camera.position.add(controls.target)
      camera.zoom = 0.85
    }
    camera.updateProjectionMatrix()
    controls.update()
    schedule()
  }
  function resize() {
    width = Math.max(1, host.clientWidth)
    height = Math.max(1, host.clientHeight)
    if ((width < 620) !== vertical) { vertical = width < 620; plan = arrange(diagram, vertical) }
    camera.left = -width / 2; camera.right = width / 2; camera.top = height / 2; camera.bottom = -height / 2
    fit = Math.min(1.12, (width - Math.min(48, width * 0.08)) / Math.max(1, plan.width), (height - Math.min(38, height * 0.08)) / Math.max(1, plan.height))
    controls.minZoom = fit * 0.5
    controls.maxZoom = Math.max(3, fit * 4)
    reset(true)
  }
  function keyboard(event: KeyboardEvent) {
    if (event.altKey || event.ctrlKey || event.metaKey) return
    const delta = 45 / camera.zoom
    if (event.key === 'Home') reset()
    else if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(event.key)) return
    else if (spatial) {
      if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') controls.rotateLeft(event.key === 'ArrowLeft' ? 0.18 : -0.18)
      else controls.rotateUp(event.key === 'ArrowUp' ? 0.18 : -0.18)
    } else {
      const x = event.key === 'ArrowRight' ? delta : event.key === 'ArrowLeft' ? -delta : 0
      const y = event.key === 'ArrowUp' ? delta : event.key === 'ArrowDown' ? -delta : 0
      controls.target.x += x; camera.position.x += x
      controls.target.y += y; camera.position.y += y
      controls.update(); schedule()
    }
    event.preventDefault()
  }
  const observer = new ResizeObserver(resize)
  observer.observe(host)
  controls.addEventListener('change', schedule)
  host.addEventListener('keydown', keyboard)
  resize()
  return {
    reset,
    zoom: (inward: boolean) => inward ? controls.dollyIn(0.80) : controls.dollyOut(0.80),
    reveal(id: string, link: boolean) {
      const anchor = link ? plan.routes.find(r => r.edge.id === id)?.label : plan.nodes.find(n => n.id === id)
      if (!anchor) return
      const z = spatial && 'z' in anchor ? Number(anchor.z) : 0
      const screen = project(anchor.x, anchor.y, z)
      const margin = link ? 18 : plan.cardWidth * camera.zoom / 2
      if (screen.x >= margin && screen.x <= width - margin && screen.y >= 24 && screen.y <= height - 24) return
      const delta = new Vector3(anchor.x - plan.width / 2, plan.height / 2 - anchor.y, z).sub(controls.target)
      controls.target.add(delta)
      camera.position.add(delta)
      controls.update()
      schedule()
    },
    dispose() {
      controls.removeEventListener('change', schedule)
      host.removeEventListener('keydown', keyboard)
      observer.disconnect()
      controls.dispose()
      cancelAnimationFrame(frame)
    },
  }
}
