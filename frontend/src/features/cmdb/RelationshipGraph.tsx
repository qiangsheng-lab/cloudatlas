import { Button } from '@cloudflare/kumo/components/button'
import { Hand, Minus, Plus, Rotate3d, Scan } from 'lucide-react'
import { useEffect, useId, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { nodeIcon, type Diagram } from './topologyTypes'
import type { Frame, projectRelationships } from './relationshipProjection'
import './relationships.css'

export function RelationshipGraph({ diagram, label, onSelect, onUnavailable, spatial = true, selection, onEdgeSelect }: {
  diagram: Diagram
  label: string
  onSelect: (id: string) => void
  onUnavailable: () => void
  spatial?: boolean
  selection?: string
  onEdgeSelect?: (id: string) => void
}) {
  const { t, i18n } = useTranslation()
  const uid = useId().replace(/:/g, '')
  const host = useRef<HTMLDivElement>(null)
  const controls = useRef<ReturnType<typeof projectRelationships>>()
  const [drawing, setDrawing] = useState<{ diagram: Diagram; spatial: boolean; frame: Frame }>()
  const frame = drawing?.diagram === diagram && drawing.spatial === spatial ? drawing.frame : undefined
  const [picked, setPicked] = useState('')
  const [hover, setHover] = useState('')
  const nodes = useMemo(() => new Map(diagram.nodes.map(n => [n.id, n])), [diagram.nodes])
  const nodeSelection = nodes.has(selection ?? '') ? selection : diagram.focus
  const inspected = diagram.edges.find(e => e.id === (onEdgeSelect ? selection : picked))
  const hoverNode = nodes.has(hover) ? hover : undefined
  const litEdge = diagram.edges.find(e => e.id === hover) ?? (hoverNode ? undefined : inspected)
  const litNode = hoverNode ?? nodeSelection
  const nearby = litEdge ? new Set([litEdge.source, litEdge.target]) : litNode ? new Set([litNode, ...diagram.edges
    .filter(e => e.source === litNode || e.target === litNode).flatMap(e => [e.source, e.target])]) : undefined
  const global = diagram.layout === 'global'
  const maxCount = useMemo(() => diagram.edges.reduce((max, edge) => Math.max(max, edge.count ?? 0), 1), [diagram.edges])
  function inspect(id: string) {
    if (onEdgeSelect) onEdgeSelect(id)
    else setPicked(value => value === id ? '' : id)
  }
  useEffect(() => {
    let cancelled = false
    import('./relationshipProjection').then(({ projectRelationships }) => {
      if (!cancelled && host.current) controls.current = projectRelationships(host.current, diagram, spatial,
        next => { if (!cancelled) setDrawing({ diagram, spatial, frame: next }) })
    }).catch(() => { if (!cancelled) onUnavailable() })
    return () => { cancelled = true; controls.current?.dispose(); controls.current = undefined }
  }, [diagram, spatial, onUnavailable])

  return <figure className="cmdb-graph" data-global={global} aria-label={label}>
    <div className="cmdb-graph-stage">
      <div className="cmdb-graph-orbit" ref={host} role="group" tabIndex={0} aria-label={label} aria-describedby={`${uid}-hint`} />
      {!frame && <div className="skeleton absolute inset-0" role="status" aria-label={t('modelTopology.loading')} />}
      <svg className="cmdb-graph-drawing" aria-hidden="true">
        <defs>{['normal','active','service','parent'].map(tone => <marker key={tone} id={`${uid}-${tone}`} viewBox="0 0 9 8"
          markerWidth="8" markerHeight="7" refX="8.5" refY="4" orient="auto-start-reverse" markerUnits="userSpaceOnUse">
          <path data-ink={tone} d="M0 0 L9 4 L0 8 L2 4 Z" />
        </marker>)}</defs>
        {frame?.edges.map(({ edge, path }) => {
          const active = litEdge ? litEdge.id === edge.id : !!litNode && (edge.source === litNode || edge.target === litNode)
          const tone = active ? 'active' : edge.channel === 'service' ? 'service' : edge.channel === 'parent' ? 'parent' : 'normal'
          const marker = `url(#${uid}-${tone})`
          return <g key={edge.id} className="cmdb-graph-edge" data-ink={tone} data-muted={!!nearby && !active}
            data-direction={edge.directed === undefined ? 'unknown' : edge.directed ? 'directed' : 'symmetric'}>
            <path d={path} style={edge.count === undefined ? undefined : { strokeWidth: 1.25 + Math.sqrt(edge.count / maxCount) * 1.55 + (active ? 0.5 : 0) }} markerStart={edge.directed === false ? marker : undefined}
              markerEnd={edge.directed === undefined ? undefined : marker} />
            {litEdge?.id === edge.id && edge.directed && <path className="cmdb-graph-flow" d={path} pathLength="1" />}
            <path className="cmdb-edge-hit" d={path} onClick={() => inspect(edge.id)}
              onPointerEnter={e => { if (e.pointerType === 'mouse') setHover(edge.id) }} onPointerLeave={() => setHover('')} />
          </g>
        })}
      </svg>
      {frame?.edges.map(({ edge, label: at }) => <button type="button" key={edge.id} className="cmdb-graph-edge-label"
        style={{ left: at.x, top: at.y, transform: `translate(-50%, -50%) scale(${frame.scale})` }}
        aria-pressed={inspected?.id === edge.id} aria-label={`${nodes.get(edge.source)?.name} · ${edge.label} · ${nodes.get(edge.target)?.name}`}
        title={edge.label} onClick={() => inspect(edge.id)}
        onPointerEnter={e => { if (e.pointerType === 'mouse') setHover(edge.id) }} onPointerLeave={() => setHover('')}
        onFocus={e => { if (e.currentTarget.matches(':focus-visible')) controls.current?.reveal(edge.id, true) }}>
        <span>{edge.label}</span>{edge.count !== undefined && <b>{edge.count.toLocaleString(i18n.language)}</b>}
      </button>)}
      {frame?.nodes.map(at => {
        const n = nodes.get(at.id)
        if (!n) return null
        const Icon = nodeIcon(n.icon)
        const selected = n.id === nodeSelection || inspected?.source === n.id || inspected?.target === n.id
        return <button type="button" key={n.id} className="cmdb-graph-node" data-family={n.family ?? 'other'} data-muted={!!nearby && !nearby.has(n.id)}
          aria-pressed={selected} aria-label={n.name} title={n.name}
          style={{ left: at.x, top: at.y, width: frame.cardWidth, height: frame.cardHeight,
            transform: `translate(-50%, -50%) scale(${frame.scale})` }}
          onFocus={e => { if (e.currentTarget.matches(':focus-visible')) controls.current?.reveal(n.id, false) }}
          onPointerEnter={e => { if (e.pointerType === 'mouse') setHover(n.id) }} onPointerLeave={() => setHover('')}
          onClick={() => onSelect(n.id)}>
          <span className="topology-glyph"><Icon size={19} strokeWidth={1.75} /></span>
          <span className="cmdb-node-text"><strong>{n.name}</strong>{n.subtitle && <small>{n.subtitle}</small>}</span>
        </button>
      })}
    </div>
    <figcaption className="cmdb-graph-tools">
      <span id={`${uid}-hint`}>{spatial ? <Rotate3d size={15} /> : <Hand size={15} />}{t(spatial ? 'topology.orbit' : 'topology.pan')}</span>
      <div className="cmdb-camera">
        <Button variant="ghost" size="sm" shape="square" aria-label={t('design.zoomOut')} title={t('design.zoomOut')} onClick={() => controls.current?.zoom(false)}><Minus size={14} /></Button>
        <span>{frame?.zoom ?? 100}%</span>
        <Button variant="ghost" size="sm" shape="square" aria-label={t('design.zoomIn')} title={t('design.zoomIn')} onClick={() => controls.current?.zoom(true)}><Plus size={14} /></Button>
        <Button variant="ghost" size="sm" shape="square" aria-label={t('modelTopology.resetView')} title={t('modelTopology.resetView')} onClick={() => controls.current?.reset()}><Scan size={15} /></Button>
      </div>
    </figcaption>
    {!onEdgeSelect && inspected && <div className="cmdb-graph-inspection" role="status">
      <strong>{nodes.get(inspected.source)?.name}</strong><span>{inspected.label} {inspected.directed === undefined ? '·' : inspected.directed ? '→' : '↔'}</span>
      <strong>{nodes.get(inspected.target)?.name}</strong>
      <span>{t(inspected.directed === undefined ? 'modelTopology.unknownDirection' : inspected.directed ? 'modelTopology.directed' : 'modelTopology.symmetric')}</span>
      {inspected.detail && <span>{inspected.detail}</span>}
    </div>}
  </figure>
}
