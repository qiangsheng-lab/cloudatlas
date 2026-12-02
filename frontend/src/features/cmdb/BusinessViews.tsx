import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useLocation, useSearchParams } from 'react-router-dom'
import api from '../../lib/api'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { attributeError } from './AttributeFields'
import { SetRuleEditor, SetMemberBrowser, hasBusinessRule, type BusinessRule } from './SetMembers'
import type { CatalogData } from '../service-catalog/types'

interface Member {
  by: string
  id: string
}
interface BusinessSet {
  rule?: BusinessRule | null
  id: string
  name: string
  members: Member[]
}
interface Reader {
  id: string
  name: string
  restricted: boolean
  grants: Member[]
}
interface Saved {
  id: string
  name: string
  mine: boolean
  shared: boolean
  available: boolean
  params: Record<string, string>
}
interface Library {
  data: Saved[]
  can_manage: boolean
  can_admin: boolean
  restricted: boolean
}
const keys = [
  'by',
  'subject',
  'tab',
  'direction',
  'hops',
  'ciType',
  'match',
  'distance',
  'binding',
  'group',
  'find',
  'origin',
  'columns',
  'network_mode',
]
function matches(a: Member, b: Member) {
  return a.by === b.by && a.id === b.id
}

function MembershipPicker({
  catalog,
  value,
  onChange,
  scopes,
}: {
  catalog: CatalogData
  value: Member[]
  onChange: (m: Member[]) => void
  scopes?: boolean
}) {
  const { t } = useTranslation()
  const dims = scopes ? ['team', 'product'] : ['application', 'product', 'service']
  const [by, setBy] = useState(dims[0])
  const [search, setSearch] = useState('')
  const choices = {
    team: catalog.teams,
    product: catalog.products ?? [],
    application: catalog.applications ?? [],
    service: catalog.services,
  }
  const entries = choices[by as keyof typeof choices].filter((c) =>
    (c.name + ' ' + (c.code ?? '')).toLowerCase().includes(search.toLowerCase()),
  )
  return (
    <div className="grid gap-2">
      <div className="flex flex-wrap gap-2">
        <SelectField
          label={t('perspective.dimension')}
          value={by}
          onValueChange={setBy}
          items={dims.map((v) => ({ value: v, label: t('perspective.by.' + v) }))}
        />
        <Input label={t('common.search')} value={search} onChange={(e) => setSearch(e.target.value)} />
      </div>
      <div className="max-h-44 overflow-y-auto rounded border border-edge p-2">
        {entries.map((c) => {
          const m = { by, id: c.id }
          const checked = value.some((v) => matches(v, m))
          return (
            <label className="flex items-center gap-2 py-1" key={c.id}>
              <input
                type="checkbox"
                checked={checked}
                onChange={() => onChange(checked ? value.filter((v) => !matches(v, m)) : [...value, m])}
              />
              {c.name}
            </label>
          )
        })}
        {!entries.length && <p className="text-muted">{t('perspective.noOptions')}</p>}
      </div>
      <small>{t('cmdbExt.selected', { count: value.length })}</small>
    </div>
  )
}

function LibraryPanel({ orgId }: { orgId: string }) {
  const { t } = useTranslation()
  const [params] = useSearchParams()
  const loc = useLocation()
  const client = useQueryClient()
  const url = '/orgs/' + orgId + '/cmdb/'
  const [name, setName] = useState('')
  const [share, setShare] = useState(false)
  const [editSet, setEditSet] = useState<BusinessSet | null>(null)
  const [showReaders, setShowReaders] = useState(false)
  const [reader, setReader] = useState<Reader | null>(null)
  const library = useQuery({
    queryKey: ['cmdb-views', orgId],
    queryFn: async ({ signal }) => (await api.get<Library>(url + 'views', { signal })).data,
  })
  const sets = useQuery({
    queryKey: ['business-sets', orgId],
    queryFn: async ({ signal }) =>
      (await api.get<{ data: BusinessSet[] }>(url + 'business-sets', { signal })).data.data,
  })
  const catalog = useQuery({
    queryKey: ['workspace-catalog', orgId],
    enabled: !!editSet || showReaders,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: CatalogData }>('/orgs/' + orgId + '/catalog', { signal })).data.data,
  })
  const readers = useQuery({
    queryKey: ['reader-scopes', orgId],
    enabled: showReaders && !!library.data?.can_admin,
    queryFn: async ({ signal }) => (await api.get<{ data: Reader[] }>(url + 'reader-scopes', { signal })).data.data,
  })
  const action = useMutation({
    mutationFn: async (fn: () => Promise<unknown>) => fn(),
    onSuccess: async () => {
      setReader(null)
      setEditSet(null)
      setName('')
      await Promise.all(
        [
          'cmdb-views',
          'business-sets',
          'business-set-members',
          'business-set-preview',
          'cmdb-perspective-subjects',
          'reader-scopes',
          'cmdb-dependencies',
          'catalog-costs',
          'catalog-activity',
        ].map((k) => client.invalidateQueries({ queryKey: [k, orgId] })),
      )
    },
  })
  function save() {
    const config: Record<string, string> = {}
    for (const k of keys) {
      const v = params.get(k)
      if (v) config[k] = v
    }
    config.by ||= 'root'
    if (loc.pathname === '/model-topology') config.layer = 'perspective'
    if (loc.pathname === '/dynamic-groups') {
      config.by = 'group'
      config.subject = params.get('group') ?? ''
    }
    action.mutate(() => api.post(url + 'views', { name: name.trim(), shared: share, params: config }))
  }
  function href(v: Saved) {
    if (v.params.by === 'group')
      return '/dynamic-groups?' + new URLSearchParams({ org: orgId, group: v.params.subject })
    const graph = v.params.layer === 'perspective'
    const destination = new URLSearchParams({ view: 'topology', ...v.params, org: orgId })
    if (destination.get('view') === '3d') destination.set('view', 'topology')
    return (graph ? '/model-topology?' : '/services?') + destination
  }
  return (
    <ReportQueryState query={library}>
      <div className="grid gap-3 px-3 pb-3">
        <form
          className="flex flex-wrap items-end gap-3"
          aria-label={t('cmdbExt.saveView')}
          onSubmit={(e) => {
            e.preventDefault()
            save()
          }}
        >
          <Input
            required
            label={t('cmdbExt.viewName')}
            maxLength={160}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          {library.data?.can_manage && (
            <label>
              <input type="checkbox" checked={share} onChange={(e) => setShare(e.target.checked)} />{' '}
              {t('cmdbExt.shared')}
            </label>
          )}
          <Button type="submit" disabled={!name.trim() || action.isPending}>
            {t('cmdbExt.saveView')}
          </Button>
        </form>
        <ul>
          {library.data?.data.map((v) => (
            <li key={v.id} className="flex flex-wrap items-center gap-2 py-1">
              {v.available ? (
                <Link className="text-link" to={href(v)}>
                  {v.name}
                </Link>
              ) : (
                <span>
                  {v.name} · {t('cmdbExt.unavailable')}
                </span>
              )}
              {v.shared && <small>{t('cmdbExt.shared')}</small>}
              {v.mine && (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={action.isPending}
                  onClick={() => action.mutate(() => api.delete(url + 'views/' + v.id))}
                >
                  {t('common.delete')}
                </Button>
              )}
            </li>
          ))}
        </ul>
        <ReportQueryState query={sets}>
          <div className="flex flex-wrap items-center gap-3">
            {sets.data?.map((s) => (
              <div key={s.id}>
                <Link
                  className="text-link"
                  to={'/services?' + new URLSearchParams({ org: orgId, view: 'topology', by: 'set', subject: s.id })}
                >
                  {s.name}
                </Link>
                {library.data?.can_manage && (
                  <Button size="sm" variant="ghost" onClick={() => setEditSet({ ...s })}>
                    {t('common.edit')}
                  </Button>
                )}
                <SetMemberBrowser orgId={orgId} id={s.id}/>
              </div>
            ))}
            {library.data?.can_manage && (
              <Button size="sm" onClick={() => setEditSet({ id: '', name: '', members: [] })}>
                {t('cmdbExt.newSet')}
              </Button>
            )}
            {library.data?.can_admin && (
              <Button size="sm" onClick={() => setShowReaders(!showReaders)}>
                {t('cmdbExt.scopeAccess')}
              </Button>
            )}
          </div>
        </ReportQueryState>
        {editSet && (
          <ReportQueryState query={catalog}>
            {catalog.data && (
              <form
                className="grid gap-2"
                aria-label={t('cmdbExt.newSet')}
                onSubmit={(e) => {
                  e.preventDefault()
                  action.mutate(() =>
                    editSet.id
                      ? api.put(url + 'business-sets/' + editSet.id, { ...editSet, members:editSet.rule?[]:editSet.members })
                      : api.post(url + 'business-sets', editSet),
                  )
                }}
              >
                <Input
                  label={t('common.name')}
                  required
                  maxLength={160}
                  value={editSet.name}
                  onChange={(e) => setEditSet({ ...editSet, name: e.target.value })}
                />
                <label><input type="checkbox" checked={!!editSet.rule} onChange={e=>setEditSet({...editSet,members:[],rule:e.target.checked?{}:null})}/> {t('network.dynamicSet')}</label>
                {editSet.rule ? <SetRuleEditor orgId={orgId} teams={catalog.data.teams} rule={editSet.rule} onChange={rule=>setEditSet({...editSet,rule,members:[]})}/>
                 : <MembershipPicker catalog={catalog.data} value={editSet.members} onChange={(members)=>setEditSet({...editSet,members})}/>}

                <div className="flex gap-2">
                  <Button type="submit" disabled={!editSet.name.trim() || (editSet.rule ? !hasBusinessRule(editSet.rule) : !editSet.members.length) || action.isPending}>
                    {t('common.save')}
                  </Button>
                  <Button type="button" onClick={() => setEditSet(null)}>
                    {t('common.cancel')}
                  </Button>
                  {editSet.id && (
                    <Button
                      type="button"
                      variant="secondary-destructive"
                      disabled={action.isPending}
                      onClick={() => action.mutate(() => api.delete(url + 'business-sets/' + editSet.id))}
                    >
                      {t('common.delete')}
                    </Button>
                  )}
                </div>
              </form>
            )}
          </ReportQueryState>
        )}
        {showReaders && (
          <ReportQueryState query={readers}>
            <SelectField
              label={t('cmdbExt.scopeAccess')}
              value={reader?.id ?? ''}
              items={[{ value: '', label: '—' }, ...(readers.data ?? []).map((r) => ({ value: r.id, label: r.name }))]}
              onValueChange={(id) => setReader(readers.data?.find((r) => r.id === id) ?? null)}
            />
            {reader && catalog.data && (
              <div className="grid gap-2">
                <label>
                  <input
                    type="checkbox"
                    checked={reader.restricted}
                    onChange={(e) => setReader({ ...reader, restricted: e.target.checked })}
                  />{' '}
                  {t('cmdbExt.restrict')}
                </label>
                {reader.restricted && (
                  <MembershipPicker
                    scopes
                    catalog={catalog.data}
                    value={reader.grants}
                    onChange={(grants) => setReader({ ...reader, grants })}
                  />
                )}
                <Button
                  disabled={action.isPending}
                  onClick={() => action.mutate(() => api.put(url + 'reader-scopes/' + reader.id, reader))}
                >
                  {t('common.save')}
                </Button>
              </div>
            )}
          </ReportQueryState>
        )}
        {action.isError && (
          <p role="alert" className="text-danger">
            {attributeError(action.error, t('cmdbExt.saveFailed'))}
          </p>
        )}
      </div>
    </ReportQueryState>
  )
}
export function BusinessViews({ orgId }: { orgId: string }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  return (
    <details className="panel" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer p-3 font-medium">{t('cmdbExt.library')}</summary>
      {open && <LibraryPanel key={orgId} orgId={orgId} />}
    </details>
  )
}
