import { ImpactLink } from './ImpactLink'
import { Button } from '@cloudflare/kumo/components/button'
import { Combobox } from '@cloudflare/kumo/components/combobox'
import { Input } from '@cloudflare/kumo/components/input'
import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { topologyError } from './topologyError'
import { ArrowRight, Box, ChevronDown, ChevronRight, GitBranch, Network, Workflow } from 'lucide-react'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import PaginationBar from '../../components/PaginationBar'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import api from '../../lib/api'
import { typeLabel } from '../../lib/modelTopology'
import { catalogLabel } from '../service-catalog/types'
import { CompactTopology } from './CompactTopology'
import { RelationshipGraph } from './RelationshipGraph'
import { overviewGraph } from './overviewGraph'
import { dimensions, type Dimension, type SubjectOption } from './perspective'
import { nodeIcon, type Diagram } from './topologyTypes'
import { PathEvidence } from './PathEvidence'
import { dependencyOptions } from './dependencyOptions'
import './perspective.css'

type Params = {
  orgId: string
  params: URLSearchParams
  change: (values: Record<string, string | undefined>) => void
  compact: boolean
}
const directions = ['downstream', 'upstream', 'both'] as const
const distances = ['all', 'direct', 'indirect'] as const
const depths = ['0', '1', '2', '3', '4'] as const
const clearFilters = { ciType: undefined, distance: undefined, match: undefined, resultPage: undefined, pathCI: undefined }
const ciLink = (id: string) => `/ci-topology?view=graph&ci=${encodeURIComponent(id)}`

function choice<T extends string>(choices: readonly T[], input: string | null, fallback: T): T {
  return choices.find(value => value === input) ?? fallback
}

export function DependencyPerspective({ orgId, params, change, compact }: Params) {
  const { t } = useTranslation()
  const by = choice(dimensions, params.get('by'), 'service')
  const subject = params.get('subject') || ''
  const direction = choice(directions, params.get('direction'), 'downstream')
  const hops = choice(depths, params.get('hops'), '2')
  const subjects = useQuery({
    queryKey: ['cmdb-perspective-subjects', orgId, by],
    queryFn: async ({ signal }) => (await api.get<{ data: SubjectOption[] }>(`/orgs/${orgId}/cmdb/relationship-overview/subjects`, {
      params: { by }, signal,
    })).data.data,
  })
  const options = subjects.data ?? []
  const selected = options.find(o => o.id === subject)
  const suggestions = [...options].filter(o => o.deployments > 0).sort((a, b) => b.deployments - a.deployments).slice(0, 4)
  const chooseSubject = (id?: string) => change({ ...clearFilters, subject: id })
  return <div className="dependency-perspective">
    <div className="perspective-controls">
      <SelectField label={t('perspective.dimension')} value={by}
        items={dimensions.map(value => ({ value, label: t(`perspective.by.${value}`) }))}
        onValueChange={value => change({ ...clearFilters, by: value, subject: undefined })} />
      <div className="perspective-picker"><Combobox<SubjectOption> key={by} items={options} value={selected ?? null}
        label={t('perspective.subject')} itemToStringLabel={catalogLabel} isItemEqualToValue={(a, b) => a.id === b.id}
        onValueChange={value => chooseSubject(value?.id)} disabled={subjects.isPending || subjects.isError}>
        <Combobox.TriggerInput placeholder={t('catalog.searchPlaceholder')} clearLabel={t('perspective.clearSubject')} showOptionsLabel={t('perspective.options')} />
        <Combobox.Content><Combobox.Empty>{t('perspective.noOptions')}</Combobox.Empty>
          <Combobox.List>{(item: SubjectOption) => <Combobox.Item key={item.id} value={item}>
            <span className="perspective-option"><span>{catalogLabel(item)}</span><small>{t('perspective.deploymentCount', { count: item.deployments })}</small></span>
          </Combobox.Item>}</Combobox.List>
        </Combobox.Content>
      </Combobox></div>
      <SelectField label={t('perspective.direction')} value={direction} items={directions.map(value => ({
        value, label: t(`perspective.${compact ? 'short.' : ''}${value}`),
      }))}
        onValueChange={value => change({ direction: value, resultPage: undefined, pathCI: undefined })} />
      <SelectField label={t('network.mode')} value={params.get('network_mode')==='forwarding'?'forwarding':'raw'}
        items={[{value:'raw',label:t('network.raw')},{value:'forwarding',label:t('network.configured')}]}
        onValueChange={value=>change({network_mode:value==='forwarding'?value:undefined,resultPage:undefined,pathCI:undefined})}/>
      <SelectField label={t('perspective.depth')} value={hops} items={depths.map(value => ({ value, label: t('perspective.hops', { count: Number(value) }) }))}
        onValueChange={value => change({ hops: value, resultPage: undefined, pathCI: undefined })} />
    </div>
    {subjects.isError && <ReportQueryState query={subjects} errorMessage={t('perspective.subjectsFailed')}>{null}</ReportQueryState>}
    {subject ? <DependencyResults key={[orgId, by, subject, direction, hops].join('/')} {...{ orgId, params, change, compact, by, subject, direction, hops }} />
      : !subjects.isError && <ReportQueryState query={subjects}><div className="perspective-start">
        <span className="perspective-start-icon"><Workflow size={25} /></span>
        <h2>{t(options.length ? 'perspective.choose' : 'perspective.noOptions')}</h2>
        {options.length > 0 && <p>{t('perspective.chooseHint')}</p>}
        {suggestions.length > 0 && <div className="perspective-suggestions">{suggestions.map(o => <button key={o.id} onClick={() => chooseSubject(o.id)}>
          <span>{o.name}</span><ChevronRight size={14} /></button>)}</div>}
      </div></ReportQueryState>}
  </div>
}

interface Scope { by: Dimension; subject: string; direction: string; hops: string }
export function DependencyResults({ orgId, params, change, compact, by, subject, direction, hops }: Params & Scope) {
  const { t, i18n } = useTranslation()
  const type = params.get('ciType') || ''
  const search = params.get('match') || ''
  const term = search.trim()
  const [settledSearch, setSettledSearch] = useState(term)
  useEffect(() => {
    if (!term) { setSettledSearch(''); return }
    const timeout = window.setTimeout(() => setSettledSearch(term), 220)
    return () => window.clearTimeout(timeout)
  }, [term])
  const querySearch = term ? settledSearch : ''
  const distance = choice(distances, params.get('distance'), 'all')
  const rawPage = Number(params.get('resultPage'))
  const page = Number.isSafeInteger(rawPage) && rawPage > 0 ? rawPage : 1
  const perPage = Number(choice(['20', '50', '100'], params.get('perPage'), '20'))
  const open = params.get('pathCI')
  const spatial = params.get('view') === '3d'
  const [fallback, setFallback] = useState(false)
  const onUnavailable = useCallback(() => setFallback(true), [])
  const query = useQuery({
    ...dependencyOptions({ orgId, by, subject, direction, hops, type, distance, search: querySearch, page, perPage, networkMode: params.get('network_mode') === 'forwarding' ? 'forwarding' : undefined }),
    // This observer is keyed by environment and traversal scope; only result filters share a diagram.
    placeholderData: keepPreviousData,
  })
  const report = query.data?.data
  const meta = query.data?.meta
  const graph = useMemo(() => overviewGraph(undefined, report, false, t, i18n.language), [report, t, i18n.language])
  const diagram: Diagram = useMemo(() => ({
    layout: 'global', edges: graph.edges,
    nodes: graph.nodes.map(n => n.id === 'services' ? { ...n, name: t('perspective.deployments'), subtitle: t('perspective.deploymentCount', { count: report?.services }) } : n),
  }), [graph, report?.services, t])
  function filter(values: Record<string, string | undefined>) {
    change({ resultPage: undefined, pathCI: undefined, ...values })
  }
  function pickType(id: string) {
    if (id === 'services') filter({ ciType: undefined, distance: 'direct' })
    else filter({ ciType: id === type ? undefined : id })
  }
  const number = (n: number) => n.toLocaleString(i18n.language)
  return <ReportQueryState query={query} errorMessage={t(topologyError(query.error))}>
    {report && meta && <>
      <header className="perspective-summary">
        <div className="perspective-identity"><span className="perspective-start-icon"><GitBranch size={23} /></span>
          <div><p>{t(`perspective.by.${by}`)}</p><h2>{report.subject.name}</h2></div></div>
        <dl>{([['deployments', report.services], ['directCI', report.direct], ['indirectCI', report.total_cis - report.direct]] as const).map(([key, value]) =>
          <div key={key}><dt>{t(`perspective.${key}`)}</dt><dd>{number(value)}</dd></div>)}</dl>
      </header>
      {report.total_cis === 0 ? <div className="perspective-start"><Workflow size={24} /><p>{t(report.services ? 'perspective.noBindings' : 'perspective.noDeployments')}</p></div> : <>
        <div className="perspective-map-heading">
          <h3>{t('perspective.map')}</h3>
          <div className="segmented-control" role="group" aria-label={t('topology.view')}>
            <button className="segment" aria-pressed={!spatial} onClick={() => { setFallback(false); change({ view: undefined }) }}><Network size={14} />{t(compact ? 'topology.grouped' : 'topology.flat')}</button>
            <button className="segment" aria-pressed={spatial} onClick={() => { setFallback(false); change({ view: '3d' }) }}><Box size={14} />3D</button>
          </div>
        </div>
        <div className="perspective-map" data-dense={diagram.nodes.length > 6}>
          {fallback || (compact && !spatial) ? <CompactTopology diagram={diagram} label={t('perspective.map')} selected={type}
            onPick={id => pickType(graph.edges.find(e => e.id === id)?.target ?? id)} />
            : <RelationshipGraph diagram={diagram} label={t('perspective.map')} selection={type} onSelect={pickType} spatial={spatial} onUnavailable={onUnavailable} />}
        </div>
        <section className="perspective-results" aria-labelledby="perspective-results-title">
          <header><h3 id="perspective-results-title">{t('perspective.results')}</h3>
            {(type || distance !== 'all' || search) && <Button size="sm" variant="ghost" onClick={() => change(clearFilters)}>{t('perspective.clearFilters')}</Button>}</header>
          <div className="perspective-filters">
            <Input type="search" label={t('perspective.searchCI')} placeholder={t('perspective.searchHint')} value={search} onChange={e => filter({ match: e.target.value })} />
            <SelectField label={t('perspective.type')} value={type} onValueChange={value => filter({ ciType: value })}
              items={[{ value: '', label: t('catalog.all') }, ...report.nodes.map(n => ({ value: n.id, label: typeLabel(n, t) })),
                ...(type && !graph.byId.has(type) ? [{ value: type, label: t('perspective.absentType') }] : [])]} />
            <SelectField label={t('perspective.distance')} value={distance} onValueChange={value => filter({ distance: value })}
              items={distances.map(value => ({ value, label: t(value === 'all' ? 'catalog.all' : `perspective.${value}CI`) }))} />
          </div>
          {query.isPlaceholderData || querySearch !== term ? <div className="skeleton h-20" role="status" aria-label={t('common.loading')} />
            : <>{report.items.length > 0 ? <ul className="perspective-items">{report.items.map(ci => {
              const node = graph.byId.get(ci.ci_type_id)
              const Icon = nodeIcon(node?.icon)
              const expanded = open === ci.id
              return <li key={ci.id}><div className="perspective-row">
                <span className="topology-glyph" data-family={node?.family}><Icon size={17} /></span>
                <div className="perspective-ci"><Link to={ciLink(ci.id)}>{ci.name}</Link><small>{node?.name} · <ImpactLink id={ci.id} name={ci.name} orgId={orgId}/></small></div>
                <span className="perspective-distance" data-direct={ci.depth === 0}>{t(ci.depth ? 'perspective.hops' : 'perspective.direct', { count: ci.depth })}</span>
                <button type="button" className="perspective-path-toggle" aria-expanded={expanded} aria-label={t('perspective.pathFor', { name: ci.name })}
                  onClick={() => change({ pathCI: expanded ? undefined : ci.id })}>{t('perspective.path')}{expanded ? <ChevronDown size={15} /> : <ChevronRight size={15} />}</button>
              </div>{expanded && <PathEvidence path={ci.path} resourceId={ci.cloud_resource_id} />}</li>
            })}</ul> : <p className="model-notice" role="status">{t(meta.total > 0 ? 'perspective.emptyPage' : 'perspective.noMatches')}</p>}
              {page > 1 && !report.items.length ? <Button size="sm" onClick={() => filter({ resultPage: undefined })}>{t('perspective.firstPage')} <ArrowRight size={14} /></Button>
                : meta.total > 0 && <PaginationBar total={meta.total} page={page} totalPages={meta.total_pages} perPage={perPage}
                    onPageChange={p => change({ resultPage: String(p), pathCI: undefined })} onPerPageChange={n => filter({ perPage: String(n) })} />}
            </>}
        </section>
      </>}
    </>}
  </ReportQueryState>
}
