import { NetworkEvidence } from '../cmdb/NetworkEvidence'
import { RelationEvidenceList } from '../cmdb/RelationEvidenceList'
import { Button } from '@cloudflare/kumo/components/button'
import { Table } from '@cloudflare/kumo/components/table'
import { useQueries, useQuery, type UseQueryResult } from '@tanstack/react-query'
import { ArrowRight, Focus, GitFork, List, Minus, Network, Search } from 'lucide-react'
import { useCallback, useId, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useSearchParams } from 'react-router-dom'
import { CiPicker } from '../../components/shared/CiPicker'
import { SelectField } from '../../components/shared/SelectField'
import api from '../../lib/api'
import type { Paginated } from '../../types'
import { RelationshipGraph } from '../cmdb/RelationshipGraph'
import { nodeIcon, type Diagram } from '../cmdb/topologyTypes'
import { mergeNeighborhoods, type AssociationRecord, type GraphSelection, type RelationEdge, type RelationNode } from './graph'
import './relationExplorer.css'

const pageSize = 30
type ConnectionPage = Paginated<AssociationRecord>
type GraphView = 'diagram' | 'list' | 'fallback'
interface PageRequest { ci: string; page: number }

const nodeName = (node: RelationNode) => node.display_name || node.name

async function fetchConnections(orgId: string, ci: string, page: number, signal: AbortSignal) {
  const response = await api.get<ConnectionPage>(`/orgs/${orgId}/cis/${encodeURIComponent(ci)}/associations`, {
    params: { page, per_page: pageSize }, signal,
  })
  const payload = response.data
  if (!Array.isArray(payload?.data) || !payload.meta || !payload.data.every(edge =>
    edge.src_ci?.id && edge.dst_ci?.id && edge.association_kind_id && typeof edge.is_directional === 'boolean')) {
    throw new Error('Invalid CI relationship data')
  }
  return payload
}

function collectPages(results: UseQueryResult<ConnectionPage>[]) {
  return {
    records: results.flatMap(query => query.data ? [query.data.data] : []),
    pages: results.map(query => ({
      meta: query.data?.meta, count: query.data?.data.length ?? 0,
      pending: query.isPending, failed: query.isError, retry: query.refetch,
    })),
  }
}

function RootPicker({ orgId, onFocus }: { orgId: string; onFocus: (id: string) => void }) {
  const { t } = useTranslation()
  return <div className="ci-rel-picker">
    <div><h2 className="panel-title">{t('ciTopology.chooseFocus')}</h2><p className="panel-caption">{t('ciTopology.chooseHint')}</p></div>
    <div className="ci-rel-picker-fields"><CiPicker orgId={orgId} value="" excludeIds={[]}
      onChange={id => { if (id) onFocus(id) }} placeholder={t('ciTopology.pickerPlaceholder')} /></div>
  </div>
}

function RelationsTable({ edges, nodes, selection, onSelect }: {
  edges: RelationEdge[]
  nodes: Map<string, RelationNode>
  selection: GraphSelection
  onSelect: (target: GraphSelection) => void
}) {
  const { t } = useTranslation()
  function endpoint(id: string) {
    const node = nodes.get(id)!
    return <button type="button" className="ci-rel-link"
      aria-pressed={selection.type === 'node' && selection.id === id}
      onClick={() => onSelect({ type: 'node', id })}>{nodeName(node)}</button>
  }
  return <div className="table-scroll ci-rel-list" tabIndex={0} role="region" aria-label={t('ciTopology.showList')}>
    <Table>
      <caption className="sr-only">{t('ciTopology.showList')}</caption>
      <Table.Header variant="compact"><Table.Row>
        <th scope="col">{t('modelTopology.sourceInstance')}</th>
        <th scope="col">{t('modelTopology.relation')}</th>
        <th scope="col">{t('modelTopology.targetInstance')}</th>
      </Table.Row></Table.Header>
      <Table.Body>{edges.map(edge => {
        const Direction = edge.directed ? ArrowRight : Minus
        return <Table.Row key={edge.id}>
          <Table.Cell>{endpoint(edge.source)}</Table.Cell>
          <Table.Cell><button type="button" className="ci-rel-link"
            aria-pressed={selection.type === 'edge' && selection.id === edge.id}
            onClick={() => onSelect({ type: 'edge', id: edge.id })}>
            {edge.label} <Direction size={14} role="img" aria-label={t(edge.directed ? 'modelTopology.directed' : 'modelTopology.symmetric')} />
          </button></Table.Cell>
          <Table.Cell>{endpoint(edge.target)}</Table.Cell>
        </Table.Row>
      })}</Table.Body>
    </Table>
  </div>
}

function Neighborhood({ orgId, root, onFocus, view, setView }: {
  orgId: string
  root: RelationNode
  onFocus: (id: string) => void
  view: GraphView
  setView: (view: GraphView) => void
}) {
  const { t } = useTranslation()
  const pickerId = useId()
  const [choose, setChoose] = useState(false)
  const [requests, setRequests] = useState<PageRequest[]>([{ ci: root.id, page: 1 }])
  const [selection, setSelection] = useState<GraphSelection>({ type: 'node', id: root.id })
  const [kind, setKind] = useState('')
  const showList = view !== 'diagram'
  const onUnavailable = useCallback(() => setView('fallback'), [setView])
  const result = useQueries({
    queries: requests.map(({ ci, page }) => ({
      queryKey: ['ci-topology-connections', orgId, ci, page, pageSize],
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchConnections(orgId, ci, page, signal),
    })),
    combine: collectPages,
  })
  const graph = useMemo(() => mergeNeighborhoods(root, result.records), [root, result.records])
  const nodesById = useMemo(() => new Map(graph.nodes.map(node => [node.id, node])), [graph.nodes])
  const edges = useMemo(() => graph.edges.map(edge => edge.kindBuiltin
    ? { ...edge, label: t(`modelTopology.kinds.${edge.kindKey}`, { defaultValue: edge.label }) } : edge), [graph.edges, t])
  const kinds = useMemo(() => [...new Map(edges.map(edge => [edge.kindId, edge.label]))]
    .sort((a, b) => a[1].localeCompare(b[1])), [edges])
  const visibleEdges = useMemo(() => kind ? edges.filter(edge => edge.kindId === kind) : edges, [edges, kind])
  const visibleNodes = useMemo(() => {
    if (!kind) return graph.nodes
    const visible = new Set([root.id, ...visibleEdges.flatMap(edge => [edge.source, edge.target])])
    return graph.nodes.filter(node => visible.has(node.id))
  }, [graph.nodes, kind, root.id, visibleEdges])
  const diagram = useMemo<Diagram>(() => ({
    layout: 'neighbors',
    focus: root.id,
    nodes: visibleNodes.map(node => ({
      id: node.id,
      name: nodeName(node),
      icon: node.ci_type_key ?? undefined,
      subtitle: node.ci_type_name ?? undefined,
    })),
    edges: visibleEdges,
  }), [root.id, visibleNodes, visibleEdges])
  const pickedEdge = selection.type === 'edge' ? visibleEdges.find(edge => edge.id === selection.id) : undefined
  const pickedNode = pickedEdge ? undefined : visibleNodes.find(node => node.id === selection.id) ?? nodesById.get(root.id)!
  const effectiveSelection: GraphSelection = pickedEdge ? selection : { type: 'node', id: pickedNode!.id }
  const currentPages = requests.flatMap((request, index) =>
    request.ci === pickedNode?.id ? [{ ...result.pages[index], page: request.page }] : [])
  const last = currentPages[currentPages.length - 1]
  const total = last?.meta?.total
  const loaded = currentPages.reduce((sum, page) => sum + page.count, 0)
  const NextIcon = pickedNode ? nodeIcon(pickedNode.ci_type_key ?? undefined) : Network
  function filterKind(value: string) {
    setKind(value)
    if (!value || selection.id === root.id) return
    const staysVisible = edges.some(edge => edge.kindId === value &&
      (selection.type === 'edge' ? edge.id === selection.id : edge.source === selection.id || edge.target === selection.id))
    if (!staysVisible) setSelection({ type: 'node', id: root.id })
  }
  function requestPage(ci: string, page: number) {
    setRequests(current => current.some(request => request.ci === ci && request.page === page)
      ? current : [...current, { ci, page }])
  }

  const rootPage = result.pages[0]
  return <section className="panel ci-rel-panel" aria-label={t('ciTopology.graphOverview', { name: nodeName(root) })}>
    <header className="panel-heading ci-rel-heading">
      <div className="min-w-0"><h2 className="panel-title">{t('ciTopology.graphOverview', { name: nodeName(root) })}</h2>
        {rootPage.meta && <p className="panel-caption" aria-live="polite">{t('ciTopology.visibleCounts', { nodes: visibleNodes.length, edges: visibleEdges.length })}</p>}</div>
      <div className="ci-rel-tools">
        <Button size="sm" type="button" aria-expanded={choose} aria-controls={choose ? pickerId : undefined} onClick={() => setChoose(!choose)}>
          <Search size={15} />{t('ciTopology.changeFocus')}</Button>
        <SelectField size="sm" value={kind} onValueChange={filterKind}
          aria-label={t('ciTopology.kindFilter')} items={[{ value: '', label: t('ciTopology.allKinds') },
            ...kinds.map(([value, label]) => ({ value, label }))]} />
        <div className="segmented-control" role="group" aria-label={t('topology.view')}>
          <button type="button" className="segment" aria-pressed={!showList} onClick={() => setView('diagram')}>
            <Network size={15} aria-hidden="true" />{t('ciTopology.showDiagram')}</button>
          <button type="button" className="segment" aria-pressed={showList} onClick={() => { if (!showList) setView('list') }}>
            <List size={15} aria-hidden="true" />{t('ciTopology.showList')}</button>
        </div>
      </div>
    </header>
    {choose && <div id={pickerId} className="border-b border-edge"><RootPicker orgId={orgId} onFocus={id => { setChoose(false); onFocus(id) }} /></div>}
    {result.pages.map((page, i) => page.failed && <div role="alert" className="ci-rel-message" key={requests[i].ci + '/' + requests[i].page}>
      {t('ciTopology.failedPage', { name: nodeName(nodesById.get(requests[i].ci) ?? root) })}
      <Button size="sm" type="button" onClick={() => page.retry()}>{t('modelTopology.retry')}</Button>
    </div>)}
    <div className="ci-rel-body">
      <div className="ci-rel-main">
        {view === 'fallback' && <div role="status" className="ci-rel-message">{t('ciTopology.listFallback')}
          <Button type="button" size="sm" onClick={() => setView('diagram')}>{t('modelTopology.retry')}</Button>
        </div>}
        {rootPage.pending ? <div className="skeleton min-h-52" role="status" aria-label={t('modelTopology.loading')} />
          : !rootPage.meta ? null : showList ? visibleEdges.length > 0
            ? <RelationsTable edges={visibleEdges} nodes={nodesById} selection={effectiveSelection} onSelect={setSelection} />
            : <p className="empty-state">{t(kind ? 'ciTopology.noMatching' : 'modelTopology.noInstanceLinks')}</p>
          : <>
            <RelationshipGraph diagram={diagram} label={t('ciTopology.showDiagram')} selection={effectiveSelection.id}
              onSelect={id => setSelection({ type: 'node', id })} onEdgeSelect={id => setSelection({ type: 'edge', id })}
              onUnavailable={onUnavailable} />
            {visibleEdges.length === 0 && <p className="ci-rel-message">{t(kind ? 'ciTopology.noMatching' : 'modelTopology.noInstanceLinks')}</p>}
          </>}
      </div>
      <aside className="ci-rel-inspector" aria-label={t(pickedNode ? 'ciTopology.nodeDetails' : 'ciTopology.edgeDetails')}>
        <div className="ci-rel-inspector-heading" aria-live="polite">
          <span className="ci-rel-icon"><NextIcon size={20} aria-hidden="true" /></span>
          <div className="min-w-0"><p>{t(pickedNode ? 'ciTopology.nodeDetails' : 'ciTopology.edgeDetails')}</p>
            <h3>{pickedNode ? nodeName(pickedNode) : pickedEdge?.label}</h3></div>
        </div>
        {pickedNode && <>
          <dl className="ci-rel-properties">
            <div><dt>{t('cmdb.ciType')}</dt><dd>{pickedNode.ci_type_name || '—'}</dd></div>
            <div><dt>{t('cmdb.lifecycle')}</dt><dd>{t(`lifecycle.${pickedNode.lifecycle_state}`, { defaultValue: pickedNode.lifecycle_state })}</dd></div>
            <div><dt>{t('cmdb.region')}</dt><dd>{pickedNode.cloud_region || '—'}</dd></div>
          </dl>
          <div className="ci-rel-actions">
            {!last && <Button type="button" size="sm" variant="primary" onClick={() => requestPage(pickedNode.id, 1)}>
              <GitFork size={15} />{t('ciTopology.expand')}</Button>}
            {last?.pending && <span role="status" className="text-muted">{t('modelTopology.loading')}</span>}
            {last?.meta && last.page < last.meta.total_pages && <Button type="button" size="sm"
              onClick={() => requestPage(pickedNode.id, last.page + 1)}>{t('ciTopology.loadMore')}</Button>}
            {pickedNode.id !== root.id && <Button type="button" size="sm" onClick={() => onFocus(pickedNode.id)}>
              <Focus size={15} />{t('ciTopology.refocus')}</Button>}
            {total !== undefined && <p role="status" className="text-muted">{t('ciTopology.progress', { loaded, total })}</p>}
          </div>
        </>}
        {pickedEdge && <>
          <div className="ci-rel-path">
            <button type="button" className="ci-rel-link" onClick={() => setSelection({ type: 'node', id: pickedEdge.source })}>
              {nodeName(nodesById.get(pickedEdge.source)!)}</button>
            <span>{pickedEdge.directed ? <ArrowRight size={14} aria-hidden="true" /> : <Minus size={14} aria-hidden="true" />}
              {pickedEdge.label}</span>
            <button type="button" className="ci-rel-link" onClick={() => setSelection({ type: 'node', id: pickedEdge.target })}>
              {nodeName(nodesById.get(pickedEdge.target)!)}</button>
          </div>
          <dl className="ci-rel-properties"><div><dt>{t('modelTopology.relation')}</dt>
            <dd>{t(pickedEdge.directed ? 'modelTopology.directed' : 'modelTopology.symmetric')}</dd></div>
            <div><dt>{t('ciTopology.origin')}</dt>
              <dd>{t(`ciTopology.origin.${pickedEdge.origin}`, { defaultValue: pickedEdge.origin })}</dd></div></dl>
          {pickedEdge.kindKey === 'registered_backend' && <NetworkEvidence orgId={orgId} edgeId={pickedEdge.id} />}
          <RelationEvidenceList evidence={pickedEdge.evidence} />
        </>}
      </aside>
    </div>
  </section>
}

export default function RelationExplorer({ orgId }: { orgId: string }) {
  const { t } = useTranslation()
  const [view, setView] = useState<GraphView>('diagram')
  const [params, setParams] = useSearchParams()
  const rootId = params.get('ci') ?? ''
  const detail = useQuery({
    queryKey: ['ci-topology-root', orgId, rootId],
    enabled: !!rootId,
    retry: false,
    queryFn: async ({ signal }) => (await api.get<{ data: RelationNode }>(
      `/orgs/${orgId}/cis/${encodeURIComponent(rootId)}`, { signal },
    )).data.data,
  })
  function focus(id: string) {
    setParams(prev => {
      const next = new URLSearchParams(prev)
      next.set('ci', id)
      next.set('view', 'graph')
      return next
    }, { preventScrollReset: true })
  }
  return <div className="ci-rel-explorer">
    {(!rootId || detail.isError) && <section className="panel"><RootPicker orgId={orgId} onFocus={focus} /></section>}
    {rootId && (detail.isPending ? <div className="skeleton min-h-52" role="status" aria-label={t('modelTopology.loadingInstance')} />
      : detail.isError ? <div className="panel ci-rel-message" role="alert">{t('modelTopology.instanceUnavailable')}
        <Button size="sm" onClick={() => detail.refetch()}>{t('modelTopology.retry')}</Button></div>
      : <Neighborhood key={orgId + '/' + rootId} orgId={orgId} root={detail.data} onFocus={focus} view={view} setView={setView} />)}
  </div>
}
