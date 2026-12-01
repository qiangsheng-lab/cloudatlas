import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { typeLabel, type ModelType } from '../../lib/modelTopology'
import PaginationBar from '../../components/PaginationBar'
import { CiPicker } from '../../components/shared/CiPicker'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import { useCanManageCmdb } from '../cmdb/useVisibilityRevision'
import type { PageMeta } from '../../types'

interface Definition {
  key: string
  binary: string
  protocol: string
  address: string
  port: number
}
interface Observation {
  binary: string
  protocol: string
  address: string
  port: number
  pid: number
}
interface Instance {
  instance_id?: string
  ci_id: string
  display_name: string
  expected: Definition
  actual: Observation[]
  observed_at: string | null
  key_fingerprint: string | null
  status: string
}
const endpoint = (p: Pick<Definition, 'protocol' | 'address' | 'port'>) =>
  p.protocol + ' ' + (p.address.includes(':') ? '[' + p.address + ']' : p.address) + ':' + p.port

function Definitions({
  org,
  template,
  version,
  definitions,
  canEdit,
}: {
  org: string
  template: string
  version: number
  definitions: Definition[]
  canEdit: boolean
}) {
  const { t } = useTranslation(),
    client = useQueryClient()
  const [rows, setRows] = useState(definitions)
  const url = '/orgs/' + org + '/service-templates/' + template + '/processes'
  const write = useMutation({
    mutationFn: () => api.put(url, { processes: rows, version }),
    onSuccess: () => client.invalidateQueries({ queryKey: ['process-draft', org, template] }),
  })
  const change = (i: number, patch: Partial<Definition>) =>
    setRows(rows.map((r, n) => (n === i ? { ...r, ...patch } : r)))
  return (
    <form
      className="space-y-3"
      onSubmit={(e) => {
        e.preventDefault()
        write.mutate()
      }}
    >
      <p className="panel-caption">{t('ops.processHint')}</p>
      {rows.map((r, i) => (
        <fieldset key={i} disabled={!canEdit} className="grid gap-2 sm:grid-cols-2 border border-edge rounded p-3">
          <legend className="text-secondary">
            {t('ops.expectation')} {i + 1}
          </legend>
          <Input
            label={t('ops.key')}
            required
            pattern="[a-zA-Z0-9._\-]+"
            maxLength={80}
            value={r.key}
            onChange={(e) => change(i, { key: e.target.value })}
          />
          <Input
            label={t('ops.binary')}
            required
            value={r.binary}
            onChange={(e) => change(i, { binary: e.target.value })}
          />
          <SelectField
            label={t('ops.protocol')}
            value={r.protocol}
            onValueChange={(v) => change(i, { protocol: v })}
            items={['tcp', 'udp'].map((value) => ({ value, label: value.toUpperCase() }))}
          />
          <Input
            label={t('ops.address')}
            required
            value={r.address}
            onChange={(e) => change(i, { address: e.target.value })}
          />
          <Input
            label={t('ops.port')}
            type="number"
            min={1}
            max={65535}
            required
            value={r.port || ''}
            onChange={(e) => change(i, { port: Number(e.target.value) })}
          />
          {canEdit && (
            <Button type="button" onClick={() => setRows(rows.filter((_, n) => n !== i))}>
              {t('ops.removeProcess')}
            </Button>
          )}
        </fieldset>
      ))}
      {canEdit && (
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            onClick={() => setRows([...rows, { key: '', binary: '', protocol: 'tcp', address: '*', port: 0 }])}
          >
            {t('ops.addProcess')}
          </Button>
          <Button type="submit" disabled={write.isPending} variant="primary">
            {t('ops.saveDraft')}
          </Button>
        </div>
      )}
      <MutationStatus error={write.isError} success={write.isSuccess} />
    </form>
  )
}
export function MutationStatus({ error, success = false }: { error: boolean; success?: boolean }) {
  const { t } = useTranslation()
  return error ? (
    <p className="text-danger" role="alert">
      {t('ops.writeError')}
    </p>
  ) : success ? (
    <p className="text-success" role="status">
      {t('ops.saved')}
    </p>
  ) : null
}
export function ProcessDraft({ org, template }: { org: string; template: string }) {
  const { t } = useTranslation(),
    canEdit = useCanManageCmdb(org),
    [open, setOpen] = useState(false)
  const q = useQuery({
    queryKey: ['process-draft', org, template],
    enabled: open,
    queryFn: async ({ signal }) =>
      (
        await api.get<{ data: { version: number; processes: Definition[] } }>(
          '/orgs/' + org + '/service-templates/' + template + '/processes',
          { signal },
        )
      ).data.data,
  })
  return (
    <details className="panel p-3" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{t('ops.expectation')}</summary>
      {open && (
        <ReportQueryState query={q}>
          {q.data && (
            <Definitions
              key={q.data.version}
              org={org}
              template={template}
              version={q.data.version}
              definitions={q.data.processes}
              canEdit={canEdit}
            />
          )}
        </ReportQueryState>
      )}
    </details>
  )
}
export function ProcessInstances({ org, deployment }: { org: string; deployment: string }) {
  const { t } = useTranslation(),
    [page, setPage] = useState(1),
    [perPage, size] = useState(20)
  const q = useQuery({
    queryKey: ['process-instances', org, deployment, page, perPage],
    queryFn: async ({ signal }) =>
      (
        await api.get<{
          data: { hosts: number; definitions: number; revision: number | null; items: Instance[] }
          meta: PageMeta
        }>('/orgs/' + org + '/services/' + deployment + '/process-instances', {
          signal,
          params: { page, per_page: perPage },
        })
      ).data,
  })
  const data = q.data?.data
  return (
    <div className="space-y-3 py-3">
      <ReportQueryState query={q}>
        {data && (
          <>
            <p className="panel-caption">
              {data.revision
                ? t('ops.revisionHosts', {
                    revision: data.revision,
                    hosts: data.hosts,
                    definitions: data.definitions,
                  })
                : t('ops.noRevision')}
            </p>
            {!data.items.length && <p>{t('ops.noInstances')}</p>}
            <ul>
              {data.items.map((r) => (
                <li key={r.instance_id ?? r.ci_id + r.expected.key} className="border-b border-edge py-2">
                  <strong>
                    {r.display_name} · {r.expected.binary}
                  </strong>{' '}
                  <span className={r.status === 'matched' ? 'text-success' : 'text-warning'}>
                    {t('ops.' + r.status)}
                  </span>
                  <p>
                    {t('ops.expected')} {endpoint(r.expected)}
                  </p>
                  {r.actual.map((a, i) => (
                    <p key={i}>
                      {t('ops.observed')} {endpoint(a)} · PID {a.pid}
                    </p>
                  ))}
                  {r.observed_at && (
                    <p className="panel-caption">
                      {t('ops.verifiedAt')}{' '}
                      <time dateTime={r.observed_at}>{new Date(r.observed_at).toLocaleString()}</time> ·{' '}
                      {t('ops.signer')} <code>{r.key_fingerprint?.slice(0, 16)}</code>
                    </p>
                  )}
                </li>
              ))}
            </ul>
            {q.data && q.data.meta.total > 0 && (
              <PaginationBar
                total={q.data.meta.total}
                page={page}
                perPage={perPage}
                totalPages={q.data.meta.total_pages}
                onPageChange={setPage}
                onPerPageChange={(n) => {
                  size(n)
                  setPage(1)
                }}
              />
            )}
          </>
        )}
      </ReportQueryState>
    </div>
  )
}
function Observer({ org, host }: { org: string; host: string }) {
  const { t } = useTranslation(),
    client = useQueryClient(),
    base = '/orgs/' + org + '/cis/' + host
  const q = useQuery({
    queryKey: ['process-observer', org, host],
    queryFn: async ({ signal }) =>
      (
        await api.get<{ data: { version: number; public_key: string | null } }>(base + '/process-observer', {
          signal,
        })
      ).data.data,
  })
  const [key, setKey] = useState(''),
    [file, setFile] = useState<File | null>(null)
  const enroll = useMutation({
    mutationFn: () => api.put(base + '/process-observer', { version: q.data?.version, public_key: key.trim() }),
    onSuccess: () => {
      setKey('')
      void client.invalidateQueries({ queryKey: ['process-observer', org, host] })
    },
  })
  const upload = useMutation({
    mutationFn: async () => {
      if (!file || file.size > 1_400_000) throw Error('Invalid report')
      return api.post(base + '/process-observations', JSON.parse(await file.text()))
    },
    onSuccess: () => client.invalidateQueries({ queryKey: ['process-instances', org] }),
  })
  return (
    <ReportQueryState query={q}>
      {q.data && (
        <div className="space-y-4">
          {q.data.public_key && (
            <p className="break-all text-secondary">
              {t('ops.enrolled')} <code>{q.data.public_key}</code>
            </p>
          )}
          <form
            className="space-y-2"
            onSubmit={(e) => {
              e.preventDefault()
              enroll.mutate()
            }}
          >
            <Input required label={t('ops.pubkey')} value={key} onChange={(e) => setKey(e.target.value)} />
            <Button type="submit" disabled={enroll.isPending}>
              {t('ops.enroll')}
            </Button>
            <MutationStatus error={enroll.isError} success={enroll.isSuccess} />
          </form>
          {q.data.public_key && (
            <form
              className="space-y-2"
              onSubmit={(e) => {
                e.preventDefault()
                upload.mutate()
              }}
            >
              <label className="block">
                {t('ops.report')}
                <input
                  type="file"
                  required
                  accept=".json,application/json"
                  className="block"
                  onChange={(e) => setFile(e.target.files?.[0] ?? null)}
                />
              </label>
              <Button type="submit" disabled={upload.isPending}>
                {t('ops.upload')}
              </Button>
              <MutationStatus error={upload.isError} success={upload.isSuccess} />
            </form>
          )}
        </div>
      )}
    </ReportQueryState>
  )
}
export function HostCollection({ org }: { org: string }) {
  const { t } = useTranslation(),
    [host, setHost] = useState(''),
    [open, setOpen] = useState(false),
    [kind, setKind] = useState('')
  const types = useQuery({
    queryKey: ['ci-types-list', org],
    enabled: open,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: ModelType[] }>('/orgs/' + org + '/ci-types', { signal })).data.data,
  })
  const options = (types.data ?? [])
    .filter((t) => ['cloud_instance', 'on_prem_server', 'k8s_node'].includes(t.name))
    .map((n) => ({ value: n.id, label: typeLabel(n, t) }))
  const selected = kind || options[0]?.value || ''
  return (
    <details className="panel p-4 space-y-3" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{t('ops.collection')}</summary>
      {open && (
        <>
          <p className="panel-caption">{t('ops.collectHint')}</p>
          <ReportQueryState query={types}>
            {options.length > 0 && (
              <>
                <SelectField
                  label={t('ops.hostType')}
                  value={selected}
                  items={options}
                  onValueChange={(v) => {
                    setKind(v)
                    setHost('')
                  }}
                />
                <CiPicker
                  key={selected}
                  orgId={org}
                  ciTypeId={selected}
                  excludeIds={[]}
                  value={host}
                  onChange={setHost}
                  placeholder={t('ops.host')}
                />
              </>
            )}
            {types.isSuccess && !options.length && <p>{t('ops.noHostType')}</p>}
          </ReportQueryState>
          {host && <Observer key={host} org={org} host={host} />}
        </>
      )}
    </details>
  )
}

export function PinnedProcesses({ org, deployment }: { org: string; deployment: string }) {
  const { t } = useTranslation(),
    [open, setOpen] = useState(false)
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{t('ops.pinnedProcesses')}</summary>
      {open && <ProcessInstances org={org} deployment={deployment} />}
    </details>
  )
}
