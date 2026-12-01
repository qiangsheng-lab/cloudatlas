import {
  BufferGeometry, Color, ConeGeometry, CubicBezierCurve3, Float32BufferAttribute, InstancedMesh, LineBasicMaterial,
  LineSegments, MeshBasicMaterial, Object3D, OrthographicCamera, QuadraticBezierCurve3,
  Raycaster, Scene, SRGBColorSpace, Vector2, Vector3, WebGLRenderer,
} from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
import type { GraphSelection, RelationEdge, RelationNode } from './graph'
import { RelationLayout, worldPoint } from './relationLayout'

type Anchor = { point: Vector3; element: HTMLElement; kind: 'node' | 'edge'; width: number; x: number; y: number }
const samples = 20

function makeCurves(points: Map<string, Vector3>, edges: RelationEdge[]) {
  const pairs = new Map<string, RelationEdge[]>()
  for (const edge of edges) {
    const key = JSON.stringify([edge.source, edge.target].sort())
    const pair = pairs.get(key) ?? []
    pair.push(edge)
    pairs.set(key, pair)
  }
  return [...pairs.values()].flatMap(pair => pair.sort((a, b) => a.id.localeCompare(b.id)).map((edge, i) => {
    const a = points.get(edge.source)!
    const b = points.get(edge.target)!
    if (edge.source === edge.target) {
      const bend = 66 + i * 52
      return { edge, curve: new CubicBezierCurve3(a, a.clone().add(new Vector3(-bend, bend * 2, 16)),
        a.clone().add(new Vector3(bend, bend * 2, 16)), b) }
    }
    // A canonical normal separates parallel and opposite-direction relationships.
    const normal = new Vector3(a.y - b.y, b.x - a.x, 0).normalize()
    const lane = (i - (pair.length - 1) / 2) * (edge.source < edge.target ? 1 : -1)
    const middle = a.clone().lerp(b, 0.5).addScaledVector(normal, lane * 84)
    return { edge, curve: new QuadraticBezierCurve3(a, middle, b) }
  }))
}

export function createRelationScene(viewport: HTMLDivElement, labels: HTMLDivElement, rootId: string,
  onSelect: (value: GraphSelection) => void, onLost: () => void) {
  const canvas = document.createElement('canvas')
  const context = canvas.getContext('webgl2', { alpha: true, antialias: true })
  if (!context) throw new Error('WebGL 2 unavailable')
  const renderer = new WebGLRenderer({ canvas, context, alpha: true, antialias: true })
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2))
  canvas.setAttribute('aria-hidden', 'true')
  viewport.prepend(canvas)
  const scene = new Scene()
  const camera = new OrthographicCamera(-1, 1, 1, -1, 0.1, 100000)
  const controls = new OrbitControls(camera, canvas)
  controls.enableDamping = false
  controls.screenSpacePanning = true
  controls.maxZoom = 6
  const layout = new RelationLayout(rootId)
  const lines = new LineSegments(new BufferGeometry(), new LineBasicMaterial({ vertexColors: true }))
  scene.add(lines)
  const arrowShape = new ConeGeometry(4.6, 14, 9)
  const arrowMaterial = new MeshBasicMaterial()
  let arrows: InstancedMesh | undefined
  let routes: ReturnType<typeof makeCurves> = []
  let anchors: Anchor[] = []
  let selected: GraphSelection = { type: 'node', id: rootId }
  let radiusX = 0, radiusY = 0
  let autoFit = true
  let width = 1, height = 1, frame = 0
  const project = new Vector3()
  const ray = new Raycaster()

  function draw() {
    frame = 0
    renderer.render(scene, camera)
    // A small screen grid bounds collision work even after many pages are expanded.
    const columns = Math.ceil(width / 4), rows = Math.ceil(height / 4)
    const occupied = new Uint8Array(rows * columns)
    function intersects(left: number, top: number, right: number, bottom: number, reserve: boolean) {
      const x1 = Math.max(0, Math.floor(left / 4)), x2 = Math.min(columns, Math.ceil(right / 4))
      const y1 = Math.max(0, Math.floor(top / 4)), y2 = Math.min(rows, Math.ceil(bottom / 4))
      for (let y = y1; y < y2; y++) {
        for (let x = x1; x < x2; x++) {
          const i = y * columns + x
          if (reserve) occupied[i] = 1
          else if (occupied[i]) return true
        }
      }
      return false
    }
    for (const anchor of anchors) {
      project.copy(anchor.point).project(camera)
      anchor.x = (1 + project.x) * width / 2
      anchor.y = (1 - project.y) * height / 2
      anchor.element.style.transform = `translate(${anchor.x}px, ${anchor.y}px) translate(-50%, -50%)`
      if (anchor.kind === 'node') intersects(anchor.x - 17, anchor.y - 17, anchor.x + 17, anchor.y + 17, true)
    }
    // Preserve hit targets for all nodes. Show labels where their screen-space
    // bounds fit, giving the focus CI and the active selection first choice.
    for (const { x, y, width: w, element, kind } of anchors) {
      const top = kind === 'node' ? y + 22 : y - 10
      const left = x - w / 2, right = x + w / 2
      const pinned = element.dataset.root === 'true' || (selected.type === kind && selected.id === element.dataset.id)
      const crowded = !pinned && intersects(left, top, right, top + 20, false)
      element.dataset.crowded = String(crowded)
      if (!crowded) intersects(left, top, right, top + 20, true)
    }
  }
  function schedule() { if (!frame) frame = requestAnimationFrame(draw) }
  function reset() {
    controls.target.set(0, 0, 0)
    camera.position.set(0, 0, 12000)
    camera.zoom = Math.max(0.04, Math.min(1.15, (width * 0.5 - 48) / Math.max(30, radiusX), (height * 0.5 - 45) / Math.max(30, radiusY)))
    controls.minZoom = Math.min(0.18, camera.zoom / 2)
    camera.updateProjectionMatrix()
    controls.update()
    schedule()
  }
  function resize() {
    width = Math.max(1, viewport.clientWidth)
    height = Math.max(1, viewport.clientHeight)
    camera.left = -width / 2
    camera.right = width / 2
    camera.top = height / 2
    camera.bottom = -height / 2
    camera.updateProjectionMatrix()
    renderer.setSize(width, height, false)
    if (autoFit) reset()
    else schedule()
  }
  function recolor() {
    const styles = getComputedStyle(viewport)
    function ink(token: string) {
      const channels = styles.getPropertyValue(token).trim().split(/\s+/).map(Number)
      return new Color().setRGB(channels[0] / 255, channels[1] / 255, channels[2] / 255, SRGBColorSpace)
    }
    const active = ink('--accent')
    const normal = ink('--text-muted')
    const colorBuffer = lines.geometry.getAttribute('color')
    if (!colorBuffer) return
    const colors = colorBuffer.array
    let arrowIndex = 0
    routes.forEach(({ edge }, index) => {
      const isActive = selected.type === 'edge' ? selected.id === edge.id : selected.id === edge.source || selected.id === edge.target
      const color = isActive ? active : normal
      for (let i = index * samples * 2; i < (index + 1) * samples * 2; i++) color.toArray(colors, i * 3)
      if (edge.directed) arrows?.setColorAt(arrowIndex++, color)
    })
    colorBuffer.needsUpdate = true
    if (arrows?.instanceColor) arrows.instanceColor.needsUpdate = true
    schedule()
  }
  function setGraph(nodes: RelationNode[], edges: RelationEdge[]) {
    layout.extend(nodes, edges)
    const points = new Map<string, Vector3>()
    radiusX = 0
    radiusY = 0
    for (const node of nodes) {
      const { x, y, z } = worldPoint(layout.cells.get(node.id)!)
      points.set(node.id, new Vector3(x, y, z))
      radiusX = Math.max(radiusX, Math.abs(x))
      radiusY = Math.max(radiusY, Math.abs(y))
    }
    routes = makeCurves(points, edges.filter(e => points.has(e.source) && points.has(e.target)))
    const positions: number[] = []
    if (arrows) { scene.remove(arrows); arrows.dispose() }
    arrows = new InstancedMesh(arrowShape, arrowMaterial, routes.filter(r => r.edge.directed).length)
    scene.add(arrows)
    const edgeAnchors = new Map<string, Vector3>()
    const arrowPose = new Object3D()
    const up = new Vector3(0, 1, 0)
    let arrowIndex = 0
    for (const { edge, curve } of routes) {
      const samplesAlongCurve = curve.getPoints(samples)
      for (let i = 1; i < samplesAlongCurve.length; i++) {
        positions.push(...samplesAlongCurve[i - 1].toArray(), ...samplesAlongCurve[i].toArray())
      }
      edgeAnchors.set(edge.id, curve.getPoint(0.5))
      if (edge.directed) {
        arrowPose.position.copy(curve.getPoint(0.77))
        arrowPose.quaternion.setFromUnitVectors(up, curve.getTangent(0.77))
        arrowPose.updateMatrix()
        arrows.setMatrixAt(arrowIndex++, arrowPose.matrix)
      }
    }
    lines.geometry.dispose()
    lines.geometry = new BufferGeometry()
      .setAttribute('position', new Float32BufferAttribute(positions, 3))
      .setAttribute('color', new Float32BufferAttribute(new Float32Array(positions.length), 3))
    anchors = []
    for (const element of labels.querySelectorAll<HTMLElement>('[data-marker]')) {
      const kind = element.dataset.marker === 'node' ? 'node' : 'edge'
      const point = (kind === 'node' ? points : edgeAnchors).get(element.dataset.id!)
      if (point) {
        const label = element.querySelector('span')
        const labelWidth = label?.offsetWidth || Math.min(160, (label?.textContent?.length ?? 8) * 9)
        anchors.push({ point, element, kind, width: labelWidth + 10, x: 0, y: 0 })
      }
    }
    anchors.sort((a, b) => Number(b.element.dataset.root === 'true') - Number(a.element.dataset.root === 'true')
      || Number(b.kind === 'node') - Number(a.kind === 'node'))
    recolor()
    if (autoFit) {
      reset()
      if (routes.length && width > 1 && height > 1) autoFit = false
    }
  }

  function reveal(anchor: Anchor | undefined) {
    if (!anchor) return
    project.copy(anchor.point).project(camera)
    const x = (1 + project.x) * width / 2, y = (1 - project.y) * height / 2
    const margin = Math.min(width / 3, anchor.width / 2)
    if (x >= margin && x <= width - margin && y >= 26 && y <= height - 40) return
    const offset = anchor.point.clone().sub(controls.target)
    controls.target.add(offset)
    camera.position.add(offset)
    controls.update()
    schedule()
  }

  function onFocus(event: FocusEvent) {
    if (event.target instanceof HTMLElement && event.target.matches(':focus-visible'))
      reveal(anchors.find(item => item.element === event.target))
  }
  let down: { x: number; y: number } | undefined
  function pointerDown(event: PointerEvent) {
    if (event.button === 0 && event.isPrimary) down = { x: event.clientX, y: event.clientY }
  }
  function pointerUp(event: PointerEvent) {
    if (!down || Math.hypot(event.clientX - down.x, event.clientY - down.y) > 4) { down = undefined; return }
    down = undefined
    const rect = canvas.getBoundingClientRect()
    ray.setFromCamera(new Vector2((event.clientX - rect.left) / width * 2 - 1, 1 - (event.clientY - rect.top) / height * 2), camera)
    ray.params.Line.threshold = 6 / camera.zoom
    const hit = ray.intersectObject(lines, false)[0]
    if (hit?.index !== undefined) {
      const route = routes[Math.floor(hit.index / (samples * 2))]
      if (route) onSelect({ type: 'edge', id: route.edge.id })
    }
  }
  function keyboard(event: KeyboardEvent) {
    if (event.target !== viewport || event.altKey || event.ctrlKey || event.metaKey) return
    switch (event.key) {
      case 'Home': reset(); break
      case 'ArrowLeft': controls.rotateLeft(0.18); break
      case 'ArrowRight': controls.rotateLeft(-0.18); break
      case 'ArrowUp': controls.rotateUp(0.18); break
      case 'ArrowDown': controls.rotateUp(-0.18); break
      default: return
    }
    event.preventDefault()
  }
  const observer = new ResizeObserver(resize)
  observer.observe(viewport)
  controls.addEventListener('change', schedule)
  canvas.addEventListener('pointerdown', pointerDown)
  canvas.addEventListener('pointerup', pointerUp)
  canvas.addEventListener('webglcontextlost', onLost)
  viewport.addEventListener('keydown', keyboard)
  labels.addEventListener('focusin', onFocus)
  resize()
  return {
    rootId, setGraph, reset, refreshTheme: recolor,
    select(value: GraphSelection) {
      if (selected.type === value.type && selected.id === value.id) return
      selected = value
      reveal(anchors.find(item => item.kind === value.type && item.element.dataset.id === value.id))
      recolor()
    },
    zoom(inward: boolean) { if (inward) controls.dollyIn(0.82); else controls.dollyOut(0.82) },
    dispose() {
      cancelAnimationFrame(frame)
      observer.disconnect()
      viewport.removeEventListener('keydown', keyboard)
      labels.removeEventListener('focusin', onFocus)
      canvas.removeEventListener('webglcontextlost', onLost)
      canvas.removeEventListener('pointerdown', pointerDown)
      canvas.removeEventListener('pointerup', pointerUp)
      controls.removeEventListener('change', schedule)
      controls.dispose()
      arrows?.dispose()
      arrowShape.dispose()
      arrowMaterial.dispose()
      lines.geometry.dispose()
      lines.material.dispose()
      renderer.dispose()
      renderer.forceContextLoss()
      canvas.remove()
    },
  }
}
