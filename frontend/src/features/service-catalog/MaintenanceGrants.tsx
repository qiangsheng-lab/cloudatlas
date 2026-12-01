import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { attributeError } from '../cmdb/AttributeFields'
import { MemberPicker } from '../cmdb/ServiceOwnership'
import type { CatalogData, CatalogEntry } from './types'

interface Grants {
  version: string
  grants: { user_id: string; name: string; action: string }[]
}
export function MaintenanceGrants({
  orgId,
  service,
  data,
}: {
  orgId: string
  service: CatalogEntry
  data: CatalogData
}) {
  const { t } = useTranslation()
  const client = useQueryClient(),
    base = '/orgs/' + orgId + '/catalog/services/' + service.id
  const [opened, open] = useState(false),
    [member, choose] = useState(''),
    [action, setAction] = useState('confirm_ingress')
  const [contact, setContact] = useState(service.default_contact_id || ''),
    [search, setSearch] = useState('')
  const [team, setTeam] = useState(''),
    [product, setProduct] = useState(''),
    [also, setAlso] = useState<string[]>([])
  const [notice, setNotice] = useState('')
  const grants = useQuery({
    queryKey: ['maintenance-grants', orgId, service.id],
    enabled: opened && !!data.can_manage_grants,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Grants }>(base + '/maintenance-grants', { signal })).data.data,
  })
  const change = useMutation({
    mutationFn: async (op: { mode: 'add' | 'remove'; user_id: string; action: string }) => {
      const extras = await Promise.all(
        also.map(async (id) => ({
          service_id: id,
          expected_version: (
            await api.get<{ data: Grants }>('/orgs/' + orgId + '/catalog/services/' + id + '/maintenance-grants')
          ).data.data.version,
        })),
      )
      return api.put(base + '/maintenance-grants', {
        expected_version: grants.data!.version,
        [op.mode]: [{ user_id: op.user_id, action: op.action }],
        also: extras,
      })
    },
    onSuccess: async () => {
      setNotice(t('ownership.saved'))
      await client.invalidateQueries()
    },
  })
  const saveContact = useMutation({
    mutationFn: () =>
      api.put(base + '/default-contact', {
        expected_id: service.default_contact_id || null,
        contact_id: contact || null,
      }),
    onSuccess: async () => {
      setNotice(t('ownership.saved'))
      await client.invalidateQueries()
    },
  })
  const filtered = data.services.filter(
    (s) =>
      s.id !== service.id &&
      (!team || s.team_id === team) &&
      (!product || (data.applications || []).some((a) => a.id === s.application_id && a.product_id === product)) &&
      s.name.toLowerCase().includes(search.toLowerCase()),
  )
  return (
    <details className="panel p-4" open={opened} onToggle={(e) => open(e.currentTarget.open)}>
      <summary className="cursor-pointer font-semibold">{t('ownership.maintenance')}</summary>
      {opened && (
        <div className="mt-3 space-y-4">
          {data.can_edit_catalog && (
            <div className="grid gap-2">
              <MemberPicker
                label={t('ownership.default')}
                endpoint={base + '/maintenance-members'}
                value={contact}
                onChange={setContact}
              />
              <Button
                size="sm"
                disabled={saveContact.isPending || contact === (service.default_contact_id || '')}
                onClick={() => saveContact.mutate()}
              >
                {t('ownership.saveContact')}
              </Button>
            </div>
          )}
          {data.can_manage_grants && (
            <ReportQueryState query={grants}>
              {grants.data && (
                <div className="space-y-3">
                  <p className="text-sm text-secondary">{t('ownership.grantScope')}</p>
                  <MemberPicker
                    label={t('ownership.maintainer')}
                    endpoint={base + '/maintenance-members'}
                    value={member}
                    onChange={choose}
                  />
                  <SelectField
                    label={t('ownership.action')}
                    value={action}
                    onValueChange={setAction}
                    items={['confirm_ingress', 'maintain_owner'].map((value) => ({
                      value,
                      label: t('ownership.' + value),
                    }))}
                  />
                  <details>
                    <summary className="text-link cursor-pointer text-sm">
                      {t('ownership.also', { count: also.length })}
                    </summary>
                    <div className="grid gap-2 py-2 sm:grid-cols-2">
                      {(
                        [
                          ['team', team, setTeam, data.teams],
                          ['product', product, setProduct, data.products || []],
                        ] as const
                      ).map(([key, val, set, items]) => (
                        <SelectField
                          key={key}
                          label={t('ownership.' + key)}
                          value={val}
                          onValueChange={set}
                          items={[
                            { value: '', label: t('ownership.all') },
                            ...items.map((i) => ({ value: i.id, label: i.name })),
                          ]}
                        />
                      ))}
                    </div>
                    <Input
                      type="search"
                      label={t('common.search')}
                      value={search}
                      onChange={(e) => setSearch(e.target.value)}
                    />
                    <div className="grid max-h-40 overflow-y-auto">
                      {filtered.map((s) => (
                        <label className="flex gap-2 py-1" key={s.id}>
                          <input
                            type="checkbox"
                            checked={also.includes(s.id)}
                            onChange={(e) =>
                              setAlso(e.target.checked ? [...also, s.id] : also.filter((v) => v !== s.id))
                            }
                          />
                          {s.name}
                        </label>
                      ))}
                    </div>
                  </details>
                  <Button
                    variant="primary"
                    size="sm"
                    disabled={!member || change.isPending}
                    onClick={() => change.mutate({ mode: 'add', user_id: member, action })}
                  >
                    {t('ownership.grant')}
                  </Button>
                  <ul className="divide-y divide-edge">
                    {grants.data.grants.map((g) => (
                      <li
                        className="flex items-center justify-between gap-2 py-2 text-sm"
                        key={g.user_id + g.action}
                      >
                        {g.name} · {t('ownership.' + g.action)}
                        <Button
                          variant="secondary-destructive"
                          size="sm"
                          disabled={change.isPending}
                          onClick={() => change.mutate({ mode: 'remove', ...g })}
                        >
                          {t('ownership.removeGrant')}
                        </Button>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </ReportQueryState>
          )}
          {(saveContact.isError || change.isError) && (
            <p role="alert" className="text-danger">
              {attributeError(saveContact.error || change.error, t('ownership.failed'))}
            </p>
          )}
          {notice && (
            <p role="status" className="text-sm text-success">
              {notice}
            </p>
          )}
        </div>
      )}
    </details>
  )
}
