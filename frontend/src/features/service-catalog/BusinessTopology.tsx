import { ResourceScopeNotice } from '../cmdb/ResourceScopeNotice'
import { ImpactLink } from '../cmdb/ImpactLink'
import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useQuery } from '@tanstack/react-query'
import { ChevronDown, ChevronRight, GitBranch } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import PaginationBar from '../../components/PaginationBar'
import { PageTabs } from '../../components/shared/PageTabs'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import api from '../../lib/api'
import { typeLabel } from '../../lib/modelTopology'
import type { CI, Organization, Paginated } from '../../types'
import { ForwardingOverview } from '../cmdb/ForwardingOverview'
import { ServiceOwnership } from '../cmdb/ServiceOwnership'
import { MaintenanceGrants } from './MaintenanceGrants'
import { DeploymentIngress } from '../cmdb/DeploymentIngress'
import { ProcessInstances } from './ProcessInventory'
import { BusinessViews } from '../cmdb/BusinessViews'
import { DependencyResults } from '../cmdb/DependencyPerspective'
import { topologyError } from '../cmdb/topologyError'
import { dependencyOptions } from '../cmdb/dependencyOptions'
import { useOverviewParams } from '../cmdb/useOverviewParams'
import type { Dimension } from '../cmdb/perspective'
import { ScopeOperations } from '../cmdb-governance/ScopeOperations'
import { ancestors, buildBusinessTree, type BusinessNode } from './businessTree'
import type { CatalogData } from './types'
import './businessTopology.css'

type Change = (values: Record<string, string | undefined>) => void
const clearResults = {
  resultPage: undefined,
  match: undefined,
  binding: undefined,
  ciType: undefined,
  distance: undefined,
  pathCI: undefined,
}
function urlFor(params: URLSearchParams, values: Record<string, string | undefined>) {
  const next = new URLSearchParams(params)
  next.set('network_mode', 'forwarding')
  for (const [key, value] of Object.entries(values)) {
    if (value) next.set(key, value)
    else next.delete(key)
  }
  return '?' + next.toString()
}
const pageValue = (params: URLSearchParams) => {
  const n = Number(params.get('resultPage'))
  return Number.isSafeInteger(n) && n > 0 ? n : 1
}
const sizeValue = (params: URLSearchParams) =>
  [20, 50, 100].includes(Number(params.get('perPage'))) ? Number(params.get('perPage')) : 20

function TreeNav({
  root,
  selected,
  params,
  orgId,
  change,
}: {
  root: BusinessNode
  selected?: BusinessNode
  params: URLSearchParams
  orgId: string
  change: Change
}) {
  const { t } = useTranslation()
  const [search, setSearch] = useState('')
  const [mobileOpen, setMobileOpen] = useState(false)
  const term = search.trim().toLocaleLowerCase()
  const matched = new Set<string>()
  if (term) {
    const visit = (n: BusinessNode) => {
      if ((n.name + ' ' + (n.code || '')).toLocaleLowerCase().includes(term))
        ancestors(n).forEach(a => matched.add(a.key))
      n.children.forEach(visit)
    }
    visit(root)
  }
  const forced = new Set(
    selected
      ? ancestors(selected)
          .slice(0, -1)
          .map(n => n.key)
      : [],
  )
  const state = params.get('branches')
  const expanded = new Set(state === null ? [root.key, ...forced] : state.split(',').filter(Boolean))
  const href = (n: BusinessNode) =>
    urlFor(params, {
      ...clearResults,
      view: 'topology',
      org: orgId,
      by: n.by,
      subject: n.id,
      tab: params.get('tab') || 'assets',
      service: undefined,
      branches:
        [
          ...new Set([
            ...expanded,
            ...ancestors(n)
              .slice(0, -1)
              .map(a => a.key),
          ]),
        ].join(',') || '-',
    })
  function branch(n: BusinessNode) {
    if (term && !matched.has(n.key)) return null
    const open = term !== '' || expanded.has(n.key)
    return (
      <li key={n.key}>
        <div className="business-tree-row">
          {n.children.length > 0 ? (
            <button
              type="button"
              aria-expanded={open}
              aria-label={t(open ? 'business.fold' : 'business.expand', { name: n.name })}
              onClick={() => {
                const next = new Set(expanded)
                if (open) next.delete(n.key)
                else next.add(n.key)
                change({ branches: [...next].join(',') || '-' })
              }}
            >
              {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            </button>
          ) : (
            <span className="business-tree-space" />
          )}
          {n.by === 'folder' ? (
            <span>{n.name}</span>
          ) : (
            <Link
              to={href(n)}
              preventScrollReset
              aria-current={selected?.key === n.key ? 'page' : undefined}
              onClick={() => setMobileOpen(false)}
            >
              {n.name}
            </Link>
          )}
        </div>
        {open && n.children.length > 0 && <ul>{n.children.map(branch)}</ul>}
      </li>
    )
  }
  return (
    <nav className="panel business-tree" aria-label={t('business.catalog')}>
      <h2 className="panel-title">{t('business.catalog')}</h2>
      <Button
        className="business-mobile-toggle"
        size="sm"
        aria-expanded={mobileOpen}
        onClick={() => setMobileOpen(!mobileOpen)}
      >
        {t('business.choose')}
      </Button>
      <div className="business-tree-body" data-open={mobileOpen}>
        <Input type="search" label={t('business.findNode')} value={search} onChange={e => setSearch(e.target.value)} />
        {term && !matched.size ? <p className="panel-caption">{t('business.noMatches')}</p> : <ul>{branch(root)}</ul>}
      </div>
    </nav>
  )
}

interface ListProps {
  orgId: string
  params: URLSearchParams
  change: Change
}
function ListPager({ params, change, meta }: { params: URLSearchParams; change: Change; meta: Paginated<CI>['meta'] }) {
  const { t } = useTranslation()
  if (pageValue(params) > 1 && pageValue(params) > meta.total_pages)
    return (
      <Button size="sm" onClick={() => change({ resultPage: undefined })}>
        {t('perspective.firstPage')}
      </Button>
    )
  return (
    meta.total > 0 && (
      <PaginationBar
        page={pageValue(params)}
        perPage={sizeValue(params)}
        total={meta.total}
        totalPages={meta.total_pages}
        onPageChange={n => change({ resultPage: String(n) })}
        onPerPageChange={n => change({ perPage: String(n), resultPage: undefined })}
      />
    )
  )
}

function RootAssets({ orgId, params, change }: ListProps) {
  const { t } = useTranslation()
  const page = pageValue(params),
    size = sizeValue(params),
    search = params.get('match') || '',
    binding = params.get('binding') === 'unbound' ? 'unbound' : 'all'
  const q = useQuery({
    queryKey: ['cmdb-business-inventory', orgId, binding, search.trim(), page, size],
    queryFn: async ({ signal }) =>
      (
        await api.get<Paginated<CI>>(`/orgs/${orgId}/cis`, {
          signal,
          params: { binding, search: search.trim() || undefined, page, per_page: size },
        })
      ).data,
  })
  return (
    <>
      <div className="business-controls">
        <Input
          type="search"
          label={t('perspective.searchCI')}
          value={search}
          placeholder={t('perspective.searchHint')}
          onChange={e => change({ match: e.target.value, resultPage: undefined })}
        />
        <SelectField
          label={t('business.binding')}
          value={binding}
          onValueChange={v => change({ binding: v, resultPage: undefined })}
          items={[
            { value: 'all', label: t('catalog.all') },
            { value: 'unbound', label: t('business.unbound') },
          ]}
        />
      </div>
      <ReportQueryState query={q} errorMessage={t(topologyError(q.error))}>
        {q.data && (
          <>
            <p className="panel-caption">{t('business.inventoryCount', { count: q.data.meta.total })}</p>
            <ul>
              {q.data.data.map(ci => (
                <li className="business-ci-row" key={ci.id}>
                  <span>
                    <b>{ci.display_name || ci.name}</b>
                    <small>{ci.cloud_resource_id}</small>
                  </span>
                  <ImpactLink networkMode="forwarding" orgId={orgId} id={ci.id} name={ci.display_name || ci.name} />
                </li>
              ))}
            </ul>
            {!q.data.data.length && <p className="empty-state">{t('business.noMatches')}</p>}
            <ListPager params={params} change={change} meta={q.data.meta} />
          </>
        )}
      </ReportQueryState>
    </>
  )
}
interface NodeProps extends ListProps {
  by: Dimension
  subject: string
  direction: string
  hops: string
}
function NodeAssets({ orgId, by, subject, params, change, direction, hops }: NodeProps) {
  const { t } = useTranslation()
  const search = params.get('match') || '',
    distance = params.get('distance') || 'all',
    type = params.get('ciType') || ''
  const q = useQuery(
    dependencyOptions({
      orgId,
      by,
      subject,
      direction,
      hops,
      distance,
      type,
      search: search.trim(),
      page: pageValue(params),
      perPage: sizeValue(params),
      networkMode: 'forwarding',
    }),
  )
  const data = q.data?.data
  const options = data?.nodes.map(n => ({ value: n.id, label: typeLabel(n, t) })) ?? []
  const filter = (v: Record<string, string | undefined>) => change({ resultPage: undefined, ...v })
  return (
    <>
      <div className="business-controls">
        <Input
          type="search"
          label={t('perspective.searchCI')}
          placeholder={t('perspective.searchHint')}
          value={search}
          onChange={e => filter({ match: e.target.value })}
        />
        <SelectField
          label={t('perspective.distance')}
          value={distance}
          items={['all', 'direct', 'indirect'].map(value => ({
            value,
            label: t(value === 'all' ? 'catalog.all' : 'perspective.' + value + 'CI'),
          }))}
          onValueChange={v => filter({ distance: v })}
        />
        <SelectField
          label={t('perspective.type')}
          value={type}
          onValueChange={v => filter({ ciType: v })}
          items={[
            { value: '', label: t('catalog.all') },
            ...options,
            ...(type && !options.some(n => n.value === type)
              ? [{ value: type, label: t('perspective.absentType') }]
              : []),
          ]}
        />
      </div>
      <ReportQueryState query={q} errorMessage={t(topologyError(q.error))}>
        {data && q.data && (
          <>
            <dl className="business-metrics">
              {(
                [
                  ['deployments', data.services],
                  ['directCI', data.direct],
                  ['indirectCI', data.total_cis - data.direct],
                ] as const
              ).map(([key, n]) => (
                <div key={key}>
                  <dt>{t('perspective.' + key)}</dt>
                  <dd>{n}</dd>
                </div>
              ))}
            </dl>
            <ul>
              {data.items.map(ci => (
                <li className="business-ci-row" key={ci.id}>
                  <span>
                    <b>{ci.name}</b>
                    <small>
                      {options.find(o => o.value === ci.ci_type_id)?.label} ·{' '}
                      {ci.depth ? t('perspective.hops', { count: ci.depth }) : t('perspective.direct')}
                    </small>
                  </span>
                  <ImpactLink networkMode="forwarding" orgId={orgId} id={ci.id} name={ci.name} />
                </li>
              ))}
            </ul>
            {!data.items.length && (
              <p className="empty-state">
                {t(
                  !data.services
                    ? 'perspective.noDeployments'
                    : !data.total_cis
                      ? 'perspective.noBindings'
                      : 'business.noMatches',
                )}
              </p>
            )}
            <ListPager params={params} change={change} meta={q.data.meta} />
          </>
        )}
      </ReportQueryState>
    </>
  )
}

export function BusinessTopology({ org, data }: { org: Organization; data: CatalogData }) {
  const { t } = useTranslation()
  const { params, change } = useOverviewParams()
  const { root, nodes } = useMemo(
    () =>
      buildBusinessTree(data, {
        root: t('business.root'),
        noApp: t('business.noApp'),
        unmapped: t('catalog.unassigned'),
      }),
    [data, t],
  )
  const by = params.get('by') || 'root',
    id = params.get('subject') || ''
  const node = by === 'root' ? root : nodes.get(by + '/' + id)
  const isSet = by === 'set' && !!id
  const setQuery = useQuery({
    queryKey: ['cmdb-perspective-subjects', org.id, 'set'],
    enabled: isSet && (!params.get('org') || params.get('org') === org.id),
    queryFn: async ({ signal }) =>
      (
        await api.get<{ data: { id: string; name: string }[] }>(`/orgs/${org.id}/cmdb/relationship-overview/subjects`, {
          params: { by: 'set' },
          signal,
        })
      ).data.data,
  })
  const setNode = isSet ? setQuery.data?.find(s => s.id === id) : undefined
  const tab = [...(by === 'deployment' ? ['processes'] : []), 'assets', 'dependencies', 'activity', 'costs'].find(k => k === params.get('tab')) || 'assets'
  const direction = ['downstream', 'upstream', 'both'].find(k => k === params.get('direction')) || 'downstream'
  const hops = ['0', '1', '2', '3', '4'].find(k => k === params.get('hops')) || '2'
  const rootHref = urlFor(params, {
    ...clearResults,
    view: 'topology',
    org: org.id,
    by: 'root',
    subject: undefined,
    service: undefined,
    tab: 'assets',
  })
  const forwardingParams = new URLSearchParams(params)
  forwardingParams.set('network_mode','forwarding')
  const scopeProps: NodeProps = { orgId: org.id, by: by as Dimension, subject: id, params:forwardingParams, change, direction, hops }
  if (params.get('org') && params.get('org') !== org.id)
    return (
      <section className="panel p-4">
        <ResourceScopeNotice requested={params.get('org')!}/>
        <Link className="text-link" to={rootHref}>
          {t('business.visibleAssets')}
        </Link>
      </section>
    )
  return (
    <div className="business-workbench">
      <TreeNav root={root} selected={node} params={params} orgId={org.id} change={change} />
      <div className="min-w-0 space-y-3">
        {isSet && setQuery.isPending ? (
          <div className="skeleton h-28" role="status" aria-label={t('common.loading')} />
        ) : isSet && setQuery.isError ? (
          <ReportQueryState query={setQuery}>{null}</ReportQueryState>
        ) : (!node && !setNode) || by === 'folder' ? (
          <section className="panel p-4" role="alert">
            {t('perspective.missing')}{' '}
            <Link className="text-link" to={rootHref}>
              {t('business.root')}
            </Link>
          </section>
        ) : (
          <>
            <section className="panel p-4">
              {node && (
                <nav className="business-breadcrumb" aria-label={t('business.breadcrumb')}>
                  <ol>
                    {ancestors(node)
                      .filter(p => p.by !== 'folder')
                      .map(n => (
                        <li key={n.key}>
                          <Link
                            to={urlFor(params, {
                              ...clearResults,
                              view: 'topology',
                              org: org.id,
                              by: n.by,
                              subject: n.id,
                            })}
                            aria-current={n === node ? 'page' : undefined}
                          >
                            {n.name}
                          </Link>
                        </li>
                      ))}
                  </ol>
                </nav>
              )}
              <h2 className="panel-title mt-1">{node?.name || setNode?.name}</h2>
              <PageTabs
                value={tab}
                onValueChange={v => change({ tab: v, org: org.id })}
                tabs={[
                  { value: 'assets', label: t('perspective.results') },
                  { value: 'dependencies', label: t('perspective.tab') },
                  { value: 'activity', label: t('governance.activity') },
                  { value: 'costs', label: t('governance.costs') },
                  ...(by === 'deployment' ? [{value:'processes',label:t('ops.instances')}] : []),
                ]}
              />
              {by !== 'root' && (tab === 'assets' || tab === 'dependencies') && (
                <div className="business-controls">
                  <SelectField
                    label={t('perspective.direction')}
                    value={direction}
                    onValueChange={v => change({ direction: v, resultPage: undefined })}
                    items={['downstream', 'upstream', 'both'].map(value => ({
                      value,
                      label: t('perspective.' + value),
                    }))}
                  />
                  <SelectField
                    label={t('perspective.depth')}
                    value={hops}
                    onValueChange={v => change({ hops: v, resultPage: undefined })}
                    items={['0', '1', '2', '3', '4'].map(value => ({
                      value,
                      label: t('perspective.hops', { count: Number(value) }),
                    }))}
                  />
                </div>
              )}
              {tab === 'processes' ? <ProcessInstances org={org.id} deployment={id} /> : tab === 'assets' ? (
                by === 'root' ? (
                  <RootAssets {...scopeProps} />
                ) : (
                  <NodeAssets {...scopeProps} />
                )
              ) : tab === 'dependencies' ? (
                by === 'root' ? (
                  <Link className="text-link inline-flex items-center gap-1 py-3" to="/model-topology">
                    <GitBranch size={15} />
                    {t('topology.map')}
                  </Link>
                ) : (
                  <DependencyResults key={[org.id, by, id, direction, hops].join('/')} {...scopeProps} compact />
                )
              ) : (
                <ScopeOperations
                  orgId={org.id}
                  by={by}
                  subject={id || null}
                  panel={tab === 'costs' ? 'costs' : 'activity'}
                />
              )}
              {id && (by === 'deployment' || by === 'service') && (tab === 'assets' || tab === 'dependencies') && <ForwardingOverview orgId={org.id} by={by} subject={id}/>}
              {node?.by === 'service' && (data.can_edit_catalog || data.can_manage_grants) && data.services.filter(s=>s.id===node.id).map(s=><MaintenanceGrants key={org.id+s.id} orgId={org.id} service={s} data={data} />)}
              {node?.by === 'deployment' && <ServiceOwnership key={org.id+node.id} orgId={org.id} id={node.id} />}
              {node?.by === 'deployment' && data.can_edit_deployments && <DeploymentIngress orgId={org.id} id={node.id} />}
            </section>
          </>
        )}
        <BusinessViews orgId={org.id} />
      </div>
    </div>
  )
}
