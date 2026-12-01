import { ResourceScopeNotice } from '../features/cmdb/ResourceScopeNotice'
import { Table } from '@cloudflare/kumo/components/table'
import { Select } from '@cloudflare/kumo/components/select'
import { Button } from '@cloudflare/kumo/components/button'
import { SelectField } from '../components/shared/SelectField'
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useSearchParams } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import {
  ArrowDown, ArrowLeft, ArrowLeftRight, ArrowRight, Box, List, Workflow,
} from 'lucide-react'
import api from '../lib/api'
import { defaultModel, modelComponent, relationLabel, typeLabel, type ModelEdge, type ModelGraph, type ModelType } from '../lib/modelTopology'
import { useOrgStore } from '../store/orgStore'
import type { CI, Organization } from '../types'
import { ModelInstances } from './ModelInstances'
import { RelationshipGraph } from '../features/cmdb/RelationshipGraph'
import { GlobalRelationships } from '../features/cmdb/GlobalRelationships'
import { nodeIcon, typeFamily, type Diagram } from '../features/cmdb/topologyTypes'
import './modelTopology.css'

function TypeButton({ node, selected, onSelect }: { node: ModelType; selected: boolean; onSelect: (id: string) => void }) {
  const { t, i18n } = useTranslation()
  const Icon = nodeIcon(node.is_builtin ? node.name : undefined)
  return <button type="button" className="model-type-card" aria-pressed={selected} onClick={() => onSelect(node.id)}>
    <Icon size={21} aria-hidden="true" />
    <span className="model-type-name">{typeLabel(node, t)}</span>
    <span className="model-type-count">{t('modelTopology.instances', { count: node.ci_count, value: node.ci_count.toLocaleString(i18n.language) })}</span>
  </button>
}

function Connector({ edge, reverse = false }: { edge: ModelEdge; reverse?: boolean }) {
  const { t } = useTranslation()
  const Arrow = !edge.directed ? ArrowLeftRight : reverse ? ArrowLeft : ArrowRight
  return <div className="model-connector">
    <span>{relationLabel(edge, t)}</span>
    <Arrow size={25} role="img" aria-label={t(!edge.directed ? 'modelTopology.symmetric' : reverse ? 'modelTopology.reverse' : 'modelTopology.directed')} />
    <small>{t(`modelTopology.cardinality.${edge.cardinality}`, { defaultValue: edge.cardinality })}</small>
  </div>
}

function ModelConnections({ edges, nodes, onSelect }: {
  edges: ModelEdge[]; nodes: Map<string, ModelType>; onSelect: (id: string) => void
}) {
  const { t, i18n } = useTranslation()
  const ordered = [...edges].sort((a, b) => {
    const label = (edge: ModelEdge) => [typeLabel(nodes.get(edge.source)!, t), relationLabel(edge, t), typeLabel(nodes.get(edge.target)!, t)].join(' ')
    return label(a).localeCompare(label(b), i18n.language) || a.id.localeCompare(b.id)
  })
  return <Table className="model-relations-table">
    <caption className="sr-only">{t('modelTopology.definedRelations')}</caption>
    <Table.Header variant="compact"><Table.Row><th scope="col">{t('modelTopology.sourceType')}</th><th scope="col">{t('modelTopology.relation')}</th><th scope="col">{t('modelTopology.targetType')}</th></Table.Row></Table.Header>
    <Table.Body>{ordered.map(edge => {
      const Icon = edge.directed ? ArrowRight : ArrowLeftRight
      return <Table.Row key={edge.id}>
        <Table.Cell><button onClick={() => onSelect(edge.source)}>{typeLabel(nodes.get(edge.source)!, t)}</button></Table.Cell>
        <Table.Cell><span className="model-inline-verb">{relationLabel(edge, t)} <Icon size={16} role="img" aria-label={t(edge.directed ? 'modelTopology.directed' : 'modelTopology.symmetric')} /></span>
          <small>{t(`modelTopology.cardinality.${edge.cardinality}`, { defaultValue: edge.cardinality })}</small></Table.Cell>
        <Table.Cell><button onClick={() => onSelect(edge.target)}>{typeLabel(nodes.get(edge.target)!, t)}</button></Table.Cell>
      </Table.Row>
    })}</Table.Body>
  </Table>
}

function Explorer({ org, graph }: { org: Organization; graph: ModelGraph }) {
  const { t } = useTranslation()
  const [params, setParams] = useSearchParams()
  const view = params.get('view')
  const setView = useCallback((value: 'map' | 'all' | '3d') => setParams(previous => {
    const next = new URLSearchParams(previous)
    if (value === 'map') next.delete('view')
    else next.set('view', value)
    return next
  }, { replace: true, preventScrollReset: true }), [setParams])
  const all = view === 'all'
  const spatial = view === '3d'
  const [unavailable, setUnavailable] = useState(false)
  const fallback = useCallback(() => { setView('map'); setUnavailable(true) }, [setView])
  const requestedCi = params.get('ci')
  const detail = useQuery({
    queryKey: ['model-instance', org.id, requestedCi],
    enabled: !!requestedCi,
    retry: false,
    staleTime: 30_000,
    queryFn: async ({ signal }) => (await api.get<{ data: CI }>(`/orgs/${org.id}/cis/${encodeURIComponent(requestedCi!)}`, { signal })).data.data,
  })
  const nodes = useMemo(() => new Map(graph.nodes.map(n => [n.id, n])), [graph.nodes])
  const edges = useMemo(() => graph.edges.filter(e => nodes.has(e.source) && nodes.has(e.target)), [graph.edges, nodes])
  const focus = nodes.get(detail.data?.ci_type_id ?? params.get('type') ?? '') ?? defaultModel(graph)
  const component = useMemo(() => focus ? modelComponent(nodes, edges, focus) : null, [nodes, edges, focus])
  const scope = useMemo(() => {
    if (!focus || !component) return null
    const path = component.path.length > 0
    const links = path ? component.relations : component.relations.filter(e => e.source === focus.id || e.target === focus.id)
    const ids = path ? component.path.map(item => item.node.id) : [...new Set([focus.id, ...links.flatMap(e => [e.source, e.target])])]
    const diagram: Diagram = {
      focus: focus.id, layout: path ? 'path' : 'neighbors',
      nodes: ids.map(id => {
        const n = nodes.get(id)!
        return { id, name: typeLabel(n, t), icon: n.is_builtin ? n.name : undefined, family: typeFamily(n),
          subtitle: t('modelTopology.instances', { count: n.ci_count, value: n.ci_count.toLocaleString() }) }
      }),
      edges: links.map(e => ({ ...e, label: relationLabel(e, t), detail: t(`modelTopology.cardinality.${e.cardinality}`, { defaultValue: e.cardinality }) })),
    }
    return { links, diagram }
  }, [component, focus, nodes, t])
  function selectType(id: string) {
    setParams(spatial ? { type: id, view: '3d' } : { type: id }, { preventScrollReset: true })
  }
  if (!focus || !component || !scope) return <p className="model-notice">{t('modelTopology.noCiTypes')}</p>

  const groups = new Map<string, ModelType[]>()
  for (const node of nodes.values()) {
    const key = node.classification || 'other'
    const group = groups.get(key)
    if (group) group.push(node)
    else groups.set(key, [node])
  }
  const isContainerPath = !!component.path.length && component.path.every(({ node }) => node.is_builtin && node.name.startsWith('k8s_'))
  const { links: direct, diagram } = scope
  const countLabel = [t('modelTopology.typeTotal', { count: all ? nodes.size : diagram.nodes.length }),
    t('modelTopology.definitionTotal', { count: all ? edges.length : direct.length })].join(' · ')
  const hint = <figcaption><span>{t('modelTopology.pathHint')}</span>
    <a href="#model-assets-heading">{t('modelTopology.jumpToAssets', { type: typeLabel(focus, t) })} <ArrowDown size={14} aria-hidden="true" /></a></figcaption>

  return <>
    <section className="model-panel" aria-labelledby="model-map-heading">
      <header className="model-panel-header">
        <div className="min-w-0">
          <h2 id="model-map-heading" className="model-heading"><Workflow size={20} aria-hidden="true" />
            {t(all ? 'modelTopology.definedRelations' : isContainerPath ? 'modelTopology.containerPath' : 'modelTopology.typeRelations')}
          </h2>
          <p className="model-meta">{countLabel}</p>
        </div>
        <div className="model-tools">
          <SelectField
            aria-label={t('modelTopology.selectType')}
            className="max-w-72"
            value={focus.id}
            onValueChange={selectType}
            items={graph.nodes.map(node => ({ value: node.id, label: typeLabel(node, t) }))}
          >
            {[...groups].map(([key, types]) => (
              <Select.Group key={key}>
                <Select.GroupLabel>{t(`modelTopology.groups.${key}`, { defaultValue: key })}</Select.GroupLabel>
                {types.map(node => <Select.Option key={node.id} value={node.id}>{typeLabel(node, t)}</Select.Option>)}
              </Select.Group>
            ))}
          </SelectField>
          <Button type="button" aria-pressed={spatial} variant={spatial ? 'primary' : 'secondary'}
            onClick={() => { setUnavailable(false); setView(spatial ? 'map' : '3d') }}>
            <Box size={15} />{t('modelTopology.spatialView')}
          </Button>
          <Button type="button" aria-pressed={all} onClick={() => setView(all ? 'map' : 'all')}>
            {all ? <Workflow size={15} /> : <List size={15} />}
            {t(all ? 'modelTopology.showMap' : 'modelTopology.showAll')}
          </Button>
        </div>
      </header>
      {unavailable && <p className="model-notice" role="status">{t('modelTopology.spatialUnavailable')}</p>}
      {spatial && diagram.edges.length > 0 ? <div className="p-3">
        <RelationshipGraph key={focus.id} diagram={diagram} label={t('modelTopology.typeRelations')} onSelect={selectType} onUnavailable={fallback} />
        <a className="model-catalog-link" href="#model-assets-heading">{t('modelTopology.jumpToAssets', { type: typeLabel(focus, t) })}<ArrowDown size={14} /></a>
      </div> : all ? edges.length ? <ModelConnections edges={edges} nodes={nodes} onSelect={selectType} />
        : <p className="model-notice">{t('modelTopology.noDefinitions')}</p>
        : component.path.length ? <figure className="model-path-surface">
          <div className="model-path" aria-label={t('modelTopology.typeRelations')}>
            {component.path.map(({ node, edge }) => <Fragment key={node.id}>
                <TypeButton node={node} selected={node.id === focus.id} onSelect={selectType} />
                {edge && <Connector edge={edge} reverse={edge.source !== node.id} />}
              </Fragment>)}
          </div>
          {hint}
        </figure>
        : direct.length ? <figure className="model-path-surface">
          <ul className="model-branches">{direct.map(edge => <li key={edge.id} className="model-path">
            <TypeButton node={nodes.get(edge.source)!} selected={edge.source === focus.id} onSelect={selectType} />
            <Connector edge={edge} />
            <TypeButton node={nodes.get(edge.target)!} selected={edge.target === focus.id} onSelect={selectType} />
          </li>)}</ul>
          {hint}
        </figure>
        : <div className="model-isolated"><TypeButton node={focus} selected onSelect={selectType} />
          <p>{t('modelTopology.noTypeRelations', { type: typeLabel(focus, t) })}</p></div>}
    </section>

    {requestedCi && detail.isPending ? <p role="status" className="model-notice">{t('modelTopology.loadingInstance')}</p>
      : requestedCi && (detail.isError || !nodes.has(detail.data?.ci_type_id ?? '')) ? <div className="model-notice" role="alert">
        {t('modelTopology.instanceUnavailable')} <button className="text-accent" onClick={() => selectType(focus.id)}>{t('modelTopology.showInstances')}</button>
      </div>
      : <ModelInstances key={org.id + '/' + focus.id} org={org} model={focus} definitions={edges} types={nodes} requested={detail.data} spatial={spatial} onUnavailable={fallback} />}
  </>
}

export default function ModelTopology() {
  const { t } = useTranslation()
  const org = useOrgStore(s => s.currentOrg)
  const [params] = useSearchParams()
  const focused = ['ci', 'type', 'q', 'page'].some(key => params.has(key)) || params.get('view') === 'all'
  const lastOverview = useRef<{ org: string; search: string }>()
  useEffect(() => {
    if (!focused && org) lastOverview.current = { org: org.id, search: params.toString() }
  }, [focused, org, params])
  const graph = useQuery({
    queryKey: ['model-topology', org?.id],
    enabled: !!org && (!params.get('org') || params.get('org') === org.id) && (focused || params.get('layer') === 'model'),
    queryFn: async ({ signal }) => (await api.get<{ data: ModelGraph }>(`/orgs/${org!.id}/cmdb/model-topology`, { signal })).data.data,
  })
  if (org && params.get('org') && params.get('org') !== org.id) return <ResourceScopeNotice requested={params.get('org')!}/>
  if (!focused && org) return <GlobalRelationships key={org.id} org={org} models={graph} />
  return <div className="model-explorer">
    <header className="model-page-header">
      <div>{focused && <Link className="model-catalog-link mb-2" to={{ pathname: '/model-topology',
        search: lastOverview.current && lastOverview.current.org === org?.id ? lastOverview.current.search : '' }}><ArrowLeft size={14} />{t('topology.back')}</Link>}
        <h1 className="page-title">{t(focused ? 'modelTopology.title' : 'topology.title')}</h1><p>{t(focused ? 'modelTopology.subtitle' : 'topology.subtitle')}</p></div>
      {org?.workspace && <Link to="/services" className="model-catalog-link">{t('modelTopology.serviceCatalog')} <ArrowRight size={15} aria-hidden="true" /></Link>}
    </header>
    {!org ? <p className="model-notice">{t('modelTopology.pickWorkspace')}</p>
      : graph.isPending ? <p role="status" className="model-notice">{t('modelTopology.loading')}</p>
      : graph.isError ? <div role="alert" className="model-notice">{t('modelTopology.loadFailed')} <button className="text-accent" onClick={() => graph.refetch()}>{t('modelTopology.retry')}</button></div>
      : <Explorer key={org.id} org={org} graph={graph.data} />}
  </div>
}
