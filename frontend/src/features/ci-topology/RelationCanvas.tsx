import { Button } from '@cloudflare/kumo/components/button'
import { LocateFixed, Minus, Plus, Rotate3d } from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useThemeStore } from '../../store/themeStore'
import { nodeIcon } from '../cmdb/topologyTypes'
import type { GraphSelection, RelationEdge, RelationNode } from './graph'
import type { createRelationScene } from './relationScene'
import '../cmdb/relationships.css'
import './relationCanvas.css'

interface Props {
  nodes: RelationNode[]
  edges: RelationEdge[]
  rootId: string
  selection: GraphSelection
  onSelect: (value: GraphSelection) => void
  onUnavailable: () => void
}

export default function RelationCanvas({ nodes, edges, rootId, selection, onSelect, onUnavailable }: Props) {
  const { t } = useTranslation()
  const hint = useId()
  const theme = useThemeStore(s => s.theme)
  const host = useRef<HTMLDivElement>(null)
  const labels = useRef<HTMLDivElement>(null)
  const callbacks = useRef({ onSelect, onUnavailable })
  callbacks.current = { onSelect, onUnavailable }
  const [loaded, setScene] = useState<ReturnType<typeof createRelationScene>>()
  const scene = loaded?.rootId === rootId ? loaded : undefined

  useEffect(() => {
    let cancelled = false
    let instance: ReturnType<typeof createRelationScene> | undefined
    const unavailable = () => { if (!cancelled) callbacks.current.onUnavailable() }
    import('./relationScene').then(({ createRelationScene }) => {
      if (cancelled || !host.current || !labels.current) return
      instance = createRelationScene(host.current, labels.current, rootId, value => callbacks.current.onSelect(value), unavailable)
      setScene(instance)
    }).catch(unavailable)
    return () => { cancelled = true; instance?.dispose() }
  }, [rootId])
  useEffect(() => { scene?.setGraph(nodes, edges) }, [scene, nodes, edges])
  useEffect(() => { scene?.select(selection) }, [scene, selection])
  useEffect(() => { scene?.refreshTheme() }, [scene, theme])

  const names = new Map(nodes.map(n => [n.id, n.display_name || n.name]))
  return <figure className="ci-relation-canvas">
    <div className="cmdb-graph-stage ci-relation-stage">
      <div className="cmdb-graph-orbit ci-relation-viewport" ref={host} role="group" tabIndex={0}
        aria-label={t('modelTopology.spatialView')} aria-describedby={hint} />
      <div ref={labels} className="ci-relation-markers">
        {edges.map(edge => {
          const label = edge.label
          return <button type="button" key={edge.id} data-marker="edge" data-id={edge.id}
            className="cmdb-graph-edge-label ci-relation-edge" aria-pressed={selection.type === 'edge' && selection.id === edge.id}
            aria-label={`${names.get(edge.source)} · ${label} · ${names.get(edge.target)}`}
            title={label} onClick={() => onSelect({ type: 'edge', id: edge.id })}><span>{label}</span></button>
        })}
        {nodes.map(node => {
          const Icon = nodeIcon(node.ci_type_key ?? undefined)
          const name = names.get(node.id)!
          return <button key={node.id} type="button" data-marker="node" data-id={node.id} data-root={node.id === rootId}
            className="ci-relation-node" aria-label={name} title={name}
            aria-pressed={selection.type === 'node' && selection.id === node.id} onClick={() => onSelect({ type: 'node', id: node.id })}>
            <Icon size={18} aria-hidden="true" /><span className="ci-relation-name">{name}</span>
          </button>
        })}
      </div>
      {!scene && <div className="skeleton absolute inset-0" role="status" aria-label={t('modelTopology.loading')} />}
    </div>
    <figcaption className="cmdb-graph-tools">
      <span id={hint}><Rotate3d size={15} />{t('topology.orbit')}</span>
      <div className="cmdb-camera">
        <Button variant="ghost" size="sm" shape="square" type="button" disabled={!scene} aria-label={t('design.zoomOut')}
          title={t('design.zoomOut')} onClick={() => scene?.zoom(false)}><Minus size={15} /></Button>
        <Button variant="ghost" size="sm" shape="square" type="button" disabled={!scene} aria-label={t('design.zoomIn')}
          title={t('design.zoomIn')} onClick={() => scene?.zoom(true)}><Plus size={15} /></Button>
        <Button variant="ghost" size="sm" shape="square" type="button" disabled={!scene} aria-label={t('modelTopology.resetView')}
          title={t('modelTopology.resetView')} onClick={() => scene?.reset()}><LocateFixed size={15} /></Button>
      </div>
    </figcaption>
  </figure>
}
