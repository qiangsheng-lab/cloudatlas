import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { attributeError, attributeChanges, AttributeFields, useAttributeDefs } from '../cmdb/AttributeFields'
import { choices, qualifiedDeployments, type Inventory, type Rule } from './types'

export function Directories({ orgId, data, reload }: { orgId: string; data: Inventory; reload: () => void }) {
  const { t } = useTranslation()
  const [id, setId] = useState(''),
    [name, setName] = useState('')
  const save = useMutation({
    mutationFn: (remove: boolean) =>
      remove
        ? api.delete(`/orgs/${orgId}/cmdb/host-pool/directories/${id}`)
        : api.post(`/orgs/${orgId}/cmdb/host-pool/directories`, { id: id || null, name }),
    onSuccess: () => {
      reload()
      setId('')
      setName('')
    },
  })
  return (
    <section className="panel space-y-3 p-4">
      <h2 className="panel-title">{t('hostPool.directories')}</h2>
      <div className="flex flex-wrap items-end gap-3">
        <SelectField
          label={t('hostPool.directory')}
          value={id}
          onValueChange={(v) => {
            setId(v)
            setName(data.directories.find((d) => d.id === v)?.name ?? '')
            save.reset()
          }}
          items={[{ value: '', label: t('hostPool.newDirectory') }, ...choices(data.directories)]}
        />
        <Input label={t('catalog.name')} value={name} maxLength={160} onChange={(e) => setName(e.target.value)} />
        <Button disabled={!name.trim() || save.isPending} onClick={() => save.mutate(false)}>
          {t('common.save')}
        </Button>
        {id && (
          <Button variant="secondary-destructive" disabled={save.isPending} onClick={() => save.mutate(true)}>
            {t('hostPool.deleteEmpty')}
          </Button>
        )}
      </div>
      {save.isError && <p role="alert">{attributeError(save.error, t('hostPool.failed'))}</p>}
      {save.isSuccess && <p role="status">{t('hostPool.saved')}</p>}
    </section>
  )
}

export function Rules({
  orgId,
  data,
  reload,
  review,
}: {
  orgId: string
  data: Inventory
  reload: () => void
  review: (rule: Rule) => void
}) {
  const { t } = useTranslation()
  const [model, setModel] = useState(''),
    [kind, setKind] = useState('deployment'),
    [target, setTarget] = useState(''),
    [draft, setDraft] = useState<Record<string, string>>({}),
    [ignored, setIgnored] = useState<string[]>([]),
    [selected, setSelected] = useState<string[]>([]),
    [message, setMessage] = useState('')
  const defs = useAttributeDefs(orgId, model)
  const deployments = qualifiedDeployments(data)
  const candidates = kind === 'deployment' ? deployments : data.templates
  const current = data.rules.find(
    (r) => r.ci_type_id === model && (kind === 'deployment' ? r.deployment_id : r.template_id) === target
  )
  const base = current?.attributes ?? {}
  const shown = (defs.data ?? [])
    .filter((d) => !ignored.includes(d.name) && (d.name in base || selected.includes(d.name)))
    .map((d) => ({ ...d, is_required: false }))
  function reset() {
    setDraft({})
    setIgnored([])
    setSelected([])
    setMessage('')
    save.reset()
  }
  const save = useMutation({
    mutationFn: async (remove: boolean) => {
      if (remove && current) {
        return api.delete(`/orgs/${orgId}/cmdb/host-pool/rules/${current.id}`, {
          params: { revision: current.revision },
        })
      }
      const values = { ...base, ...attributeChanges(shown, draft) }
      for (const field of ignored) delete values[field]
      if (!Object.keys(values).length || Object.values(values).some((v) => v == null))
        throw Error(t('hostPool.needValue'))
      return api.post(`/orgs/${orgId}/cmdb/host-pool/rules`, {
        ci_type_id: model,
        deployment_id: kind === 'deployment' ? target : null,
        template_id: kind === 'template' ? target : null,
        attributes: values,
        expected_revision: current?.revision ?? 0,
      })
    },
    onSuccess: () => {
      reload()
      setDraft({})
      setIgnored([])
      setSelected([])
      setMessage(t('hostPool.saved'))
    },
  })
  return (
    <section className="panel space-y-3 p-4">
      <h2 className="panel-title">{t('hostPool.rules')}</h2>
      <p className="panel-caption">{t('hostPool.rulesHint')}</p>
      <div className="grid gap-3 md:grid-cols-3">
        <SelectField
          label={t('hostPool.model')}
          value={model}
          onValueChange={(v) => {
            setModel(v)
            reset()
          }}
          items={choices(data.host_types)}
        />
        <SelectField
          label={t('hostPool.scope')}
          value={kind}
          onValueChange={(v) => {
            setKind(v)
            setTarget('')
            reset()
          }}
          items={['deployment', 'template'].map((value) => ({ value, label: t('hostPool.' + value) }))}
        />
        <SelectField
          label={t('hostPool.target')}
          value={target}
          onValueChange={(v) => {
            setTarget(v)
            reset()
          }}
          items={choices(candidates)}
        />
      </div>
      {model && target && (
        <ReportQueryState query={defs}>
          <div className="space-y-3">
            <SelectField
              label={t('hostPool.addField')}
              value=""
              onValueChange={(v) => {
                setSelected([...selected, v])
                setIgnored(ignored.filter((k) => k !== v))
              }}
              items={(defs.data ?? [])
                .filter((d) => !shown.some((f) => f.name === d.name))
                .map((d) => ({ value: d.name, label: d.display_name || d.name }))}
            />
            <AttributeFields defs={shown} original={base} draft={draft} errors={{}} onChange={setDraft} />
            <div className="flex flex-wrap gap-2">
              {shown.map((d) => (
                <Button key={d.name} size="sm" variant="ghost" onClick={() => setIgnored([...ignored, d.name])}>
                  {t('hostPool.dropField', { name: d.display_name || d.name })}
                </Button>
              ))}
            </div>
            <div className="flex gap-2">
              <Button disabled={!shown.length || save.isPending} onClick={() => save.mutate(false)}>
                {t('common.save')}
              </Button>
              {current && (
                <Button
                  variant="secondary-destructive"
                  disabled={save.isPending}
                  onClick={() => save.mutate(true)}
                >
                  {t('common.delete')}
                </Button>
              )}
            </div>
          </div>
        </ReportQueryState>
      )}
      {save.isError && (
        <p role="alert">{attributeError(save.error, save.error.message || t('hostPool.failed'))}</p>
      )}
      {message && <p role="status">{message}</p>}
      <ul className="divide-y divide-edge">
        {data.rules.map((r) => (
          <li key={r.id} className="flex flex-wrap items-center gap-2 py-2 text-sm">
            <button
              className="text-link"
              onClick={() => {
                setModel(r.ci_type_id)
                setKind(r.deployment_id ? 'deployment' : 'template')
                setTarget(r.deployment_id ?? r.template_id!)
                reset()
              }}
            >
              {(r.deployment_id ? deployments : data.templates).find(
                (x) => x.id === (r.deployment_id ?? r.template_id)
              )?.name ??
                r.deployment_id ??
                r.template_id}
            </button>
            <span>
              {data.host_types.find((x) => x.id === r.ci_type_id)?.name} · {Object.keys(r.attributes).join(', ')} ·
              v{r.revision}
            </span>
            <Button size="sm" onClick={() => review(r)}>
              {t('hostPool.reviewExisting')}
            </Button>
          </li>
        ))}
      </ul>
    </section>
  )
}
