import { Input, InputArea } from '@cloudflare/kumo/components/input'
import { Button } from '@cloudflare/kumo/components/button'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { isAxiosError } from 'axios'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import type { CI } from '../../types'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'

export interface AttributeDef {
  id: string
  name: string
  display_name: string
  attribute_type: string
  is_required: boolean
  group_id?: string | null
  group_name?: string | null
  enum_values?: string[] | null
  default_value?: string | null
}
type Draft = Record<string, string>
export function useAttributeDefs(org?: string, type?: string) {
  return useQuery({
    queryKey: ['ci-type-attrs', org, type],
    enabled: !!org && !!type,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: AttributeDef[] }>(`/orgs/${org}/ci-types/${type}/attributes`, { signal })).data.data,
  })
}
function display(value: unknown, kind: string) {
  if (value == null) return ''
  if (kind === 'datetime' && !Number.isNaN(new Date(String(value)).valueOf())) {
    const date = new Date(String(value))
    return new Date(date.valueOf() - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 19)
  }
  return typeof value === 'object' ? JSON.stringify(value, null, 2) : String(value)
}
export function attributeChanges(defs: AttributeDef[], draft: Draft) {
  const values: Record<string, unknown> = {}
  for (const def of defs) {
    if (!Object.prototype.hasOwnProperty.call(draft, def.name)) continue
    const raw = draft[def.name]
    const label = def.display_name || def.name
    if (raw === '') {
      values[def.name] = null
      continue
    }
    switch (def.attribute_type) {
      case 'boolean':
        values[def.name] = raw === 'true'
        break
      case 'integer':
      case 'float': {
        const n = Number(raw)
        if (!Number.isFinite(n) || (def.attribute_type === 'integer' && !/^-?\d+$/.test(raw))) throw new Error(label)
        values[def.name] = def.attribute_type === 'integer' && !Number.isSafeInteger(n) ? raw : n
        break
      }
      case 'json':
      case 'list': {
        try {
          values[def.name] = JSON.parse(raw)
        } catch {
          throw new Error(label)
        }
        break
      }
      case 'datetime': {
        const date = new Date(raw)
        if (Number.isNaN(date.valueOf())) throw new Error(label)
        values[def.name] = date.toISOString()
        break
      }
      default:
        values[def.name] = raw
    }
  }
  return values
}
export function attributeError(error: unknown, fallback: string): string {
  if (!isAxiosError(error)) return error instanceof Error ? error.message : fallback
  const details = error.response?.data?.error?.details?.errors
  if (Array.isArray(details)) return details.map((e) => `${e.attribute} · ${e.message}`).join(' / ')
  return error.response?.data?.error?.message || fallback
}
export function fieldErrors(error: unknown): Record<string, string> {
  if (!isAxiosError(error)) return {}
  const errors = error.response?.data?.error?.details?.errors
  return Array.isArray(errors)
    ? Object.fromEntries(
        errors
          .filter((e) => typeof e.attribute === 'string' && typeof e.message === 'string')
          .map((e) => [e.attribute, e.message]),
      )
    : {}
}
export function AttributeFields({
  defs,
  draft,
  original,
  onChange,
  errors,
}: {
  defs: AttributeDef[]
  draft: Draft
  original?: Record<string, unknown>
  errors?: Record<string, string>
  onChange: (draft: Draft) => void
}) {
  const { t } = useTranslation()
  function field(def: AttributeDef) {
    const value =
      draft[def.name] ?? display(original?.[def.name] ?? (original ? null : def.default_value), def.attribute_type)
    const set = (text: string) => onChange({ ...draft, [def.name]: text })
    const props = {
      label: (def.display_name || def.name) + (def.is_required ? ' *' : ''),
      value,
      required: def.is_required,
      name: def.name,
      error: errors?.[def.name],
      className: 'w-full',
    }
    if (def.attribute_type === 'enum' || def.attribute_type === 'boolean') {
      const items =
        def.attribute_type === 'boolean'
          ? [
              { value: 'true', label: t('cmdbExt.yes') },
              { value: 'false', label: t('cmdbExt.no') },
            ]
          : (def.enum_values ?? []).map((v) => ({ value: v, label: v }))
      if (value && !items.some((item) => item.value === value)) items.push({ value, label: value })
      return <SelectField key={def.id} {...props} items={[{ value: '', label: '—' }, ...items]} onValueChange={set} />
    }
    if (['json', 'list'].includes(def.attribute_type))
      return <InputArea key={def.id} {...props} onChange={(e) => set(e.target.value)} rows={3} />
    const numeric = ['float', 'integer'].includes(def.attribute_type)
    return (
      <Input
        key={def.id}
        {...props}
        type={
          numeric
            ? 'number'
            : def.attribute_type === 'datetime'
              ? 'datetime-local'
              : def.attribute_type === 'url'
                ? 'url'
                : 'text'
        }
        step={
          def.attribute_type === 'float'
            ? 'any'
            : def.attribute_type === 'integer' || def.attribute_type === 'datetime'
              ? '1'
              : undefined
        }
        onChange={(e) => set(e.target.value)}
      />
    )
  }
  const groups = new Map<string, { name: string; fields: AttributeDef[] }>()
  for (const def of defs) {
    const key = def.group_id || ''
    const group = groups.get(key) || { name: def.group_name || t('layout.ungrouped'), fields: [] }
    group.fields.push(def)
    groups.set(key, group)
  }
  if (!defs.some((def) => def.group_id)) return <>{defs.map(field)}</>
  return (
    <>
      {Array.from(groups, ([id, g]) => (
        <fieldset key={id} className="col-span-full grid min-w-0 gap-3 rounded-lg border border-edge p-3">
          <legend className="px-1 text-sm font-semibold">{g.name}</legend>
          {g.fields.map(field)}
        </fieldset>
      ))}
    </>
  )
}
export function AttributeEditor({ org, ci }: { org: string; ci: CI }) {
  const { t } = useTranslation()
  const [editing, setEditing] = useState(false)
  const [draft, setDraft] = useState<Draft>({})
  const [base, setBase] = useState(ci.meta)
  const defs = useAttributeDefs(org, editing ? ci.ci_type_id : undefined)
  const client = useQueryClient()
  const save = useMutation({
    mutationFn: async () => {
      const patch = attributeChanges(defs.data ?? [], draft)
      const expected = Object.fromEntries(Object.keys(patch).map((key) => [key, base[key] ?? null]))
      await api.put(`/orgs/${org}/cis/${ci.id}`, { meta_patch: patch, expected_meta_fields: expected })
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ['cmdb-ci', org, ci.id] })
      void client.invalidateQueries({ queryKey: ['cmdb', org] })
      void client.invalidateQueries({ queryKey: ['ci-history', org, ci.id] })
      setEditing(false)
    },
  })
  if (!editing)
    return (
      <Button
        size="sm"
        onClick={() => {
          setDraft({})
          setBase(ci.meta)
          save.reset()
          setEditing(true)
        }}
      >
        {t('cmdbExt.editAttrs')}
      </Button>
    )
  return (
    <ReportQueryState query={defs}>
      <form
        aria-label={t('cmdbExt.editAttrs')}
        className="grid gap-3"
        onSubmit={(e) => {
          e.preventDefault()
          save.mutate()
        }}
      >
        <AttributeFields
          defs={defs.data ?? []}
          draft={draft}
          original={base}
          onChange={setDraft}
          errors={fieldErrors(save.error)}
        />
        {save.isError && <p role="alert">{attributeError(save.error, t('cmdbExt.saveFailed'))}</p>}
        <div className="flex gap-2">
          <Button type="submit" variant="primary" disabled={save.isPending || !Object.keys(draft).length}>
            {t('common.save')}
          </Button>
          <Button type="button" onClick={() => setEditing(false)}>
            {t('common.cancel')}
          </Button>
        </div>
      </form>
    </ReportQueryState>
  )
}
