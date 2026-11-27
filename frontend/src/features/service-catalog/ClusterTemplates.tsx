import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { newUuid } from '../../lib/uuid'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { MutationStatus } from './ProcessInventory'
interface Item {
  id: string
  name: string
}
interface Header {
  catalog_nodes?: Item[]
  logical_services?: Item[]
  templates: Item[]
  service_revisions: (Item & { revision: number })[]
  deployments: Item[]
}
interface Module {
  key: string
  name: string
  catalog_node_id?: string
  service_revision_id: string
}
interface Revision {
  id: string
  revision: number
  modules: Module[]
}
interface NewDeployment {
  name: string
  catalog_service_id: string
}
interface Target extends Item {
  create_deployments?: Record<string, NewDeployment>
  deployments: Record<string, string>
}
interface Revisions {
  revisions: Revision[]
  instances: (Target & { revision: number })[]
}
interface Preview {
  operation_id: string
  fingerprint: string
  blocked: boolean
  targets: {
    id: string
    name: string
    modules: {
      key: string
      name?: string
      action: string
      instances?: number
      outside_node?: boolean
      create_deployment?: NewDeployment
      occupied?: boolean
      comparison?: { deployment: string; items: { missing: number; excess: number }[] }
    }[]
  }[]
}

function BatchSync({
  url,
  revision,
  instances,
  deps,
  logical,
}: {
  url: string
  revision: Revision
  instances: Target[]
  deps: Item[]
  logical: Item[]
}) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    [targets, setTargets] = useState<Target[]>([])
  const [plan, setPlan] = useState<Preview | null>(null)
  function edit(next: Target[]) {
    setTargets(next)
    setPlan(null)
    apply.reset()
    preview.reset()
  }
  function change(i: number, patch: Partial<Target>) {
    edit(targets.map((r, n) => (i === n ? { ...r, ...patch } : r)))
  }
  const base = url + '/' + revision.id
  const preview = useMutation({
    mutationFn: async () => (await api.post<{ data: Preview }>(base + '/preview', { targets })).data.data,
    onSuccess: setPlan,
  })
  const apply = useMutation({
    mutationFn: () =>
      api.post(base + '/apply', { targets, fingerprint: plan?.fingerprint, operation_id: plan?.operation_id }),
    onSuccess: () => {
      setPlan(null)
      setTargets([])
      void client.invalidateQueries({ queryKey: ['cluster-templates'] })
      void client.invalidateQueries({ queryKey: ['workspace-catalog'] })
      void client.invalidateQueries({ queryKey: ['cmdb-perspective-subjects'] })
      void client.invalidateQueries({ queryKey: ['cluster-revisions'] })
      void client.invalidateQueries({ queryKey: ['process-instances'] })
      void client.invalidateQueries({ queryKey: ['template-diff'] })
    },
  })
  const locked = apply.isPending || preview.isPending
  const target = (row: Target) => ({
    ...row,
    deployments: Object.fromEntries(revision.modules.map((m) => [m.key, row.deployments[m.key] ?? ''])),
  })
  return (
    <div className="space-y-3">
      <h4 className="panel-title">{t('ops.sync')}</h4>
      <form
        className="space-y-3"
        onSubmit={(e) => {
          e.preventDefault()
          preview.mutate()
        }}
      >
        <fieldset disabled={locked} className="space-y-2">
          <legend>{t('ops.targets')}</legend>
          {instances.map((i) => (
            <label key={i.id} className="block">
              <input
                type="checkbox"
                checked={targets.some((v) => v.id === i.id)}
                onChange={(e) =>
                  edit(e.target.checked ? [...targets, target(i)] : targets.filter((v) => v.id !== i.id))
                }
              />{' '}
              {i.name}
            </label>
          ))}
          <Button
            type="button"
            onClick={() => edit([...targets, target({ id: newUuid(), name: '', deployments: {} })])}
          >
            {t('ops.newTarget')}
          </Button>
          {targets.map((row, i) => (
            <fieldset className="space-y-2 border rounded border-edge p-3" key={row.id}>
              <legend>
                {t('ops.target')} {i + 1}
              </legend>
              <Input
                required
                maxLength={160}
                label={t('ops.targetName')}
                value={row.name}
                onChange={(e) => change(i, { name: e.target.value })}
              />
              {revision.modules.map((m) => {
                const spec = row.create_deployments?.[m.key]
                const patchSpec = (patch: Partial<NewDeployment>) =>
                  change(i, { create_deployments: { ...row.create_deployments, [m.key]: { ...spec!, ...patch } } })
                const pick = (v: string) => {
                  const entries = { ...row.create_deployments }
                  delete entries[m.key]
                  if (v === 'new') entries[m.key] = { name: '', catalog_service_id: '' }
                  change(i, {
                    deployments: { ...row.deployments, [m.key]: v === 'new' ? newUuid() : v },
                    create_deployments: Object.keys(entries).length ? entries : undefined,
                  })
                }
                return (
                  <div key={m.key} className="space-y-2">
                    <SelectField
                      required
                      label={m.name + ' · ' + t('ops.deployment')}
                      value={spec ? 'new' : row.deployments[m.key] || ''}
                      onValueChange={pick}
                      items={[
                        { value: '', label: t('ops.choose') },
                        ...(logical.length ? [{ value: 'new', label: t('ops.createDeployment') }] : []),
                        ...deps.map((d) => ({ value: d.id, label: d.name })),
                      ]}
                    />
                    {spec && (
                      <>
                        <Input
                          label={t('ops.deploymentName')}
                          required
                          maxLength={160}
                          value={spec.name}
                          onChange={(e) => patchSpec({ name: e.target.value })}
                        />
                        <SelectField
                          required
                          label={t('ops.logicalService')}
                          value={spec.catalog_service_id}
                          onValueChange={(v) => patchSpec({ catalog_service_id: v })}
                          items={[
                            { value: '', label: t('ops.choose') },
                            ...logical.map((s) => ({ value: s.id, label: s.name })),
                          ]}
                        />
                      </>
                    )}
                  </div>
                )
              })}
              <Button type="button" size="sm" onClick={() => edit(targets.filter((_, j) => i !== j))}>
                {t('ops.removeTarget')}
              </Button>
            </fieldset>
          ))}
        </fieldset>
        <Button type="submit" disabled={!targets.length || locked}>
          {t('ops.preview')}
        </Button>
      </form>
      <MutationStatus error={preview.isError || apply.isError} success={apply.isSuccess} />
      {plan && (
        <div className="space-y-2">
          <h4 className="panel-title">{t('ops.previewResults')}</h4>
          {plan.targets.map((r) => (
            <div key={r.id}>
              <strong>{r.name}</strong>
              <ul>
                {r.modules.map((m) => (
                  <li key={m.key}>
                    {m.name ?? m.key} · {t('ops.' + m.action)}
                    {m.comparison && ' · ' + m.comparison.deployment}
                    {m.instances !== undefined &&
                      ' · ' + t('ops.affected', { count: m.action === 'keep' ? 0 : m.instances })}
                    {m.occupied && ' · ' + t('ops.occupied')}
                    {m.outside_node && ' · ' + t('ops.outsideNode')}
                    {m.create_deployment &&
                      ' · ' +
                        t('ops.willCreate', {
                          name:
                            logical.find((s) => s.id === m.create_deployment?.catalog_service_id)?.name ??
                            m.create_deployment.catalog_service_id,
                        })}
                    {m.comparison?.items.some((x) => x.excess || x.missing) && ' · ' + t('ops.countConflict')}
                  </li>
                ))}
              </ul>
            </div>
          ))}
          {plan.blocked && <p role="alert">{t('ops.blocked')}</p>}
          <Button variant="primary" disabled={plan.blocked || locked} onClick={() => apply.mutate()}>
            {t('ops.apply')}
          </Button>
        </div>
      )}
    </div>
  )
}
function Editor({ base, id, header, canManage }: { base: string; id: string; header: Header; canManage: boolean }) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    url = base + '/' + id + '/revisions'
  const q = useQuery({
    queryKey: ['cluster-revisions', url],
    queryFn: async ({ signal }) => (await api.get<{ data: Revisions }>(url, { signal })).data.data,
  })
  const [selected, choose] = useState(''),
    [draft, setDraft] = useState<Module[] | null>(null)
  const revision = q.data?.revisions.find((r) => r.id === selected) ?? q.data?.revisions[0]
  const modules = draft ?? revision?.modules ?? []
  const publish = useMutation({
    mutationFn: async () => (await api.post<{ data: { id: string } }>(url, { modules })).data.data,
    onSuccess: (r) => {
      choose(r.id)
      setDraft(null)
      void client.invalidateQueries({ queryKey: ['cluster-revisions', url] })
    },
  })
  function change(i: number, p: Partial<Module>) {
    setDraft(modules.map((m, j) => (j === i ? { ...m, ...p } : m)))
  }
  return (
    <ReportQueryState query={q}>
      {q.data && (
        <div className="space-y-4">
          {!!q.data.revisions.length && (
            <SelectField
              label={t('ops.clusterRevision')}
              value={revision?.id ?? ''}
              onValueChange={(v) => {
                choose(v)
                setDraft(null)
              }}
              items={q.data.revisions.map((r) => ({ value: r.id, label: 'v' + r.revision }))}
            />
          )}
          {canManage && (
            <form
              className="space-y-2"
              onSubmit={(e) => {
                e.preventDefault()
                publish.mutate()
              }}
            >
              {modules.map((m, i) => (
                <fieldset key={i} className="grid gap-2 sm:grid-cols-2 border rounded border-edge p-2">
                  <legend>
                    {t('ops.module')} {i + 1}
                  </legend>
                  <Input
                    required
                    label={t('ops.key')}
                    value={m.key}
                    onChange={(e) => change(i, { key: e.target.value })}
                  />
                  <Input
                    required
                    label={t('ops.moduleName')}
                    value={m.name}
                    onChange={(e) => change(i, { name: e.target.value })}
                  />
                  <SelectField
                    label={t('ops.serviceRevision')}
                    required
                    value={m.service_revision_id}
                    items={[
                      { value: '', label: t('ops.choose') },
                      ...header.service_revisions.map((r) => ({
                        value: r.id,
                        label: r.name + ' · v' + r.revision,
                      })),
                    ]}
                    onValueChange={(v) => change(i, { service_revision_id: v })}
                  />
                  <SelectField
                    label={t('ops.moduleGroup')}
                    value={m.catalog_node_id || ''}
                    items={[
                      { value: '', label: t('ops.anyGroup') },
                      ...(header.catalog_nodes ?? []).map((n) => ({ value: n.id, label: n.name })),
                    ]}
                    onValueChange={(v) => change(i, { catalog_node_id: v || undefined })}
                  />
                  <Button type="button" onClick={() => setDraft(modules.filter((_, j) => j !== i))}>
                    {t('ops.removeModule')}
                  </Button>
                </fieldset>
              ))}
              <div className="flex flex-wrap gap-2">
                <Button
                  type="button"
                  onClick={() => setDraft([...modules, { key: '', name: '', service_revision_id: '' }])}
                >
                  {t('ops.addModule')}
                </Button>
                <Button type="submit" disabled={!modules.length || publish.isPending}>
                  {t('ops.publish')}
                </Button>
              </div>
              <MutationStatus error={publish.isError} success={publish.isSuccess} />
            </form>
          )}
          {!canManage && revision && (
            <ul>
              {revision.modules.map((m) => (
                <li key={m.key}>
                  {m.name} · {header.service_revisions.find((r) => r.id === m.service_revision_id)?.name ?? m.key}
                </li>
              ))}
            </ul>
          )}
          {revision && canManage && (
            <BatchSync
              key={revision.id}
              url={url}
              revision={revision}
              instances={q.data.instances}
              deps={header.deployments}
              logical={header.logical_services ?? []}
            />
          )}
        </div>
      )}
    </ReportQueryState>
  )
}
export function ClusterTemplates({ org, canManage }: { org: string; canManage: boolean }) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    [open, setOpen] = useState(false),
    [id, setId] = useState(''),
    [name, setName] = useState('')
  const base = '/orgs/' + org + '/cmdb/cluster-templates'
  const q = useQuery({
    queryKey: ['cluster-templates', org],
    enabled: open,
    queryFn: async ({ signal }) => (await api.get<{ data: Header }>(base, { signal })).data.data,
  })
  const create = useMutation({
    mutationFn: async () => (await api.post<{ data: Item }>(base, { name: name.trim() })).data.data,
    onSuccess: (r) => {
      setId(r.id)
      setName('')
      void client.invalidateQueries({ queryKey: ['cluster-templates', org] })
    },
  })
  return (
    <details className="panel p-4 space-y-3" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{t('ops.clusters')}</summary>
      {open && (
        <ReportQueryState query={q}>
          {q.data && (
            <>
              <p className="panel-caption">{t('ops.clusterHint')}</p>
              {canManage && (
                <form
                  className="flex flex-wrap items-end gap-2"
                  onSubmit={(e) => {
                    e.preventDefault()
                    create.mutate()
                  }}
                >
                  <Input
                    label={t('ops.clusterName')}
                    required
                    maxLength={160}
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                  />
                  <Button type="submit" disabled={create.isPending}>
                    {t('ops.createCluster')}
                  </Button>
                </form>
              )}
              <MutationStatus error={create.isError} />
              <SelectField
                label={t('ops.clusters')}
                value={id}
                items={[
                  { value: '', label: t('ops.choose') },
                  ...q.data.templates.map((v) => ({ value: v.id, label: v.name })),
                ]}
                onValueChange={setId}
              />
              {id && <Editor key={id} base={base} id={id} header={q.data} canManage={canManage} />}
            </>
          )}
        </ReportQueryState>
      )}
    </details>
  )
}
