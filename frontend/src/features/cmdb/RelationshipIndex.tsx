import { Button } from '@cloudflare/kumo/components/button'
import { Table } from '@cloudflare/kumo/components/table'
import { useQuery } from '@tanstack/react-query'
import { ArrowLeft, ArrowRight, ChevronLeft, ChevronRight } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import api from '../../lib/api'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import type { Paginated } from '../../types'
import { nodeIcon, type DiagramNode, type EndpointPair, type OverviewEdge } from './topologyTypes'
import { perspectiveLink } from './perspective'

export const typeLink = (id: string) => id === 'services' ? '/services' : `/model-topology?type=${encodeURIComponent(id)}&view=3d`

export function NodeLabel({ node }: { node: DiagramNode }) {
  const Icon = nodeIcon(node.icon)
  return <span className="topology-node-label" data-family={node.family}><span className="topology-glyph"><Icon size={15} /></span>{node.name}</span>
}

interface Paging { page: number; onPage: (page: number) => void }

function Pairs({ orgId, edge, page, onPage }: Paging & { orgId: string; edge: OverviewEdge }) {
  const { t } = useTranslation()
  const group = edge.recorded!
  const data = useQuery({
    queryKey: ['cmdb-overview-pairs', orgId, edge.id, page],
    queryFn: async ({ signal }) => (await api.get<Paginated<EndpointPair>>(`/orgs/${orgId}/cmdb/relationship-overview/instances`, {
      params: { channel: group.channel, relation: group.relation, source: group.source, target: group.target, page, per_page: 8 }, signal,
    })).data,
  })
  const ciLink = (id: string, name: string) => <Link className="text-link" to={`/model-topology?ci=${encodeURIComponent(id)}&view=3d`}>{name}</Link>
  return <ReportQueryState query={data} errorMessage={t('topology.pairsFailed')}>
    {data.data && <>
      <div className="table-scroll" tabIndex={0} role="region" aria-label={t('topology.pairs')}>
        <Table><Table.Header variant="compact"><Table.Row><Table.Head>{t('modelTopology.sourceInstance')}</Table.Head><Table.Head>{t('modelTopology.relation')}</Table.Head><Table.Head>{t('modelTopology.targetInstance')}</Table.Head></Table.Row></Table.Header>
          <Table.Body>{data.data.data.map(pair => <Table.Row key={pair.id}>
            <Table.Cell>{group.channel === 'service' ? <Link className="text-link" to={perspectiveLink('deployment', pair.source_id)}>{pair.source_name}</Link> : ciLink(pair.source_id, pair.source_name)}</Table.Cell>
            <Table.Cell>{edge.label} {edge.directed ? '→' : '↔'}</Table.Cell>
            <Table.Cell>{ciLink(pair.target_id, pair.target_name)}</Table.Cell>
          </Table.Row>)}</Table.Body>
        </Table>
      </div>
      {!data.data.data.length && <p className="model-notice">{t('topology.emptyPairs')}</p>}
      {Math.max(page, data.data.meta.total_pages) > 1 && <div className="topology-pager">
        <Button size="sm" shape="square" disabled={page <= 1} onClick={() => onPage(page - 1)} aria-label={t('modelTopology.prev')}><ChevronLeft size={16} /></Button>
        {t('modelTopology.page', { page, pages: Math.max(page, data.data.meta.total_pages) })}
        <Button size="sm" shape="square" disabled={page >= data.data.meta.total_pages} onClick={() => onPage(page + 1)} aria-label={t('modelTopology.next')}><ChevronRight size={16} /></Button>
      </div>}
    </>}
  </ReportQueryState>
}

export function RelationshipIndex({ orgId, edges, byId, selected, onPick, onClear, definitions, page, onPage }: Paging & {
  orgId: string; edges: OverviewEdge[]; byId: Map<string, DiagramNode>; selected?: string;
  onPick: (id: string) => void; onClear: () => void; definitions: boolean
}) {
  const { t, i18n } = useTranslation()
  const chosen = edges.find(e => e.id === selected)
  const node = byId.get(selected ?? '')
  const shown = node ? edges.filter(e => e.source === node.id || e.target === node.id) : edges
  return <section className="topology-index panel" aria-labelledby="topology-index-heading">
    <header className="topology-index-header">
      <div>
        <h2 id="topology-index-heading" tabIndex={-1}>{chosen ? t('topology.pairs') : node ? node.name : t('topology.index')}</h2>
        {chosen && <p>{byId.get(chosen.source)?.name} {chosen.directed ? '→' : '↔'} {byId.get(chosen.target)?.name} · {chosen.label}
          {chosen.count !== undefined && ` · ${t('topology.linkCount', { count: chosen.count, value: chosen.count.toLocaleString(i18n.language) })}`}</p>}
      </div>
      <div>{node && <Link className="text-link" to={typeLink(node.id)}>{t('topology.exploreType')} <ArrowRight size={14} /></Link>}
      {(chosen || node) && <Button size="sm" variant="ghost" onClick={onClear}><ArrowLeft size={14} />{t('topology.allGroups')}</Button>}</div>
    </header>
    {chosen?.recorded ? <Pairs key={chosen.id} orgId={orgId} edge={chosen} page={page} onPage={onPage} />
      : chosen?.model ? <div className="topology-definition">
        <span>{t(`modelTopology.cardinality.${chosen.model.cardinality}`, { defaultValue: chosen.model.cardinality })} · {t(chosen.directed ? 'modelTopology.directed' : 'modelTopology.symmetric')}</span>
        {[...new Set([chosen.source, chosen.target])].map(id => <Link key={id} className="text-link" to={typeLink(id)}>{t('modelTopology.jumpToAssets', { type: byId.get(id)?.name })} <ArrowRight size={14} /></Link>)}
      </div>
      : shown.length ? <div className="table-scroll" tabIndex={0} role="region" aria-label={t('topology.index')}><Table>
        <Table.Header variant="compact"><Table.Row>
          <Table.Head>{t('modelTopology.sourceType')}</Table.Head><Table.Head>{t('modelTopology.relation')}</Table.Head><Table.Head>{t('modelTopology.targetType')}</Table.Head>
          <Table.Head>{t(definitions ? 'topology.cardinality' : 'topology.connections')}</Table.Head><Table.Head><span className="sr-only">{t('topology.details')}</span></Table.Head>
        </Table.Row></Table.Header>
        <Table.Body>{shown.map(e => <Table.Row key={e.id}>
          <Table.Cell><NodeLabel node={byId.get(e.source)!} /></Table.Cell><Table.Cell>{e.label} {e.directed ? '→' : '↔'}</Table.Cell>
          <Table.Cell><NodeLabel node={byId.get(e.target)!} /></Table.Cell>
          <Table.Cell>{e.count !== undefined ? e.count.toLocaleString(i18n.language) : t(`modelTopology.cardinality.${e.model?.cardinality}`, { defaultValue: e.model?.cardinality })}</Table.Cell>
          <Table.Cell><Button size="sm" variant="ghost" shape="square" aria-label={`${t('topology.details')} · ${byId.get(e.source)?.name} · ${e.label} · ${byId.get(e.target)?.name}`} onClick={() => onPick(e.id)}><ArrowRight size={15} /></Button></Table.Cell>
        </Table.Row>)}</Table.Body>
      </Table></div> : <p className="model-notice">{t('topology.noMatches')}</p>}
  </section>
}
