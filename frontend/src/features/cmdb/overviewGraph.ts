import type { TFunction } from 'i18next'
import { relationLabel, typeLabel, type ModelGraph } from '../../lib/modelTopology'
import { groupId, typeFamily, type DiagramNode, type OverviewEdge, type RecordedGroup, type RecordedOverview } from './topologyTypes'

export function recordedLabel(g: Pick<RecordedGroup, 'channel' | 'kind' | 'label'>, t: TFunction) {
  if (g.channel === 'parent') return t('topology.parent')
  if (g.channel === 'service') return g.label ? t(`topology.role.${g.label}`, { defaultValue: g.label }) : t('topology.serviceBinding')
  return t(`modelTopology.kinds.${g.kind}`, { defaultValue: g.label || g.kind })
}

export function overviewGraph(graph: ModelGraph | undefined, recorded: RecordedOverview | undefined, definitions: boolean, t: TFunction, locale: string) {
  const types = (definitions ? graph?.nodes : recorded?.nodes) ?? []
  const nodes: DiagramNode[] = types.map(type => ({
    id: type.id, name: typeLabel(type, t), family: typeFamily(type), icon: type.is_builtin ? type.name : undefined,
    subtitle: t('modelTopology.instances', { count: type.ci_count, value: type.ci_count.toLocaleString(locale) }),
  }))
  if (!definitions && recorded && recorded.services > 0) nodes.push({
    id: 'services', name: t('topology.services'), icon: 'services', family: 'service',
    subtitle: t('topology.serviceCount', { count: recorded.services, value: recorded.services.toLocaleString(locale) }),
  })
  const byId = new Map(nodes.map(node => [node.id, node]))
  const edges: OverviewEdge[] = definitions
    ? (graph?.edges ?? []).map(e => ({ ...e, label: relationLabel(e, t), model: e }))
    : (recorded?.groups ?? []).map(g => ({
      id: groupId(g), source: g.source, target: g.target, directed: g.directed, count: g.count, channel: g.channel, recorded: g,
      label: recordedLabel(g, t),
    }))
  const valid = edges.filter(edge => byId.has(edge.source) && byId.has(edge.target))
  const connected = new Set(valid.flatMap(e => [e.source, e.target]))
  return { nodes, byId, edges: valid, isolated: nodes.filter(n => !connected.has(n.id)) }
}
