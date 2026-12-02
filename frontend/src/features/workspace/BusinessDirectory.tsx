import { useState } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { useSearchParams, Link } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import { Button, LinkButton } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { Table } from '@cloudflare/kumo/components/table'
import { Layers, Server } from 'lucide-react'
import api from '../../lib/api'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { ServiceOwnership } from '../cmdb/ServiceOwnership'
import { attributeError } from '../cmdb/AttributeFields'
import { ReadGrants } from './ReadGrants'
import { GatewayPaths } from './GatewayPaths'
import type { Workspace } from './directory'

interface Product {
  id: string
  name: string
  has_rds?: boolean
  full_business: boolean
}
interface Service {
  id: string
  name: string
  code?: string
  product_id: string | null
  application_name?: string
}
interface Deployment {
  id: string
  name: string
  display_name: string
  service_id: string
  set_id?: string
  set_name?: string
  bk_set_env?: number
  module_key?: string
  local_org?: string
  binding_set_id?: string
  binding_set_name?: string
  binding_module?: string
}
interface Tree {
  products: Product[]
  services: Service[]
  deployments: Deployment[]
  can_grant: boolean
}
interface Item {
  item: string
  kind: string
  state: string
  name: string | null
  routes: { ingress: string; host: string; path: string; backend: string }[]
}
interface Detail {
  items: Item[]
  local_org?: string
  can_manage: boolean
  product_id?: string
}
interface Asset {
  id: string
  name: string
  ci_type: string
  depth: number
  pool_name?: string
  source_account?: string
  explicit_binding: boolean
}
interface Page {
  data: Asset[]
  meta: { total: number; total_pages: number }
}
export function BusinessDirectory({ workspace, canOpenCatalog, visibilityRevision }: {
  workspace: Workspace
  canOpenCatalog: boolean
  visibilityRevision?: string
}) {
  const { t } = useTranslation(),
    [params, setParams] = useSearchParams(),
    [search, find] = useState('')
  const biz = params.get('productId') ?? ''
  const ws = workspace.id
  const q = useQuery({
    queryKey: ['ws-tree', ws, visibilityRevision],
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Tree }>('/workspaces/' + ws + '/topology', { signal })).data.data,
  })
  const tree = q.data,
    serviceId = params.get('serviceId') || params.get('service'),
    deployId = params.get('deploymentId') || (params.get('by') === 'deployment' ? params.get('subject') : null)
  const activeProduct = tree?.products.find(product => product.id === biz)
  const productTopology = activeProduct && '/services?' + new URLSearchParams({
    view: 'topology',
    by: 'product',
    subject: activeProduct.id,
    tab: 'dependencies',
    network_mode: 'forwarding',
  })
  const requested =
    serviceId ||
    tree?.deployments.find((d) => d.id === deployId)?.service_id ||
    (params.get('by') === 'service' ? params.get('subject') : null)
  const matches =
    tree?.services.filter(
      (s) =>
        (!biz || s.product_id === biz) &&
        [s.name, s.code, s.application_name, tree.products.find((p) => p.id === s.product_id)?.name].some((v) =>
          v?.toLowerCase().includes(search.trim().toLowerCase()),
        ),
    ) || []
  const selected =
    tree?.services.find((s) => s.id === requested) ||
    (!requested && !deployId && matches.length === 1 ? matches[0] : undefined)
  function updateDirectory(productId: string, serviceId?: string, replace = false) {
    const next = new URLSearchParams({ view: 'business' })
    if (productId) next.set('productId', productId)
    if (serviceId) next.set('serviceId', serviceId)
    setParams(next, { replace })
  }
  return (
    <div className="space-y-4">
      <div className="page-header">
        <div>
          <h1 className="page-title">{t('ws.businessTopology')}</h1>
          <p className="page-description">{workspace.name}</p>
        </div>
        {canOpenCatalog && (
          <div className="flex flex-wrap items-center gap-3 text-sm">
            <LinkButton href="/services?view=topology" size="sm" variant="secondary">
              {t('ws.openDependencyTopology')}
            </LinkButton>
            <Link className="text-link" to="/services?view=catalog">
              {t('ws.editCatalog')}
            </Link>
          </div>
        )}
      </div>
      <ReportQueryState query={q}>
        {tree && (
          <>
            {tree.can_grant && <ReadGrants ws={ws} />}
            <div className="grid items-start gap-4 lg:grid-cols-[minmax(17rem,0.4fr)_minmax(0,1fr)]">
              <aside className="panel p-4 space-y-3">
                <SelectField
                  label={t('ws.business')}
                  value={biz}
                  onValueChange={(v) => updateDirectory(v)}
                  items={[
                    { value: '', label: t('ws.allBusinesses') },
                    ...tree.products.map((p) => ({ value: p.id, label: p.name })),
                  ]}
                />
                {canOpenCatalog && productTopology && (
                  <LinkButton href={productTopology} size="sm" variant="secondary">
                    {t('ws.openProductDependencies')}
                  </LinkButton>
                )}
                {activeProduct?.has_rds && (
                  <Link className="text-link" to={'/resources?type=rds_instance&project_id=' + biz}>
                    {t('attribution.projectResources')}
                  </Link>
                )}
                <Input
                  type="search"
                  label={t('ws.searchService')}
                  value={search}
                  onChange={(e) => {
                    find(e.target.value)
                    updateDirectory(biz, undefined, true)
                  }}
                />
                <div className="max-h-[55vh] overflow-auto divide-y divide-edge" aria-label={t('ws.services')}>
                  {matches.map((s) => (
                    <button
                      type="button"
                      key={s.id}
                      aria-pressed={s.id === selected?.id}
                      onClick={() => updateDirectory(biz, s.id)}
                      className={
                        'block w-full text-left rounded-md px-2 py-2.5 hover:bg-subtle ' +
                        (s.id === selected?.id ? 'bg-accent-soft' : '')
                      }
                    >
                      <span className="block font-medium break-words">{s.name}</span>
                      <small className="text-muted">
                        {[
                          tree.products.find((p) => p.id === s.product_id)?.name || t('ws.unassignedBusiness'),
                          s.application_name,
                        ]
                          .filter(Boolean)
                          .join(' / ')}
                      </small>
                    </button>
                  ))}
                  {!matches.length && <p className="empty-state">{t('ws.noServices')}</p>}
                </div>
              </aside>
              {selected ? (
                <ServiceDeployments
                  key={ws + selected.id}
                  ws={ws}
                  service={selected}
                  product={tree.products.find((p) => p.id === selected.product_id)}
                  rows={tree.deployments.filter((d) => d.service_id === selected.id)}
                  initial={deployId}
                  visibilityRevision={visibilityRevision}
                />
              ) : (
                <section className="panel p-6 empty-state">
                  <Layers className="empty-state-icon" />
                  <p>{t(requested || deployId ? 'ws.unavailable' : 'ws.pickService')}</p>
                </section>
              )}
            </div>
          </>
        )}
      </ReportQueryState>
    </div>
  )
}

function ServiceDeployments({
  ws,
  service,
  product,
  rows,
  initial,
  visibilityRevision,
}: {
  ws: string
  service: Service
  product?: Product
  rows: Deployment[]
  initial: string | null
  visibilityRevision?: string
}) {
  const { t } = useTranslation(),
    [env, setEnv] = useState('')
  const filtered = rows.filter((d) => !env || String(d.bk_set_env || 0) === env)
  // Codes are the business Set environment, independent of collector accounts and storage partitions.
  const envs = product?.full_business
    ? [1, 2, 3, ...(rows.some((d) => !d.bk_set_env) ? [0] : [])]
    : [...new Set(rows.map((d) => d.bk_set_env || 0))].sort()
  return (
    <section className="panel p-4 space-y-4">
      <div>
        <p className="panel-caption">{[product?.name, service.application_name].filter(Boolean).join(' / ')}</p>
        <h2 className="panel-title">{service.name}</h2>
      </div>
      <SelectField
        label={t('ws.setEnvironment')}
        value={env}
        onValueChange={setEnv}
        items={[
          { value: '', label: t('ws.allSets') },
          ...envs.map((v) => ({ value: String(v), label: t('ws.env.' + v) })),
        ]}
      />
      {!filtered.length && <p className="empty-state">{t('ws.noDeployment')}</p>}
      {product?.full_business && !env && rows.length > 0 && !rows.some((d) => d.bk_set_env === 3) && (
        <p className="text-sm text-muted">{t('ws.noProduction')}</p>
      )}
      {rows.length > 1 && <GatewayPaths workspaceId={ws} serviceId={service.id} environment={env} visibilityRevision={visibilityRevision} />}
      {filtered.map((d) => (
        <DeploymentPanel key={d.id} ws={ws} d={d} initial={d.id === initial || filtered.length === 1} />
      ))}
    </section>
  )
}

function DeploymentPanel({ ws, d, initial }: { ws: string; d: Deployment; initial: boolean }) {
  const { t } = useTranslation(),
    [open, setOpen] = useState(initial)
  const base = '/workspaces/' + ws + '/topology/deployments/' + d.id
  const q = useQuery({
    queryKey: ['ws-deployment', ws, d.id],
    enabled: open,
    queryFn: async ({ signal }) => (await api.get<{ data: Detail }>(base, { signal })).data.data,
  })
  return (
    <details
      open={open}
      onToggle={(e) => setOpen(e.currentTarget.open)}
      className="rounded-lg border border-edge p-3"
    >
      <summary className="cursor-pointer break-words font-medium">
        <span className="mr-2 text-accent">{t('ws.env.' + (d.bk_set_env || 0))}</span>
        {d.display_name}
      </summary>
      {open && (
        <div className="mt-3 space-y-3">
          <p className="text-sm text-muted">
            {[d.set_name, d.module_key].filter(Boolean).join(' / ') || t('ws.env.0')}
          </p>
          <ReportQueryState query={q}>
            {q.data && (
              <>
                {q.data.local_org ? (
                  <ServiceOwnership orgId={q.data.local_org} id={d.id} />
                ) : (
                  <section className="panel p-3 space-y-2" aria-label={t('ownership.title')}>
                    <h3 className="panel-title">{t('ownership.title')}</h3>
                    {q.data.items.map((i) => (
                      <article className="border-b border-edge py-2 text-sm" key={i.item}>
                        <strong>{t('ownership.' + i.kind)}</strong> · {t('ownership.' + i.state)} {i.name}
                        {i.routes.map((r) => (
                          <p className="break-all" key={JSON.stringify(r)}>
                            {r.host || '*'}
                            {r.path} → {r.backend}
                          </p>
                        ))}
                      </article>
                    ))}
                  </section>
                )}
                <Dependencies ws={ws} id={d.id} base={base} manage={q.data.can_manage} />
                {q.data.can_manage && q.data.product_id && <SetBinding ws={ws} base={base} d={d} />}
              </>
            )}
          </ReportQueryState>
        </div>
      )}
    </details>
  )
}

function Dependencies({ ws, id, base, manage }: { ws: string; id: string; base: string; manage: boolean }) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    [page, setPage] = useState(1),
    [hops, setHops] = useState('2'),
    [term, search] = useState(''),
    [asset, pick] = useState('')
  const q = useQuery({
    queryKey: ['ws-dependencies', ws, id, hops, page],
    queryFn: async ({ signal }) =>
      (await api.get<Page>(base + '/dependencies', { params: { hops, page }, signal })).data,
  })
  const choices = useQuery({
    queryKey: ['ws-asset-options', ws, id, term],
    enabled: manage && !!term.trim(),
    queryFn: async ({ signal }) =>
      (
        await api.get<{ data: { id: string; name: string; source_account: string }[] }>(base + '/asset-options', {
          params: { search: term },
          signal,
        })
      ).data.data,
  })
  const binding = useMutation({
    mutationFn: ({ ci, remove }: { ci: string; remove: boolean }) =>
      remove ? api.delete(base + '/assets/' + ci) : api.put(base + '/assets/' + ci, {}),
    onSuccess: async () => {
      pick('')
      await client.invalidateQueries({ queryKey: ['ws-dependencies', ws, id] })
    },
  })
  return (
    <section className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="panel-title flex items-center gap-2">
          <Server size={16} />
          {t('ws.dependencies')}
        </h3>
        <SelectField
          label={t('ws.hops')}
          value={hops}
          onValueChange={(v) => {
            setHops(v)
            setPage(1)
          }}
          items={['0', '1', '2', '3', '4'].map((value) => ({ value, label: value }))}
        />
      </div>
      <ReportQueryState query={q}>
        {q.data && (
          <>
            <div className="table-scroll" tabIndex={0}>
              <Table>
                <Table.Header>
                  <Table.Row>
                    {['ws.asset', 'ws.type', 'ws.source', 'ws.hops'].map((k) => (
                      <Table.Head key={k}>{t(k)}</Table.Head>
                    ))}
                  </Table.Row>
                </Table.Header>
                <Table.Body>
                  {q.data.data.map((a) => (
                    <Table.Row key={a.id}>
                      <Table.Cell>
                        {a.name}
                        {manage && a.explicit_binding && (
                          <Button
                            size="sm"
                            disabled={binding.isPending}
                            onClick={() => binding.mutate({ ci: a.id, remove: true })}
                          >
                            {t('ws.unbind')}
                          </Button>
                        )}
                      </Table.Cell>
                      <Table.Cell>{a.ci_type}</Table.Cell>
                      <Table.Cell>
                        {a.source_account || '—'}
                        {a.pool_name && <small className="block text-muted">{a.pool_name}</small>}
                      </Table.Cell>
                      <Table.Cell>{a.depth}</Table.Cell>
                    </Table.Row>
                  ))}
                </Table.Body>
              </Table>
            </div>
            {!q.data.meta.total && <p className="text-muted">{t('ws.noDependencies')}</p>}
            {q.data.meta.total_pages > 1 && (
              <div className="flex gap-2">
                <Button size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>
                  {t('network.prev')}
                </Button>
                <span>
                  {page} / {q.data.meta.total_pages}
                </span>
                <Button size="sm" disabled={page >= q.data.meta.total_pages} onClick={() => setPage(page + 1)}>
                  {t('network.more')}
                </Button>
              </div>
            )}
          </>
        )}
      </ReportQueryState>
      {manage && (
        <details>
          <summary className="text-sm text-link cursor-pointer">{t('ws.bindAsset')}</summary>
          <div className="grid gap-2 pt-2">
            <Input
              label={t('ws.searchAsset')}
              type="search"
              value={term}
              onChange={(e) => {
                search(e.target.value)
                pick('')
              }}
            />
            {term.trim() && (
              <ReportQueryState query={choices}>
                <SelectField
                  label={t('ws.asset')}
                  value={asset}
                  onValueChange={pick}
                  items={[
                    { value: '', label: t('ws.choose') },
                    ...(choices.data || []).map((a) => ({
                      value: a.id,
                      label: a.name + ' · ' + a.source_account,
                    })),
                  ]}
                />
              </ReportQueryState>
            )}
            <Button
              size="sm"
              disabled={!asset || binding.isPending}
              onClick={() => binding.mutate({ ci: asset, remove: false })}
            >
              {t('ws.bindAsset')}
            </Button>
          </div>
        </details>
      )}
      {binding.isError && (
        <p role="alert" className="text-danger">
          {attributeError(binding.error, t('ws.failed'))}
        </p>
      )}
    </section>
  )
}
function SetBinding({ ws, base, d }: { ws: string; base: string; d: Deployment }) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    [name, setName] = useState(d.set_name || d.binding_set_name || ''),
    [module, setModule] = useState(d.module_key || d.binding_module || ''),
    [env, setEnv] = useState(d.bk_set_env ? String(d.bk_set_env) : '')
  const save = useMutation({
    mutationFn: (detach: boolean) =>
      detach
        ? api.delete(base + '/set', { params: { expected_set_id: d.binding_set_id } })
        : api.put(base + '/set', {
            name,
            module_key: module,
            bk_set_env: Number(env),
            expected_set_id: d.binding_set_id || null,
          }),
    onSuccess: () => client.invalidateQueries({ queryKey: ['ws-tree', ws] }),
  })
  return (
    <details>
      <summary className="text-sm text-link cursor-pointer">{t('ws.mapSet')}</summary>
      <form
        className="grid gap-2 py-2"
        onSubmit={(e) => {
          e.preventDefault()
          save.mutate(false)
        }}
      >
        <Input required label={t('ws.set')} value={name} onChange={(e) => setName(e.target.value)} />
        <SelectField
          label={t('ws.setEnvironment')}
          value={env}
          onValueChange={setEnv}
          items={[
            { value: '', label: t('ws.choose') },
            ...[1, 2, 3].map((n) => ({ value: String(n), label: t('ws.env.' + n) })),
          ]}
        />
        <Input required label={t('ws.module')} value={module} onChange={(e) => setModule(e.target.value)} />
        <div className="flex gap-2">
          <Button
            variant="primary"
            size="sm"
            type="submit"
            disabled={save.isPending || !name.trim() || !module.trim() || !env}
          >
            {t('common.save')}
          </Button>
          {d.binding_set_id && (
            <Button size="sm" type="button" disabled={save.isPending} onClick={() => save.mutate(true)}>
              {t('ws.unbind')}
            </Button>
          )}
        </div>
        {save.isError && (
          <p role="alert" className="text-danger">
            {attributeError(save.error, t('ws.failed'))}
          </p>
        )}
      </form>
    </details>
  )
}
