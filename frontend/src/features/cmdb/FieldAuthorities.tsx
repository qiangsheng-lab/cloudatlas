import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { isAxiosError } from 'axios'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import api from '../../lib/api'
import { sourceLabel, type NamedSource } from './Reconciliation'
interface AttributeDef { name: string; display_name: string }

type Rules = Record<string, string>

function RulesEditor({ org, typeId, rules, attributes, connections }: {
  org: string; typeId: string; rules: Rules; attributes: AttributeDef[]; connections: NamedSource[]
}) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const [field, setField] = useState('')
  const [source, setSource] = useState('')
  const [csv, setCsv] = useState('')
  const key = ['ci-field-authorities', org, typeId]
  const fields = new Map([['$name', t('common.name')], ['$display_name', t('reconcile.displayName')], ['$cloud_region', t('reconcile.region')]])
  for (const a of attributes) fields.set(a.name, a.display_name || a.name)
  for (const f of Object.keys(rules)) if (!fields.has(f)) fields.set(f, f)
  const next = source === 'csv' ? 'csv:' + csv.trim() : source
  const save = useMutation({
    mutationFn: () => {
      const changed = { ...rules }
      if (next) changed[field] = next
      else delete changed[field]
      return api.put(`/orgs/${org}/ci-types/${typeId}/field-authorities`, { fields: changed, expected_fields: rules })
    },
    onSuccess: () => client.invalidateQueries({ queryKey: key }),
  })
  function selectField(name: string) {
    const previous = rules[name] ?? ''
    setField(name)
    setSource(previous.startsWith('csv:') ? 'csv' : previous)
    setCsv(previous.startsWith('csv:') ? previous.slice(4) : '')
    save.reset()
  }
  const sourceOptions = [
    { value: '', label: t('reconcile.default') }, { value: 'manual', label: t('reconcile.manual') },
    ...connections.map(c => ({ value: 'external:' + c.id, label: c.name })), { value: 'csv', label: t('reconcile.csv') },
  ]
  if (source && !sourceOptions.some(s => s.value === source)) sourceOptions.push({ value: source, label: source })
  return <div className="space-y-3">
    {Object.keys(rules).length > 0 && <dl className="text-sm">
      {Object.entries(rules).map(([f, owner]) => <div className="flex flex-wrap gap-2" key={f}>
        <dt>{fields.get(f)}</dt><dd className="break-all text-secondary">{owner === 'manual' ? t('reconcile.manual') : sourceLabel(owner, connections)}</dd>
      </div>)}
    </dl>}
    <form className="space-y-3" onSubmit={e => { e.preventDefault(); save.mutate() }}>
      <SelectField label={t('reconcile.field')} value={field} onValueChange={selectField}
        items={[{ value: '', label: t('reconcile.select') }, ...Array.from(fields, ([value, label]) => ({ value, label }))]} />
      {field && <SelectField label={t('reconcile.authority')} value={source} onValueChange={setSource} items={sourceOptions} />}
      {source === 'csv' && <Input label={t('reconcile.csvName')} value={csv} onChange={e => setCsv(e.target.value)} required pattern="[A-Za-z0-9_.\-]{1,80}" />}
      <Button type="submit" disabled={!field || save.isPending || (source === 'csv' && !/^[\w.-]{1,80}$/.test(csv.trim())) || next === (rules[field] ?? '')}>
        {t('common.save')}
      </Button>
      {save.isError && <div role="alert" className="text-sm text-danger">
        {isAxiosError(save.error) && save.error.response?.status === 409 ? t('reconcile.conflict') : t('reconcile.saveFailed')}
        {' '}<Button type="button" size="sm" onClick={() => void client.invalidateQueries({ queryKey: key })}>{t('reconcile.refresh')}</Button>
      </div>}
    </form>
  </div>
}

function ModelRules({ org, typeId, connections }: { org: string; typeId: string; connections: NamedSource[] }) {
  const rules = useQuery({
    queryKey: ['ci-field-authorities', org, typeId],
    queryFn: async ({ signal }) => (await api.get<{ data: { fields: Rules } }>(`/orgs/${org}/ci-types/${typeId}/field-authorities`, { signal })).data.data.fields,
  })
  const attributes = useQuery({
    queryKey: ['ci-authority-attributes', org, typeId],
    queryFn: async ({ signal }) => (await api.get<{ data: AttributeDef[] }>(`/orgs/${org}/ci-types/${typeId}/attributes`, { signal })).data.data,
  })
  return <ReportQueryState query={rules}><ReportQueryState query={attributes}>
    {rules.data && attributes.data && <RulesEditor key={JSON.stringify(rules.data)} org={org} typeId={typeId} connections={connections} rules={rules.data} attributes={attributes.data} />}
  </ReportQueryState></ReportQueryState>
}

export function FieldAuthorities({ org, connections }: { org: string; connections: NamedSource[] }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const [typeId, setTypeId] = useState('')
  const types = useQuery({
    queryKey: ['ci-types-list', org], enabled: open,
    queryFn: async ({ signal }) => (await api.get<{ data: Array<{ id: string; name: string; display_name: string }> }>(`/orgs/${org}/ci-types`, { signal })).data.data,
  })
  return <details className="panel my-4 p-4" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary className="panel-title cursor-pointer">{t('reconcile.authorities')}</summary>
    {open && <ReportQueryState query={types}><div className="mt-3 space-y-3">
      <p className="text-sm text-secondary">{t('reconcile.authorityHint')}</p>
      <SelectField label={t('ciImport.defaultType')} value={typeId} onValueChange={setTypeId}
        items={[{ value: '', label: t('reconcile.select') }, ...(types.data ?? []).map(item => ({ value: item.id, label: item.display_name || item.name }))]} />
      {typeId && <ModelRules key={typeId} org={org} typeId={typeId} connections={connections.filter(c => c.ci_type_id === typeId)} />}
    </div></ReportQueryState>}
  </details>
}
