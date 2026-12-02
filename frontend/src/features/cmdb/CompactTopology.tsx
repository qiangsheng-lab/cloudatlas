import { CornerDownRight } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { NodeLabel } from './RelationshipIndex'
import type { Diagram, DiagramEdge } from './topologyTypes'
import './overview.css'

// On a narrow screen, repeat endpoints by source so the complete map stays readable at normal text size.
export function CompactTopology({ diagram, selected, onPick, label }: { diagram: Diagram; selected?: string; onPick: (id: string) => void; label?: string }) {
  const { t, i18n } = useTranslation()
  const nodes = new Map(diagram.nodes.map(n => [n.id, n]))
  const outgoing = new Map<string, DiagramEdge[]>()
  for (const edge of diagram.edges) {
    const group = outgoing.get(edge.source) ?? []
    group.push(edge)
    outgoing.set(edge.source, group)
  }
  const sources = [...outgoing.keys()].sort((a, b) => Number(b === 'services') - Number(a === 'services') || nodes.get(a)!.name.localeCompare(nodes.get(b)!.name, i18n.language))
  return <figure className="topology-compact" tabIndex={0} aria-label={label ?? t('topology.map')}>
    {sources.map(id => <div className="compact-branch" key={id}>
      <button className="compact-source" aria-pressed={selected === id} onClick={() => onPick(id)}>
        <NodeLabel node={nodes.get(id)!} /><small>{nodes.get(id)?.subtitle}</small>
      </button>
      <ul>{outgoing.get(id)!.map(edge => <li key={edge.id}>
        <button className="compact-target" aria-pressed={selected === edge.id} onClick={() => onPick(edge.id)}
          aria-label={`${nodes.get(id)?.name} · ${edge.label} · ${nodes.get(edge.target)?.name}`}>
          <CornerDownRight size={13} aria-hidden="true" />
          <span>{edge.label} {edge.directed ? '→' : '↔'} <strong>{nodes.get(edge.target)?.name}</strong></span>
          {edge.count !== undefined && <b>{edge.count.toLocaleString(i18n.language)}</b>}
        </button>
      </li>)}</ul>
    </div>)}
  </figure>
}
