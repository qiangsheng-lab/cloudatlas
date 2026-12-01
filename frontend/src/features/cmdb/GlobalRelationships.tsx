import { BusinessViews } from './BusinessViews'
import { Button } from '@cloudflare/kumo/components/button'
import { InputGroup } from '@cloudflare/kumo/components/input-group'
import { useQuery, type UseQueryResult } from '@tanstack/react-query'
import { ArrowDown, Box, ChevronDown, GitFork, Layers, Network, Search, Shapes } from 'lucide-react'
import { useCallback, useDeferredValue, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { PageTabs } from '../../components/shared/PageTabs'
import api from '../../lib/api'
import type { ModelGraph } from '../../lib/modelTopology'
import type { Organization } from '../../types'
import { overviewGraph } from './overviewGraph'
import { RelationshipGraph } from './RelationshipGraph'
import { CompactTopology } from './CompactTopology'
import { DependencyPerspective } from './DependencyPerspective'
import { NodeLabel, RelationshipIndex, typeLink } from './RelationshipIndex'
import type { Diagram, RecordedOverview } from './topologyTypes'
import { useOverviewParams } from './useOverviewParams'
import './overview.css'

export function GlobalRelationships({ org, models }: { org: Organization; models: UseQueryResult<ModelGraph, Error> }) {
  const { t, i18n } = useTranslation()
  const { params, change } = useOverviewParams()
  const search = params.get('find') ?? ''
  const definitions = params.get('layer') === 'model'
  const perspective = params.get('layer') === 'perspective'
  const spatial = params.get('view') === '3d'
  const picked = params.get('selected') ?? ''
  const channelParam = params.get('origin') ?? ''
  const channel = ['association', 'service', 'parent'].includes(channelParam) ? channelParam : 'all'
  const panel = useRef<HTMLElement>(null)
  const [compact, setCompact] = useState(() => window.innerWidth < 700)
  useLayoutEffect(() => {
    if (!panel.current) return
    const el = panel.current
    const measure = () => { if (el.clientWidth > 0) setCompact(el.clientWidth < 620) }
    const observer = new ResizeObserver(measure)
    observer.observe(el); measure()
    return () => observer.disconnect()
  }, [])
  const term = useDeferredValue(search.trim().toLocaleLowerCase(i18n.language))
  const [failed, setFailed] = useState(false)
  const fallback = useCallback(() => setFailed(true), [])
  const recorded = useQuery({
    queryKey: ['cmdb-relationship-overview', org.id],
    enabled: !perspective,
    queryFn: async ({ signal }) => {
      const result = (await api.get<{ data: RecordedOverview }>(`/orgs/${org.id}/cmdb/relationship-overview`, { signal })).data.data
      if (!Array.isArray(result?.nodes) || !Array.isArray(result.groups)) throw new Error('Invalid relationship overview')
      return result
    },
  })
  const data = useMemo(() => overviewGraph(models.data, recorded.data, definitions, t, i18n.language),
    [models.data, recorded.data, definitions, t, i18n.language])
  const visible = useMemo(() => {
    const matches = (s: string) => s.toLocaleLowerCase(i18n.language).includes(term)
    const matched = new Set(data.nodes.filter(n => matches(n.name) || matches(n.icon ?? '')).map(n => n.id))
    const edges = data.edges.filter(e => (definitions || channel === 'all' || e.channel === channel)
      && (!term || matched.has(e.source) || matched.has(e.target) || matches(e.label)))
    const endpoints = new Set(edges.flatMap(e => [e.source, e.target]))
    const diagram: Diagram = { layout: 'global', nodes: data.nodes.filter(n => endpoints.has(n.id)), edges }
    return { diagram, edges, isolated: data.isolated.filter(n => (definitions || channel === 'all') && (!term || matched.has(n.id))) }
  }, [data, term, i18n.language, definitions, channel])
  const selectedNode = [...visible.diagram.nodes, ...visible.isolated].find(n => n.id === picked)
  const selectedEdge = visible.edges.find(e => e.id === picked)
  const selected = selectedNode?.id ?? selectedEdge?.id
  const assets = recorded.data?.nodes.reduce((n, type) => n + type.ci_count, 0)
  const totals = useMemo(() => {
    const result: Record<string, number> = { all: 0, service: 0, parent: 0, association: 0 }
    for (const group of recorded.data?.groups ?? []) { result.all += group.count; result[group.channel] += group.count }
    return result
  }, [recorded.data])
  const nf = (n: number) => n.toLocaleString(i18n.language)
  const current = definitions ? models : recorded
  const ready = current.isSuccess
  const setPicked = (id: string) => change({ selected: id, linksPage: undefined })
  const pageNumber = Number(params.get('linksPage'))
  const page = Number.isSafeInteger(pageNumber) && pageNumber > 0 ? pageNumber : 1
  function changeLayer(value: 'recorded' | 'model' | 'perspective') {
    setFailed(false)
    change({ layer: value === 'recorded' ? undefined : value, selected: undefined, linksPage: undefined, origin: undefined, find: undefined })
  }
  function jumpToIndex() {
    const heading = document.getElementById('topology-index-heading')
    heading?.focus({ preventScroll: true })
    heading?.scrollIntoView({ block: 'start' })
  }
  const families = [...new Set(visible.diagram.nodes.map(n => n.family ?? 'other'))]
  return <div className="topology-overview">
    <header className="topology-heading">
      <div><div className="topology-title-line"><h1 className="page-title">{t('topology.title')}</h1>
        <span className="topology-environment"><Layers size={14} />{org.name}</span></div><p>{t(perspective ? 'perspective.subtitle' : 'topology.subtitle')}</p></div>
    </header>
    {!perspective && <dl className="topology-metrics">
      <div><dt>{t('topology.assets')}</dt><dd>{assets !== undefined ? nf(assets) : '—'}</dd></div>
      <div><dt>{t('topology.services')}</dt><dd>{recorded.data ? nf(recorded.data.services) : '—'}</dd></div>
      <div><dt>{t('topology.connections')}</dt><dd>{recorded.data ? nf(totals.all) : '—'}</dd></div>
    </dl>}
    <section ref={panel} className="topology-map panel" aria-label={t('topology.map')}>
      <div className="topology-map-bar">
        <PageTabs value={perspective ? 'perspective' : definitions ? 'model' : 'recorded'} onValueChange={changeLayer}
          tabs={[{ value: 'recorded', label: t('topology.recorded') }, { value: 'perspective', label: t('perspective.tab') }, { value: 'model', label: t('topology.model') }]} />
        {!perspective && <div className="topology-map-tools">
          <InputGroup><InputGroup.Addon><Search size={15} /></InputGroup.Addon>
            <InputGroup.Input type="search" aria-label={t('topology.search')} placeholder={t('topology.search')} value={search}
              onChange={e => change({ find: e.currentTarget.value, selected: undefined, linksPage: undefined })} /></InputGroup>
          <div className="segmented-control" role="group" aria-label={t('topology.view')}>
            <button className="segment" aria-pressed={!spatial} onClick={() => { setFailed(false); change({ view: undefined }) }}><Network size={14} />{t(compact ? 'topology.grouped' : 'topology.flat')}</button>
            <button className="segment" aria-pressed={spatial} onClick={() => { setFailed(false); change({ view: '3d' }) }}><Box size={14} />3D</button>
          </div>
        </div>}
      </div>
      {perspective ? <DependencyPerspective orgId={org.id} params={params} change={change} compact={compact} />
        : current.isError ? <div className="topology-state" role="alert"><Network /><p>{t(definitions ? 'modelTopology.loadFailed' : 'topology.loadFailed')}</p><Button onClick={() => current.refetch()}>{t('modelTopology.retry')}</Button></div>
        : !ready ? <div className="skeleton h-80" role="status" aria-label={t('modelTopology.loading')} />
        : <>
          {!definitions && <div className="topology-channel-bar" role="group" aria-label={t('topology.channel')}>
            {['all', 'association', 'service', 'parent'].map(key => <button type="button" key={key} data-channel={key} aria-pressed={channel === key}
              onClick={() => change({ origin: key === 'all' ? undefined : key, selected: undefined, linksPage: undefined })}>
              {key !== 'all' && <i aria-hidden="true" />}{t(`topology.channel.${key}`)} <b>{nf(totals[key])}</b>
            </button>)}
          </div>}
          {visible.diagram.edges.length > 0 && !failed ? compact && !spatial
            ? <CompactTopology diagram={visible.diagram} selected={selected} onPick={setPicked} />
            : <RelationshipGraph diagram={visible.diagram} label={t('topology.map')} spatial={spatial}
                selection={selected} onSelect={setPicked} onEdgeSelect={setPicked} onUnavailable={fallback} />
            : <div className="topology-state"><GitFork size={28} /><p>{t(failed ? 'topology.graphFailed' : term || channel !== 'all' ? 'topology.noMatches' : definitions ? 'modelTopology.noDefinitions' : 'topology.noRecords')}</p>
              {failed && <Button size="sm" onClick={() => setFailed(false)}>{t('modelTopology.retry')}</Button>}</div>}
          <div className="topology-legend">
            {selectedEdge ? <div className="topology-selection"><strong>{data.byId.get(selectedEdge.source)?.name}</strong>
              <span>{selectedEdge.label} {selectedEdge.directed ? '→' : '↔'}</span><strong>{data.byId.get(selectedEdge.target)?.name}</strong>
              {selectedEdge.count !== undefined && <span>{t('topology.linkCount', { count: selectedEdge.count, value: nf(selectedEdge.count) })}</span>}</div>
              : selectedNode ? <div className="topology-selection"><NodeLabel node={selectedNode}/><span>{selectedNode.subtitle}</span></div>
              : <div className="topology-families">{families.map(family => <span data-family={family} key={family}><i />{t(`topology.family.${family}`)}</span>)}</div>}
            {selected ? <button className="text-link" onClick={jumpToIndex}>{t('topology.details')} <ArrowDown size={13} /></button>
              : <span>{t('topology.groupCount', { count: visible.edges.length, value: nf(visible.edges.length) })}</span>}
          </div>
          {visible.isolated.length > 0 && <details key={term ? 'matching' : 'all'} open={term ? true : undefined} className="topology-isolates"><summary><Shapes size={15} />
            {t('topology.isolated', { value: nf(visible.isolated.length) })}<ChevronDown size={14} /></summary>
            <div>{visible.isolated.map(n => <Link to={typeLink(n.id)} key={n.id}><NodeLabel node={n} /><small>{n.subtitle}</small></Link>)}</div>
          </details>}
        </>}
    </section>
    {perspective && <BusinessViews orgId={org.id} />}
    {!perspective && ready && <RelationshipIndex orgId={org.id} byId={data.byId} edges={visible.edges} selected={selected} definitions={definitions}
      page={page} onPage={p => change({ linksPage: p > 1 ? String(p) : undefined })}
      onPick={setPicked} onClear={() => setPicked('')} />}
  </div>
}
