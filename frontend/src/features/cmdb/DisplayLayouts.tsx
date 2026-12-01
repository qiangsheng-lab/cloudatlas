import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowDown, ArrowUp } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import api from '../../lib/api'
import { newUuid as fieldGroupId } from '../../lib/uuid'
import { attributeError } from './AttributeFields'

interface Def {
  id: string
  name: string
  display_name: string
}
interface Group {
  id: string
  name: string
  attributes: string[]
}
interface Groups {
  revision: number
  groups: Group[]
  can_edit: boolean
}
interface Columns {
  revision: number
  columns: string[]
}
export const standardColumns = ['provider', 'region', 'lifecycle', 'tags']
export const attributeKey = (id: string) => 'attr:' + id
const base = (org: string, type: string) => `/orgs/${org}/ci-types/${type}`
export { fieldGroupId }

function move<T>(list: T[], index: number, delta: number) {
  const next = [...list]
  next.splice(index + delta, 0, ...next.splice(index, 1))
  return next
}
function Reorder({
  name,
  index,
  count,
  onMove,
}: {
  name: string
  index: number
  count: number
  onMove: (delta: number) => void
}) {
  const { t } = useTranslation()
  return (
    <>
      <Button
        type="button"
        size="sm"
        variant="ghost"
        disabled={index === 0}
        aria-label={t('layout.up', { name })}
        onClick={() => onMove(-1)}
      >
        <ArrowUp size={15} />
      </Button>
      <Button
        type="button"
        size="sm"
        variant="ghost"
        disabled={index === count - 1}
        aria-label={t('layout.down', { name })}
        onClick={() => onMove(1)}
      >
        <ArrowDown size={15} />
      </Button>
    </>
  )
}
export function FieldGroupEditor({ org, type, defs }: { org: string; type: string; defs: Def[] }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const q = useQuery({
    queryKey: ['ci-field-layout', org, type],
    enabled: open,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Groups }>(base(org, type) + '/field-groups', { signal })).data.data,
  })
  return (
    <details className="panel p-4" onToggle={e => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer text-sm font-semibold">{t('layout.groups')}</summary>
      {open && (
        <ReportQueryState query={q}>
          {q.data && (
            <GroupForm
              key={org + '/' + type + '/' + q.data.revision}
              initial={q.data}
              org={org}
              type={type}
              defs={defs}
              reload={() => q.refetch()}
            />
          )}
        </ReportQueryState>
      )}
    </details>
  )
}
function GroupForm({
  initial,
  org,
  type,
  defs,
  reload,
}: {
  initial: Groups
  org: string
  type: string
  defs: Def[]
  reload: () => unknown
}) {
  const { t } = useTranslation(),
    client = useQueryClient()
  const [groups, set] = useState(initial.groups)
  const write = useMutation({
    mutationFn: async () =>
      (await api.put<{ data: Groups }>(base(org, type) + '/field-groups', { groups, revision: initial.revision })).data
        .data,
    onSuccess: result => {
      client.setQueryData(['ci-field-layout', org, type], { ...result, can_edit: initial.can_edit })
      void client.invalidateQueries({ queryKey: ['ci-type-attrs', org, type] })
      void client.invalidateQueries({ queryKey: ['ci-attributes', org, type] })
    },
  })
  if (!initial.can_edit)
    return (
      <ul className="mt-2 text-sm">
        {groups.map(g => (
          <li key={g.id}>
            {g.name} ({g.attributes.length})
          </li>
        ))}
        {!groups.length && <li>{t('layout.ungrouped')}</li>}
      </ul>
    )
  return (
    <form
      className="mt-3 space-y-3"
      onSubmit={e => {
        e.preventDefault()
        write.mutate()
      }}
    >
      {groups.map((g, i) => (
        <div className="flex flex-wrap items-end gap-1" key={g.id}>
          <Input
            label={t('layout.groupName')}
            maxLength={100}
            required
            value={g.name}
            onChange={e => set(groups.map((item, n) => (n === i ? { ...item, name: e.target.value } : item)))}
          />
          <Reorder name={g.name} count={groups.length} index={i} onMove={delta => set(move(groups, i, delta))} />
          <Button
            size="sm"
            type="button"
            variant="secondary-destructive"
            onClick={() => set(groups.filter(item => item.id !== g.id))}
          >
            {t('common.delete')}
          </Button>
        </div>
      ))}
      <Button
        size="sm"
        type="button"
        onClick={() => set([...groups, { id: fieldGroupId(), name: '', attributes: [] }])}
      >
        {t('layout.addGroup')}
      </Button>
      {defs.map(def => (
        <SelectField
          key={def.id}
          label={def.display_name || def.name}
          value={groups.find(g => g.attributes.includes(def.id))?.id || ''}
          items={[
            { value: '', label: t('layout.ungrouped') },
            ...groups.map(g => ({ value: g.id, label: g.name || t('layout.groupName') })),
          ]}
          onValueChange={id =>
            set(
              groups.map(g => ({
                ...g,
                attributes: [...g.attributes.filter(attr => attr !== def.id), ...(g.id === id ? [def.id] : [])],
              })),
            )
          }
        />
      ))}
      {write.isError && (
        <div role="alert">
          {attributeError(write.error, t('layout.failed'))}{' '}
          <Button size="sm" type="button" onClick={() => void reload()}>
            {t('layout.reload')}
          </Button>
        </div>
      )}
      <Button variant="primary" type="submit" disabled={write.isPending}>
        {t('common.save')}
      </Button>
    </form>
  )
}

export function useColumnLayout(org?: string, type?: string) {
  return useQuery({
    queryKey: ['ci-personal-columns', org, type],
    enabled: !!org && !!type,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Columns }>(base(org!, type!) + '/columns', { signal })).data.data,
  })
}

export function ColumnEditor({
  org,
  type,
  defs,
  initial,
  reload,
}: {
  org: string
  type: string
  defs: Def[]
  initial: Columns
  reload: () => unknown
}) {
  const { t } = useTranslation(),
    client = useQueryClient()
  const [columns, set] = useState(initial.columns)
  const label = (key: string) =>
    key.startsWith('attr:') ? defs.find(d => attributeKey(d.id) === key)?.display_name || key : t('cmdb.' + key)
  const all = [...standardColumns, ...defs.map(d => attributeKey(d.id))]
  const save = useMutation({
    mutationFn: async () =>
      (await api.put<{ data: Columns }>(base(org, type) + '/columns', { revision: initial.revision, columns })).data
        .data,
    onSuccess: r => client.setQueryData(['ci-personal-columns', org, type], r),
  })
  return (
    <details className="panel p-3 my-2">
      <summary className="cursor-pointer text-sm font-semibold">{t('layout.columns')}</summary>
      <ul className="mt-2">
        {[...columns, ...all.filter(k => !columns.includes(k))].map((key, index) => (
          <li key={key} className="flex items-center gap-2 py-1">
            <label className="flex grow items-center gap-2 text-sm">
              <input
                type="checkbox"
                checked={columns.includes(key)}
                onChange={e => set(e.target.checked ? [...columns, key] : columns.filter(k => k !== key))}
              />
              {label(key)}
            </label>
            {columns.includes(key) && (
              <Reorder
                name={label(key)}
                count={columns.length}
                index={index}
                onMove={d => set(move(columns, index, d))}
              />
            )}
          </li>
        ))}
      </ul>
      <div className="flex gap-2 mt-2">
        <Button size="sm" onClick={() => set([...standardColumns])}>
          {t('layout.reset')}
        </Button>
        <Button variant="primary" size="sm" disabled={save.isPending} onClick={() => save.mutate()}>
          {t('common.save')}
        </Button>
      </div>
      {save.isError && (
        <div role="alert">
          {attributeError(save.error, t('layout.failed'))}{' '}
          <Button size="sm" onClick={() => void reload()}>
            {t('layout.reload')}
          </Button>
        </div>
      )}
    </details>
  )
}
