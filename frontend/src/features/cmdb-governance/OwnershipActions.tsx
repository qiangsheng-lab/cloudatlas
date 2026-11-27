import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'

export interface Policy {
  ci_type_id: string
  name: string
  mode: string
  roles: string[]
  ancestor_kinds: string[]
}
const split = (s: string) =>
  s
    .split(',')
    .map((x) => x.trim())
    .filter(Boolean)
export function PolicyEditor({ orgId, policies }: { orgId: string; policies: Policy[] }) {
  const { t } = useTranslation(),
    client = useQueryClient()
  const [id, setId] = useState(''),
    [mode, setMode] = useState('direct'),
    [roles, setRoles] = useState(''),
    [kinds, setKinds] = useState('')
  const save = useMutation({
    mutationFn: () =>
      api.put(`/orgs/${orgId}/cmdb/ownership/policies`, {
        ci_type_id: id,
        mode,
        roles: split(roles),
        ancestor_kinds: mode === 'inherit' ? split(kinds) : [],
      }),
    onSuccess: () => client.invalidateQueries({ queryKey: ['governance', orgId] }),
  })
  const choose = (v: string) => {
    const policy = policies.find((p) => p.ci_type_id === v)
    setId(v)
    setMode(policy?.mode ?? 'unset')
    setRoles(policy?.roles.join(', ') ?? '')
    setKinds(policy?.ancestor_kinds.join(', ') ?? '')
    save.reset()
  }
  return (
    <details>
      <summary className="cursor-pointer text-sm text-accent">{t('governance.policies')}</summary>
      <div className="mt-2 grid gap-3 sm:grid-cols-2">
        <SelectField
          label={t('governance.model')}
          value={id}
          onValueChange={choose}
          items={policies.map((p) => ({ value: p.ci_type_id, label: p.name }))}
        />
        <SelectField
          label={t('governance.policy')}
          value={mode}
          onValueChange={setMode}
          items={['unset', 'direct', 'inherit', 'exempt'].map((value) => ({
            value,
            label: t('governance.' + value),
          }))}
        />
        <Input label={t('governance.roles')} value={roles} onChange={(e) => setRoles(e.target.value)} />
        {mode === 'inherit' && (
          <Input label={t('governance.path')} value={kinds} onChange={(e) => setKinds(e.target.value)} />
        )}
        <div>
          <Button
            size="sm"
            disabled={!id || save.isPending || (mode === 'inherit' && !split(kinds).length)}
            onClick={() => save.mutate()}
          >
            {t('common.save')}
          </Button>
        </div>
        {save.isError && <p role="alert">{t('governance.failed')}</p>}
        {save.isSuccess && <p role="status">{t('governance.saved')}</p>}
      </div>
    </details>
  )
}
type Choice = { id: string; name: string }
type Preview = {
  operation_id: string
  target: string | null
  creates_default: boolean
  rows: {
    ci_id: string
    name: string
    reason: string | null
    before: { deployment_id: string; role: string | null }[]
  }[]
}
type Outcome = { ci_id: string; status: string; reason: string | null }
export function OwnershipActions({
  orgId,
  ids,
  grouped,
  onApplied,
}: {
  orgId: string
  ids: string[]
  grouped: boolean
  onApplied: () => void
}) {
  const { t } = useTranslation()
  const [action, setAction] = useState('bind'),
    [from, setFrom] = useState(''),
    [to, setTo] = useState(''),
    [role, setRole] = useState(''),
    [kind, setKind] = useState('deployment')
  const choices = useQuery({
    queryKey: ['gov-targets', orgId, kind],
    queryFn: async ({ signal }) => {
      const get = async (by: string) =>
        (
          await api.get<{ data: Choice[] }>(`/orgs/${orgId}/cmdb/relationship-overview/subjects`, {
            params: { by },
            signal,
          })
        ).data.data
      const deployments = await get('deployment')
      return { deployments, targets: kind === 'deployment' ? deployments : await get('service') }
    },
  })
  const body = {
    action,
    ci_ids: ids,
    role: role.trim() || null,
    from_deployment: action === 'bind' ? null : from,
    to_deployment: action !== 'remove' && kind === 'deployment' ? to : null,
    catalog_service: action !== 'remove' && kind === 'service' ? to : null,
  }
  const key = JSON.stringify(body)
  const preview = useMutation({
    mutationFn: async () => ({
      key,
      data: (await api.post<{ data: Preview }>(`/orgs/${orgId}/cmdb/ownership/preview`, body)).data.data,
    }),
  })
  const apply = useMutation({
    mutationFn: async (id: string) =>
      (
        await api.post<{ data: { results: Outcome[] } }>(`/orgs/${orgId}/cmdb/ownership/apply`, {
          operation_id: id,
        })
      ).data.data,
    onSuccess: onApplied,
  })
  const p = preview.data?.key === key ? preview.data.data : undefined
  const options = (list: Choice[] | undefined) => (list ?? []).map((o) => ({ value: o.id, label: o.name }))
  return (
    <div className="space-y-3 rounded border border-edge p-3">
      <h4 className="font-medium">{t('governance.batch', { count: ids.length })}</h4>
      <ReportQueryState query={choices}>
        <div className="grid gap-2 sm:grid-cols-2">
          <SelectField
            label={t('common.actions')}
            value={action}
            onValueChange={setAction}
            items={['bind', 'transfer', 'remove'].map((value) => ({ value, label: t('governance.' + value) }))}
          />
          {action !== 'bind' && (
            <SelectField
              label={t('governance.from')}
              value={from}
              onValueChange={setFrom}
              items={options(choices.data?.deployments)}
            />
          )}
          {action !== 'remove' && (
            <>
              {grouped && (
                <SelectField
                  label={t('governance.targetKind')}
                  value={kind}
                  onValueChange={(v) => {
                    setKind(v)
                    setTo('')
                  }}
                  items={['deployment', 'service'].map((value) => ({
                    value,
                    label: t('perspective.by.' + value),
                  }))}
                />
              )}
              <SelectField
                label={t('governance.to')}
                value={to}
                onValueChange={setTo}
                items={options(choices.data?.targets)}
              />
              <Input label={t('governance.role')} value={role} onChange={(e) => setRole(e.target.value)} />
            </>
          )}
        </div>
      </ReportQueryState>
      <Button
        size="sm"
        disabled={
          ids.length === 0 ||
          (action !== 'bind' && !from) ||
          (action !== 'remove' && !to) ||
          preview.isPending ||
          apply.isPending
        }
        onClick={() => {
          apply.reset()
          preview.mutate()
        }}
      >
        {t('governance.preview')}
      </Button>
      {preview.isError && <p role="alert">{t('governance.failed')}</p>}
      {p && (
        <div className="space-y-2">
          <p>{p.creates_default ? t('governance.createsDefault') : t('governance.review')}</p>
          <ul className="max-h-48 overflow-auto text-sm">
            {p.rows.map((r) => (
              <li key={r.ci_id}>
                <strong>{r.name ?? r.ci_id}</strong> ·{' '}
                {r.reason
                  ? t('governance.' + r.reason)
                  : r.before.length
                    ? r.before
                        .map(
                          (b) =>
                            (choices.data?.deployments.find((d) => d.id === b.deployment_id)?.name ??
                              b.deployment_id) + (b.role ? ' (' + b.role + ')' : '')
                        )
                        .join(', ')
                    : t('governance.unbound')}
              </li>
            ))}
          </ul>
          <Button
            size="sm"
            variant="primary"
            disabled={apply.isPending || apply.isSuccess || p.rows.every((r) => r.reason)}
            onClick={() => apply.mutate(p.operation_id)}
          >
            {t('governance.apply')}
          </Button>
        </div>
      )}
      {apply.isError && <p role="alert">{t('governance.failed')}</p>}
      {apply.isSuccess && (
        <ul role="status" className="max-h-48 overflow-auto text-sm">
          {apply.data.results.map((r) => (
            <li key={r.ci_id}>
              {preview.data?.data.rows.find((i) => i.ci_id === r.ci_id)?.name ?? r.ci_id} ·{' '}
              {t('governance.' + r.status)} {r.reason && t('governance.' + r.reason)}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
