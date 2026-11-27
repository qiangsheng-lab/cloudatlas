import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import type { Paginated } from '../../types'
import { useBusinessEnums } from '../service-catalog/BusinessEnumFields'
import { attributeError } from './AttributeFields'

export interface BusinessRule {
  team_id?: string | null
  service_class?: string | null
  enum_values?: Record<string, string[]>
}

export function hasBusinessRule(rule: BusinessRule) {
  return Boolean(
    rule.team_id ||
    rule.service_class ||
    Object.values(rule.enum_values ?? {}).some((values) => values.length > 0),
  )
}
interface Member {
  id: string
  name: string
  service_class: string | null
}
export function SetRuleEditor({
  orgId,
  teams,
  rule,
  onChange,
}: {
  orgId: string
  teams: { id: string; name: string }[]
  rule: BusinessRule
  onChange: (rule: BusinessRule) => void
}) {
  const { t } = useTranslation()
  const definitions = useBusinessEnums(orgId)
  const enabled = hasBusinessRule(rule)
  const preview = useQuery({
    queryKey: ['business-set-preview', orgId, rule],
    enabled,
    queryFn: async ({ signal }) =>
      (
        await api.post<{ data: Member[]; total: number }>('/orgs/' + orgId + '/cmdb/business-sets/preview', rule, {
          signal,
        })
      ).data,
  })
  return (
    <div className="grid gap-2">
      <SelectField
        label={t('perspective.by.team')}
        value={rule.team_id || ''}
        onValueChange={(id) => onChange({ ...rule, team_id: id || null })}
        items={[{ value: '', label: t('common.all') }, ...teams.map((v) => ({ value: v.id, label: v.name }))]}
      />
      <SelectField
        label={t('network.class')}
        value={rule.service_class || ''}
        onValueChange={(key) => onChange({ ...rule, service_class: key || null })}
        items={[
          { value: '', label: t('common.all') },
          ...['critical', 'standard', 'support'].map((value) => ({ value, label: t('network.class.' + value) })),
        ]}
      />
      <ReportQueryState query={definitions}>
        {!!definitions.data?.fields?.length && (
          <div className="grid gap-3">
            <p className="text-xs text-muted">{t('enum.match')}</p>
            {definitions.data.fields.map((f) => (
              <fieldset key={f.key} className="rounded border border-edge px-3">
                <legend className="px-1 text-sm font-medium">{f.label}</legend>
                <div className="flex flex-wrap gap-x-4">
                  {f.choices.map((c) => {
                    const stored = rule.enum_values?.[f.key]
                    const selected = Array.isArray(stored) ? stored : []
                    return (
                      <label key={c.code} className="flex min-h-11 cursor-pointer items-center gap-2 text-sm">
                        <input
                          type="checkbox"
                          name={'enum-' + f.key}
                          value={c.code}
                          checked={selected.includes(c.code)}
                          onChange={(e) => {
                            const next = { ...rule.enum_values }
                            const values = e.target.checked
                              ? [...selected, c.code]
                              : selected.filter((code) => code !== c.code)
                            if (values.length) next[f.key] = values
                            else delete next[f.key]
                            onChange({ ...rule, enum_values: next })
                          }}
                        />
                        {c.label}
                      </label>
                    )
                  })}
                </div>
              </fieldset>
            ))}
          </div>
        )}
      </ReportQueryState>
      {enabled && (
        <ReportQueryState query={preview}>
          {preview.data && (
            <p>
              {t('network.memberCount', { count: preview.data.total })} ·{' '}
              {preview.data.data
                .slice(0, 8)
                .map((v) => v.name)
                .join(' · ')}
            </p>
          )}
        </ReportQueryState>
      )}
    </div>
  )
}
export function SetMemberBrowser({ orgId, id }: { orgId: string; id: string }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false),
    [search, setSearch] = useState(''),
    [page, setPage] = useState(1),
    [error, setError] = useState('')
  const path = '/orgs/' + orgId + '/cmdb/business-sets/' + id + '/members'
  const q = useQuery({
    queryKey: ['business-set-members', orgId, id, search, page],
    enabled: open,
    queryFn: async ({ signal }) =>
      (await api.get<Paginated<Member>>(path, { params: { search, page }, signal })).data,
  })
  async function download() {
    try {
      setError('')
      const res = await api.get<Blob>(path, { params: { search, format: 'csv' }, responseType: 'blob' })
      const url = URL.createObjectURL(res.data),
        a = document.createElement('a')
      a.href = url
      a.download = 'business-members.csv'
      a.click()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
    } catch (e) {
      setError(attributeError(e, t('cmdbExt.saveFailed')))
    }
  }
  return (
    <details className="mt-1" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer text-xs">{t('network.members')}</summary>
      {open && (
        <div className="grid gap-2">
          <Input
            label={t('common.search')}
            value={search}
            onChange={(e) => {
              setSearch(e.target.value)
              setPage(1)
            }}
          />
          <ReportQueryState query={q}>
            {q.data && (
              <>
                <p>{t('network.memberCount', { count: q.data.meta.total })}</p>
                <ul>
                  {q.data.data.map((v) => (
                    <li key={v.id}>
                      {v.name}
                      {v.service_class && ' · ' + t('network.class.' + v.service_class)}
                    </li>
                  ))}
                </ul>
                <div className="flex gap-2">
                  <Button size="sm" disabled={page <= 1} onClick={() => setPage(page - 1)}>
                    {t('network.prev')}
                  </Button>
                  <Button size="sm" disabled={page >= q.data.meta.total_pages} onClick={() => setPage(page + 1)}>
                    {t('network.more')}
                  </Button>
                  <Button size="sm" onClick={download}>
                    {t('network.export')}
                  </Button>
                </div>
              </>
            )}
          </ReportQueryState>
          {error && <p role="alert">{error}</p>}
        </div>
      )}
    </details>
  )
}
