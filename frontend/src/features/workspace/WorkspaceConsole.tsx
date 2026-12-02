import { useCallback, useMemo, useRef, useState } from 'react'
import { Link, Navigate, useLocation, useSearchParams } from 'react-router-dom'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { Table } from '@cloudflare/kumo/components/table'
import { ArrowUpRight, Boxes, Cloud, Layers, Network } from 'lucide-react'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { RelationshipGraph } from '../cmdb/RelationshipGraph'
import { overviewGraph } from '../cmdb/overviewGraph'
import { groupId, type RecordedGroup, type RecordedOverview, type Diagram } from '../cmdb/topologyTypes'
import { typeLabel } from '../../lib/modelTopology'
import { useOrgStore, workspaceKey } from '../../store/orgStore'
import type { Workspace } from './directory'
import { useWorkspaceAccounts as useAccounts } from './collectionAccounts'
import api from '../../lib/api'

export interface DirectoryTree {
  products: { id: string; name: string; full_business: boolean }[]
  services: { id: string; name: string; code?: string; product_id: string | null; application_name?: string }[]
  deployments: { id: string; service_id: string; set_id?: string; bk_set_env?: number }[]
  can_grant: boolean
}

interface Page<T> {
  data: T[]
  meta: { total: number; total_pages: number }
}
interface Asset {
  id: string
  name: string
  type_id: string
  type_key: string
  type_name: string
  is_builtin: boolean
  region: string | null
  account_name: string | null
  local_org: string | null
  lifecycle: string
}
interface Pair {
  source_id: string
  source_name: string
  target_id: string
  target_name: string
}
const filters = ['product_id', 'service_id', 'bk_set_env', 'cloud_account_id', 'ci_type_id', 'q', 'ci_id'] as const
const base = (ws: string) => '/workspaces/' + ws

export function useDirectoryTree(ws: string, enabled = true) {
  return useQuery({
    queryKey: ['ws-tree', ws],
    enabled,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: DirectoryTree }>(base(ws) + '/topology', { signal })).data.data,
  })
}
function serviceUrl(id: string) {
  return '/services?view=business&serviceId=' + encodeURIComponent(id)
}
function Pager({ page, pages, change }: { page: number; pages: number; change: (page: number) => void }) {
  const { t } = useTranslation()
  if (pages <= 1) return null
  return (
    <div className="flex items-center gap-3 py-2">
      <Button size="sm" disabled={page <= 1} onClick={() => change(page - 1)}>
        {t('network.prev')}
      </Button>
      <span>
        {page} / {pages}
      </span>
      <Button size="sm" disabled={page >= pages} onClick={() => change(page + 1)}>
        {t('network.more')}
      </Button>
    </div>
  )
}
function WorkspaceHome({ workspace }: { workspace: Workspace }) {
  const { t, i18n } = useTranslation(),
    tree = useDirectoryTree(workspace.id),
    accounts = useAccounts(workspace.id)
  const canOperate = useOrgStore((s) => s.organizations.some((o) => workspaceKey(o) === workspace.id))
  const count = useQuery({
    queryKey: ['ws-inventory-total', workspace.id],
    queryFn: async ({ signal }) =>
      (await api.get<Page<Asset>>(base(workspace.id) + '/inventory', { params: { per_page: 1 }, signal })).data
        .meta.total,
  })
  const format = (n: number) => n.toLocaleString(i18n.language)
  if (tree.data?.can_grant && !canOperate) return <Navigate to="/cloud-accounts" replace />
  return (
    <div className="space-y-5">
      <header className="page-header">
        <div>
          <p className="page-description">{workspace.name}</p>
          <h1 className="page-title">{t('ws.home')}</h1>
        </div>
        {canOperate && (
          <Link className="text-link" to="/dashboard/operations">
            {t('ws.finops')} <ArrowUpRight size={14} className="inline" />
          </Link>
        )}
      </header>
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
        {[
          { label: t('ws.business'), path: '/services', query: tree, n: tree.data?.products.length, icon: Layers },
          {
            label: t('ws.services'),
            path: '/services',
            query: tree,
            n: tree.data?.services.length,
            icon: Network,
          },
          { label: t('nav.cmdb'), path: '/cmdb', query: count, n: count.data, icon: Boxes },
          {
            label: t('nav.cloudAccounts'),
            path: '/cloud-accounts',
            query: accounts,
            n: accounts.data?.length,
            icon: Cloud,
          },
        ].map(({ label, path, query, n, icon: Icon }) => (
          <div className="panel p-4" key={label}>
            <Link className="flex items-center justify-between text-secondary" to={path}>
              {label}
              <Icon size={17} />
            </Link>
            <ReportQueryState query={query}>
              {n != null && <strong className="block mt-2 text-3xl">{format(n)}</strong>}
            </ReportQueryState>
          </div>
        ))}
      </div>
      <section className="panel p-4 space-y-3">
        <div className="flex justify-between items-center">
          <h2 className="panel-title">{t('ws.businessTopology')}</h2>
          <Link to="/model-topology" className="text-link">
            {t('nav.modelTopology')} ↗
          </Link>
        </div>
        <ReportQueryState query={tree}>
          {tree.data && (
            <div className="table-scroll" tabIndex={0}>
              <Table>
                <Table.Header>
                  <Table.Row>
                    {[
                      t('ws.business'),
                      t('ws.services'),
                      t('ws.env.1'),
                      t('ws.env.2'),
                      t('ws.env.3'),
                      t('ws.env.0'),
                    ].map((v) => (
                      <Table.Head key={v}>{v}</Table.Head>
                    ))}
                  </Table.Row>
                </Table.Header>
                <Table.Body>
                  {tree.data.products.map((p) => {
                    const svc = tree.data.services.filter((s) => s.product_id === p.id),
                      ids = new Set(svc.map((s) => s.id)),
                      ds = tree.data.deployments.filter((d) => ids.has(d.service_id))
                    return (
                      <Table.Row key={p.id}>
                        <Table.Cell>
                          <Link className="text-link" to={'/services?productId=' + p.id}>
                            {p.name}
                          </Link>
                        </Table.Cell>
                        <Table.Cell>{svc.length}</Table.Cell>
                        {[1, 2, 3, 0].map((env) => (
                          <Table.Cell key={env}>{ds.filter((d) => (d.bk_set_env || 0) === env).length}</Table.Cell>
                        ))}
                      </Table.Row>
                    )
                  })}
                </Table.Body>
              </Table>
              {tree.data.products.length === 0 && <p className="empty-state">{t('ws.emptyBusiness')}</p>}
            </div>
          )}
        </ReportQueryState>
      </section>
    </div>
  )
}
type FilterParams = Partial<Record<(typeof filters)[number], string>>
function AssetDirectory({
  ws,
  values,
  page,
  change,
  canOperate,
}: {
  ws: string
  values: FilterParams
  page: number
  change: (key: string, val: string) => void
  canOperate: boolean
}) {
  const { t } = useTranslation()
  const q = useQuery({
    queryKey: ['ws-inventory', ws, values, page],
    queryFn: async ({ signal }) =>
      (await api.get<Page<Asset>>(base(ws) + '/inventory', { params: { ...values, page, per_page: 25 }, signal }))
        .data,
  })
  return (
    <ReportQueryState query={q}>
      {q.data && (
        <section className="panel p-4 space-y-3">
          <h2 className="panel-title">{t('ws.inventoryCount', { count: q.data.meta.total })}</h2>
          <div className="table-scroll" tabIndex={0}>
            <Table>
              <Table.Header>
                <Table.Row>
                  {[t('ws.asset'), t('ws.type'), t('ws.source'), t('ws.region'), t('common.actions')].map((s) => (
                    <Table.Head key={s}>{s}</Table.Head>
                  ))}
                </Table.Row>
              </Table.Header>
              <Table.Body>
                {q.data.data.map((row) => (
                  <Table.Row key={row.id}>
                    <Table.Cell>{row.name}</Table.Cell>
                    <Table.Cell>
                      {typeLabel(
                        { name: row.type_key, display_name: row.type_name, is_builtin: row.is_builtin },
                        t,
                      )}
                    </Table.Cell>
                    <Table.Cell>{row.account_name || '—'}</Table.Cell>
                    <Table.Cell>{row.region || '—'}</Table.Cell>
                    <Table.Cell>
                      {canOperate && row.local_org ? (
                        <Link className="text-link" to={'/cmdb/manage?org=' + row.local_org + '&ci=' + row.id}>
                          {t('ws.openAsset')}
                        </Link>
                      ) : (
                        <Link className="text-link" to={'/model-topology?focus_ci=' + row.id}>
                          {t('ws.dependencies')}
                        </Link>
                      )}
                    </Table.Cell>
                  </Table.Row>
                ))}
              </Table.Body>
            </Table>
          </div>
          {!q.data.meta.total && <p className="empty-state">{t('ws.noAssets')}</p>}
          <Pager page={page} pages={q.data.meta.total_pages} change={(n) => change('page', String(n))} />
        </section>
      )}
    </ReportQueryState>
  )
}
function Pairs({
  ws,
  values,
  group,
}: {
  ws: string
  values: FilterParams & { focus_ci?: string }
  group: RecordedGroup
}) {
  const { t } = useTranslation(),
    [page, setPage] = useState(1)
  const q = useQuery({
    queryKey: ['ws-pairs', ws, values, groupId(group), page],
    queryFn: async ({ signal }) =>
      (
        await api.get<Page<Pair>>(base(ws) + '/relationships/instances', {
          signal,
          params: {
            ...values,
            channel: group.channel,
            source: group.source,
            target: group.target,
            relation: group.relation,
            page,
            per_page: 15,
          },
        })
      ).data,
  })
  return (
    <ReportQueryState query={q}>
      {q.data && (
        <>
          <div className="table-scroll" tabIndex={0}>
            <Table>
              <Table.Header>
                <Table.Row>
                  <Table.Head>{t('ws.from')}</Table.Head>
                  <Table.Head>{t('ws.to')}</Table.Head>
                </Table.Row>
              </Table.Header>
              <Table.Body>
                {q.data.data.map((r, i) => (
                  <Table.Row key={r.source_id + r.target_id + i}>
                    <Table.Cell>
                      <Link
                        className="text-link"
                        to={group.channel === 'service' ? serviceUrl(r.source_id) : '/cmdb?ci_id=' + r.source_id}
                      >
                        {r.source_name}
                      </Link>
                    </Table.Cell>
                    <Table.Cell>
                      <Link className="text-link" to={'/cmdb?ci_id=' + r.target_id}>
                        {r.target_name}
                      </Link>
                    </Table.Cell>
                  </Table.Row>
                ))}
              </Table.Body>
            </Table>
          </div>
          {q.data.data.length === 0 && <p className="empty-state">{t('topology.emptyPairs')}</p>}
          <Pager page={page} pages={q.data.meta.total_pages} change={setPage} />
        </>
      )}
    </ReportQueryState>
  )
}
function Relations({
  ws,
  values,
  assetHref,
  graphType,
  change,
  selected,
}: {
  ws: string
  values: FilterParams & { focus_ci?: string }
  assetHref: (id: string) => string
  graphType: string
  change: (k: string, v: string) => void
  selected: string
}) {
  const { t, i18n } = useTranslation(),
    [unavailable, setUnavailable] = useState(false)
  const onUnavailable = useCallback(() => setUnavailable(true), [])
  const detail = useRef<HTMLDivElement>(null)
  function inspect(id: string, fromPointer?: boolean) {
    change('selected', id)
    if (fromPointer) detail.current?.scrollIntoView({ block: 'nearest' })
  }
  const q = useQuery({
    queryKey: ['ws-relationships', ws, values],
    queryFn: async ({ signal }) =>
      (await api.get<{ data: RecordedOverview }>(base(ws) + '/relationships', { signal, params: values })).data
        .data,
  })
  const graph = useMemo(
    () => overviewGraph(undefined, q.data, false, t, i18n.language),
    [q.data, t, i18n.language],
  )
  const filteredType = graph.byId.get(graphType)?.id ?? ''
  const diagram: Diagram = useMemo(() => {
    if (!filteredType) return { nodes: graph.nodes, edges: graph.edges, layout: 'global' }
    const edges = graph.edges.filter((edge) => edge.source === filteredType || edge.target === filteredType)
    const endpoints = new Set([filteredType, ...edges.flatMap((edge) => [edge.source, edge.target])])
    return { nodes: graph.nodes.filter((node) => endpoints.has(node.id)), edges, layout: 'global' }
  }, [filteredType, graph])
  const edgeSelection = graph.edges.find((edge) => edge.id === selected && diagram.edges.includes(edge))
  const nodeSelection = diagram.nodes.find((node) => node.id === selected)
  return (
    <ReportQueryState query={q}>
      {q.data && (
        <section className="panel p-4 space-y-4">
          <h2 className="panel-title">
            {t('ws.graphCounts', {
              types: diagram.nodes.length,
              count: diagram.edges.reduce((count, edge) => count + (edge.count ?? 0), 0),
            })}
          </h2>
          {!!graph.nodes.length && (
            <div className="grid gap-3 sm:grid-cols-2">
              <SelectField
                label={t('ws.type')}
                value={filteredType}
                onValueChange={(id) => change('graph_type', id)}
                items={[{ value: '', label: t('ws.all') }, ...graph.nodes.map(({ id, name }) => ({ value: id, label: name }))]}
              />
              <SelectField
                label={t('ws.recordedGroup')}
                value={edgeSelection?.id || ''}
                onValueChange={(id) => change('selected', id)}
                disabled={!diagram.edges.length}
                items={[
                  { value: '', label: t('ws.choose') },
                  ...diagram.edges.map((edge) => ({
                    value: edge.id,
                    label: `${graph.byId.get(edge.source)?.name} ${edge.directed ? '→' : '↔'} ${graph.byId.get(edge.target)?.name} · ${edge.label} (${edge.count})`,
                  })),
                ]}
              />
            </div>
          )}
          {!diagram.edges.length && <p className="empty-state">{t('ws.noEdges')}</p>}
          {!!diagram.nodes.length && (
            <div className="grid gap-4 xl:grid-cols-[minmax(0,2fr)_minmax(16rem,1fr)]">
              {unavailable ? (
                <p className="empty-state">{t('ws.diagramUnavailable')}</p>
              ) : (
                <RelationshipGraph
                  diagram={diagram}
                  selection={selected}
                  label={t('nav.modelTopology')}
                  onSelect={inspect}
                  onEdgeSelect={inspect}
                  onUnavailable={onUnavailable}
                />
              )}
              <div className="min-w-0 space-y-3 rounded-lg border border-edge p-3">
                <div aria-live="polite" ref={detail}>
                  <h3 className="panel-title">{edgeSelection?.label || nodeSelection?.name || t('ws.graphDetail')}</h3>
                  {edgeSelection ? (
                    <p className="panel-caption">
                      {graph.byId.get(edgeSelection.source)?.name} {edgeSelection.directed ? '→' : '↔'} {graph.byId.get(edgeSelection.target)?.name}
                    </p>
                  ) : (
                    <p className="panel-caption">{nodeSelection?.subtitle || t('ws.chooseGraphDetail')}</p>
                  )}
                </div>
                {nodeSelection && (
                  <Link className="text-link" to={assetHref(nodeSelection.id)}>
                    {t(nodeSelection.id === 'services' ? 'ws.services' : 'ws.viewModelAssets')}
                  </Link>
                )}
                {edgeSelection?.recorded && (
                  <Pairs key={edgeSelection.id + JSON.stringify(values)} ws={ws} values={values} group={edgeSelection.recorded} />
                )}
              </div>
            </div>
          )}
        </section>
      )}
    </ReportQueryState>
  )
}
export default function WorkspaceConsole({
  workspace,
  view,
}: {
  workspace: Workspace
  view: 'home' | 'inventory' | 'relationships'
}) {
  const [params, set] = useSearchParams(),
    { pathname } = useLocation(),
    { t } = useTranslation()
  const tree = useDirectoryTree(workspace.id),
    accounts = useAccounts(workspace.id),
    canOperate = useOrgStore((s) => s.organizations.some((o) => workspaceKey(o) === workspace.id))
  if (view === 'home') return <WorkspaceHome workspace={workspace} />
  const values = Object.fromEntries(
    filters.flatMap((k) => (params.get(k) ? [[k, params.get(k)!]] : [])),
  ) as FilterParams
  if (view === 'inventory') {
    values.ci_id ||= params.get('ci') || undefined
    values.ci_type_id ||= params.get('type') || undefined
  }
  const subject = params.get('subject')
  if (subject && params.get('by') === 'service') values.service_id ||= subject
  if (subject && params.get('by') === 'product') values.product_id ||= subject
  const page = Math.max(1, Number(params.get('page')) || 1)
  const change = (key: string, value: string) =>
    set(
      (old) => {
        const next = new URLSearchParams(old)
        if (key !== 'page') next.delete('page')
        if (key !== 'selected') next.delete('selected')
        if (view === 'relationships') next.delete('view')
        if (key === 'product_id') next.delete('service_id')
        if (value) next.set(key, value)
        else next.delete(key)
        return next
      },
      { replace: true, preventScrollReset: true },
    )
  const pick = (key: string, label: string, options: { id: string; name: string }[]) => (
    <SelectField
      label={label}
      value={params.get(key) || ''}
      onValueChange={(v) => change(key, v)}
      items={[{ value: '', label: t('ws.all') }, ...options.map((v) => ({ value: v.id, label: v.name }))]}
    />
  )
  const title = t(view === 'inventory' ? 'nav.cmdb' : 'nav.modelTopology')
  const selectedService = values.service_id
  return (
    <div className="space-y-4">
      <header className="page-header">
        <div>
          <p className="page-description">{workspace.name}</p>
          <h1 className="page-title">{title}</h1>
        </div>
        <div className="flex flex-wrap gap-4 text-sm">
          {selectedService && (
            <Link className="text-link" to={serviceUrl(selectedService)}>
              {t('ws.businessTopology')}
            </Link>
          )}
          {canOperate && (
            <Link className="text-link" to={pathname + '/manage'}>
              {t(view === 'inventory' ? 'ws.manageAssets' : 'ws.modelTools')}
            </Link>
          )}
        </div>
      </header>
      <section className="panel p-4 space-y-3">
        <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
          <ReportQueryState query={tree}>
            {pick('product_id', t('ws.business'), tree.data?.products || [])}
          </ReportQueryState>
          <ReportQueryState query={tree}>
            {pick(
              'service_id',
              t('ws.services'),
              tree.data?.services.filter((s) => !values.product_id || s.product_id === values.product_id) || [],
            )}
          </ReportQueryState>
          {pick(
            'bk_set_env',
            t('ws.setEnvironment'),
            [1, 2, 3].map((n) => ({ id: String(n), name: t('ws.env.' + n) })),
          )}
          <ReportQueryState query={accounts}>
            {pick('cloud_account_id', t('ws.source'), accounts.data || [])}
          </ReportQueryState>
        </div>
        {view === 'inventory' && (
          <Input
            type="search"
            label={t('ws.searchAsset')}
            value={params.get('q') || ''}
            onChange={(e) => change('q', e.target.value)}
          />
        )}
        {Array.from(params.keys()).some((k) =>
          [...filters, 'ci', 'type', 'focus_ci', 'subject', 'graph_type'].some((f) => f === k),
        ) && (
          <Button size="sm" onClick={() => set({})}>
            {t('ws.clearFilters')}
          </Button>
        )}
      </section>
      {view === 'inventory' ? (
        <AssetDirectory ws={workspace.id} values={values} page={page} change={change} canOperate={canOperate} />
      ) : (
        <Relations
          ws={workspace.id}
          values={{ ...values, focus_ci: params.get('focus_ci') || undefined }}
          graphType={params.get('graph_type') || ''}
          selected={params.get('selected') || ''}
          change={change}
          assetHref={(id) => {
            if (id === 'services') return values.service_id ? serviceUrl(values.service_id) : '/services'
            const next = new URLSearchParams()
            for (const key of filters) {
              if (values[key]) next.set(key, values[key])
            }
            next.set('ci_type_id', id)
            return '/cmdb?' + next
          }}
        />
      )}
    </div>
  )
}
