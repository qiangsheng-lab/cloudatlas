import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { Table } from '@cloudflare/kumo/components/table'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import api from '../../lib/api'
import type { PageMeta } from '../../types'
import PaginationBar from '../../components/PaginationBar'
import { SelectField } from '../../components/shared/SelectField'
import { PageTabs } from '../../components/shared/PageTabs'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { useOrgStore } from '../../store/orgStore'
import { attributeError } from '../cmdb/AttributeFields'
import { Directories, Rules } from './Rules'
import { choices, qualifiedDeployments, type Stage, type Target, type Inventory, type Preview, type Rule } from './types'

const stages: Stage[] = ['public', 'idle', 'deployed', 'legacy']
const readable = (v: unknown) => (v == null ? '—' : typeof v === 'object' ? JSON.stringify(v) : String(v))
export default function HostPool() {
  const org = useOrgStore((s) => s.currentOrg),
    { t } = useTranslation()
  return org ? <Explorer key={org.id} orgId={org.id} /> : <p>{t('dashboard.selectWorkspace')}</p>
}
function Explorer({ orgId }: { orgId: string }) {
  const { t } = useTranslation(),
    client = useQueryClient()
  const [tab, setTab] = useState('hosts'),
    [filter, setFilter] = useState(''),
    [dir, setDir] = useState(''),
    [biz, setBiz] = useState(''),
    [dep, setDep] = useState(''),
    [type, setType] = useState(''),
    [search, setSearch] = useState('')
  const [page, setPage] = useState(1),
    [size, setSize] = useState(20),
    [ids, setIds] = useState<string[]>([]),
    [action, setAction] = useState('move'),
    [stage, setStage] = useState('idle'),
    [destination, setDestination] = useState(''),
    [overwrite, setOverwrite] = useState(false),
    [template, setTemplate] = useState('')
  const base = `/orgs/${orgId}/cmdb/host-pool`
  const params = {
    stage: filter || undefined,
    directory: dir || undefined,
    business: biz || undefined,
    deployment: dep || undefined,
    ci_type_id: type || undefined,
    template: (action === 'reapply' && template) || undefined,
    search: search.trim() || undefined,
    page,
    per_page: size,
  }
  const query = useQuery({
    queryKey: ['host-pool', orgId, params],
    placeholderData: keepPreviousData,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Inventory; meta: PageMeta }>(base, { params, signal })).data,
  })
  const data = query.data?.data
  const deployments = data ? qualifiedDeployments(data) : []
  const target: Target =
    stage === 'public'
      ? { stage, directory_id: destination || null }
      : stage === 'idle'
        ? { stage, business_id: destination || null }
        : { stage: 'deployed', deployment_id: destination || null }
  const request = { ci_ids: ids, action, target, replace_existing: overwrite }
  const requestKey = JSON.stringify(request)
  const preview = useMutation({
    mutationFn: async () => ({
      key: requestKey,
      ...(await api.post<{ data: Preview }>(base + '/preview', request)).data,
    }),
  })
  const apply = useMutation({
    mutationFn: async (id: string) =>
      (
        await api.post<{ data: { items: { ci_id: string; status: string; reason?: string }[] } }>(
          base + '/apply',
          { operation_id: id }
        )
      ).data.data,
    onSuccess: () => {
      for (const k of [
        'host-pool',
        'cmdb',
        'workspace-catalog',
        'service-cis',
        'cmdb-dependencies',
        'cmdb-business-impact',
        'governance',
        'cmdb-stats',
        'scope-activity',
        'scope-costs',
        'cmdb-relationship-overview',
        'ci-topology-connections',
        'ci-history',
      ])
        void client.invalidateQueries({ queryKey: [k, orgId] })
    },
  })
  const planned = preview.data?.key === requestKey ? preview.data.data : undefined
  function clear() {
    setIds([])
    preview.reset()
    apply.reset()
  }
  function reset() {
    clear()
    setPage(1)
  }
  function review(rule: Rule) {
    reset()
    setTab('hosts')
    setFilter('')
    setDir('')
    setBiz('')
    setSearch('')
    setType(rule.ci_type_id)
    setAction('reapply')
    setStage('deployed')
    const matches = data?.deployments.filter((d) => d.template_id === rule.template_id)
    const dest = rule.deployment_id || (matches?.length === 1 ? matches[0].id : '')
    setTemplate(rule.template_id ?? '')
    setDep(dest)
    setDestination(dest)
    setOverwrite(false)
  }
  function place(n: Target | undefined) {
    if (!n || !data) return '—'
    const record = n.directory_id
      ? data.directories.find((x) => x.id === n.directory_id)
      : n.deployment_id
        ? deployments.find((x) => x.id === n.deployment_id)
        : n.business_id
          ? data.businesses.find((x) => x.id === n.business_id)
          : undefined
    return [t('hostPool.stage.' + n.stage), record?.name ?? n.directory_id ?? n.deployment_id ?? n.business_id]
      .filter(Boolean)
      .join(' · ')
  }
  const options = <T extends { id: string; name: string }>(rs: T[]) => [
    { value: '', label: t('catalog.all') },
    ...choices(rs),
  ]
  return (
    <div className="space-y-4">
      <header className="page-header">
        <h1 className="page-title">{t('hostPool.title')}</h1>
        <p className="page-description">{t('hostPool.description')}</p>
      </header>
      <ReportQueryState query={query}>
        {data && query.data && (
          <>
            {data.writable && (
              <PageTabs
                value={tab}
                onValueChange={setTab}
                tabs={['hosts', 'rules', 'directories'].map((value) => ({ value, label: t('hostPool.' + value) }))}
              />
            )}
            {tab === 'rules' && data.writable ? (
              <Rules
                orgId={orgId}
                data={data}
                reload={() => {
                  void client.invalidateQueries({ queryKey: ['host-pool', orgId] })
                }}
                review={review}
              />
            ) : tab === 'directories' && data.writable ? (
              <Directories
                orgId={orgId}
                data={data}
                reload={() => {
                  void client.invalidateQueries({ queryKey: ['host-pool', orgId] })
                }}
              />
            ) : (
              <section className="panel space-y-4 p-4">
                <div className="flex flex-wrap gap-2">
                  {['', ...stages].map((st) => (
                    <button
                      key={st}
                      className="rounded border border-edge px-3 py-2 text-sm aria-pressed:border-accent aria-pressed:bg-accent-soft"
                      aria-pressed={filter === st}
                      onClick={() => {
                        setFilter(st)
                        setDir('')
                        setBiz('')
                        setDep('')
                        setTemplate('')
                        reset()
                      }}
                    >
                      {st ? t('hostPool.stage.' + st) : t('catalog.all')} ·{' '}
                      {st
                        ? (data.stages[st as Stage] ?? 0)
                        : Object.values(data.stages).reduce<number>((a, n) => a + (n ?? 0), 0)}
                    </button>
                  ))}
                </div>
                <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
                  <Input
                    type="search"
                    label={t('common.search')}
                    value={search}
                    onChange={(e) => {
                      setSearch(e.target.value)
                      reset()
                    }}
                  />
                  <SelectField
                    label={t('hostPool.model')}
                    value={type}
                    onValueChange={(v) => {
                      setType(v)
                      reset()
                    }}
                    items={options(data.host_types)}
                  />
                  {filter === 'public' && (
                    <SelectField
                      label={t('hostPool.directory')}
                      value={dir}
                      items={options(data.directories)}
                      onValueChange={(v) => {
                        setDir(v)
                        reset()
                      }}
                    />
                  )}
                  {(filter === 'idle' || filter === 'deployed') && (
                    <SelectField
                      label={t('hostPool.business')}
                      value={biz}
                      items={options(data.businesses)}
                      onValueChange={(v) => {
                        setBiz(v)
                        setDep('')
                        reset()
                      }}
                    />
                  )}
                  {(filter === 'deployed' || action === 'reapply') && (
                    <SelectField
                      label={t('hostPool.filterModule')}
                      value={dep}
                      items={options(
                        deployments.filter(
                          (d) => (!biz || d.business_id === biz) && (!template || d.template_id === template)
                        )
                      )}
                      onValueChange={(v) => {
                        setDep(v)
                        if (action === 'reapply') setDestination(v)
                        reset()
                      }}
                    />
                  )}
                </div>
                {filter === 'legacy' && <p className="panel-caption">{t('hostPool.legacyHint')}</p>}
                <div className="table-scroll" tabIndex={0} role="region" aria-label={t('hostPool.hosts')}>
                  <Table>
                    <Table.Header>
                      <Table.Row>
                        {data.writable && (
                          <Table.Head>
                            <input
                              type="checkbox"
                              aria-label={t('hostPool.selectPage')}
                              checked={!!data.items.length && data.items.every((h) => ids.includes(h.id))}
                              onChange={(e) => {
                                setIds(e.target.checked ? data.items.map((h) => h.id) : [])
                                apply.reset()
                              }}
                            />
                          </Table.Head>
                        )}
                        <Table.Head>{t('catalog.name')}</Table.Head>
                        <Table.Head>{t('hostPool.model')}</Table.Head>
                        <Table.Head>{t('hostPool.placement')}</Table.Head>
                      </Table.Row>
                    </Table.Header>
                    <Table.Body>
                      {data.items.map((h) => (
                        <Table.Row key={h.id}>
                          {data.writable && (
                            <Table.Cell>
                              <input
                                type="checkbox"
                                checked={ids.includes(h.id)}
                                aria-label={h.name}
                                onChange={() => {
                                  setIds((id) =>
                                    id.includes(h.id) ? id.filter((x) => x !== h.id) : [...id, h.id]
                                  )
                                  apply.reset()
                                }}
                              />
                            </Table.Cell>
                          )}
                          <Table.Cell>
                            <Link className="text-link" to={'/ci-topology?view=graph&ci=' + h.id}>
                              {h.name}
                            </Link>
                            {h.cloud_resource_id && (
                              <small className="block text-muted">{h.cloud_resource_id}</small>
                            )}
                          </Table.Cell>
                          <Table.Cell>{data.host_types.find((x) => x.id === h.ci_type_id)?.name}</Table.Cell>
                          <Table.Cell>{place(h)}</Table.Cell>
                        </Table.Row>
                      ))}
                    </Table.Body>
                  </Table>
                </div>
                {!data.items.length && <p role="status">{t('governance.noRows')}</p>}
                <PaginationBar
                  total={query.data.meta.total}
                  totalPages={query.data.meta.total_pages}
                  page={page}
                  perPage={size}
                  onPageChange={(v) => {
                    setPage(v)
                    clear()
                  }}
                  onPerPageChange={(v) => {
                    setSize(v)
                    reset()
                  }}
                />
                {data.writable && ids.length > 0 && (
                  <div className="space-y-3 rounded border border-edge p-3">
                    <h3 className="panel-title">{t('hostPool.selected', { count: ids.length })}</h3>
                    <div className="grid gap-2 sm:grid-cols-3">
                      <SelectField
                        label={t('common.actions')}
                        value={action}
                        onValueChange={(v) => {
                          setAction(v)
                          setTemplate('')
                          setDestination(v === 'reapply' ? dep : '')
                          if (v === 'reapply') setStage('deployed')
                          apply.reset()
                        }}
                        items={['move', 'reapply'].map((value) => ({ value, label: t('hostPool.' + value) }))}
                      />
                      {action === 'move' && (
                        <SelectField
                          label={t('hostPool.targetStage')}
                          value={stage}
                          items={stages
                            .filter((k) => k !== 'legacy')
                            .map((value) => ({ value, label: t('hostPool.stage.' + value) }))}
                          onValueChange={(v) => {
                            setStage(v)
                            setDestination('')
                            apply.reset()
                          }}
                        />
                      )}
                      <SelectField
                        label={t('hostPool.target')}
                        value={destination}
                        onValueChange={(v) => {
                          setDestination(v)
                          apply.reset()
                        }}
                        items={
                          stage === 'public'
                            ? [{ value: '', label: t('hostPool.rootDirectory') }, ...choices(data.directories)]
                            : stage === 'idle'
                              ? choices(data.businesses)
                              : choices(deployments.filter((d) => !template || d.template_id === template))
                        }
                      />
                    </div>
                    {stage === 'deployed' && (
                      <label className="inline-flex items-center gap-2 text-sm">
                        <input
                          type="checkbox"
                          checked={overwrite}
                          onChange={(e) => {
                            setOverwrite(e.target.checked)
                            apply.reset()
                          }}
                        />
                        {t('hostPool.overwrite')}
                      </label>
                    )}
                    <div>
                      <Button
                        disabled={
                          query.isPlaceholderData ||
                          preview.isPending ||
                          apply.isPending ||
                          (!destination && stage !== 'public')
                        }
                        onClick={() => {
                          apply.reset()
                          preview.mutate()
                        }}
                      >
                        {t('governance.preview')}
                      </Button>
                    </div>
                    {preview.isError && <p role="alert">{attributeError(preview.error, t('hostPool.failed'))}</p>}
                    {planned && (
                      <div className="space-y-2">
                        <ul className="max-h-96 space-y-2 overflow-auto">
                          {planned.items.map((h) => (
                            <li key={h.ci_id} className="rounded bg-subtle p-3 text-sm">
                              <strong>{h.name ?? h.ci_id}</strong>
                              <p>
                                {place(h.before)} → {action === 'reapply' ? place(h.before) : place(h.target)}
                              </p>
                              {!!h.retained_bindings?.length && (
                                <p>
                                  {t('hostPool.retained')} ·{' '}
                                  {h.retained_bindings
                                    .map((x) => {
                                      const name = deployments.find((d) => d.id === x.deployment_id)?.name ?? x.name
                                      return x.role ? `${name} (${x.role})` : name
                                    })
                                    .join(', ')}
                                </p>
                              )}
                              {h.adds_binding && <p>{t('hostPool.addsBinding')}</p>}
                              {h.removes_binding && <p>{t('hostPool.removesBinding')}</p>}
                              {h.changes.map((f) => (
                                <p key={f.field}>
                                  <strong>{f.field}</strong> · {readable(f.before)} →{' '}
                                  {h.conflicts.some((c) => c.code === 'rule_conflict' && c.field === f.field)
                                    ? t('hostPool.unresolvedValue')
                                    : readable(f.after)}{' '}
                                  {f.sources.map((source) => {
                                    const name =
                                      (source.template_id ? data.templates : deployments).find(
                                        (x) => x.id === (source.template_id ?? source.deployment_id)
                                      )?.name ?? source.rule_id
                                    return (
                                      <small key={source.rule_id} className="ms-2 text-muted">
                                        {source.template_id ? t('hostPool.template') : t('hostPool.deployment')} ·{' '}
                                        {name} {source.revision ? 'v' + source.revision : ''} ·{' '}
                                        {readable(source.value)}
                                      </small>
                                    )
                                  })}
                                </p>
                              ))}
                              {h.conflicts.map((c, i) => (
                                <p key={i} className="text-warning">
                                  {t('hostPool.conflict.' + c.code, { defaultValue: c.code })} {c.field} {c.detail}
                                </p>
                              ))}
                            </li>
                          ))}
                        </ul>
                        <Button
                          variant="primary"
                          disabled={
                            apply.isPending ||
                            apply.isSuccess ||
                            planned.items.every((i) => i.conflicts.length > 0)
                          }
                          onClick={() => apply.mutate(planned.operation_id)}
                        >
                          {t('governance.apply')}
                        </Button>
                      </div>
                    )}
                    {apply.isError && <p role="alert">{attributeError(apply.error, t('hostPool.failed'))}</p>}
                    {apply.data && (
                      <ul role="status">
                        {apply.data.items.map((h) => (
                          <li key={h.ci_id}>
                            {planned?.items.find((i) => i.ci_id === h.ci_id)?.name ?? h.ci_id} ·{' '}
                            {t('governance.' + h.status)}{' '}
                            {h.reason && t('hostPool.conflict.' + h.reason, { defaultValue: h.reason })}
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}
              </section>
            )}
          </>
        )}
      </ReportQueryState>
    </div>
  )
}
