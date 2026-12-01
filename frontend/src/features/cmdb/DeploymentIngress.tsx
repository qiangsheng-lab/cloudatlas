import { Button } from '@cloudflare/kumo/components/button'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { CiPicker } from '../../components/shared/CiPicker'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'
import type { Paginated } from '../../types'
import { attributeError } from './AttributeFields'
import { NetworkEvidence } from './NetworkEvidence'

interface Entry {
  id: string
  name: string
}
interface Settings {
  owner_id: string | null
  entries: Entry[]
  version: string
}
interface Member {
  user_id: string
  display_name: string
  email: string
}
export const loadBalancerType = '20000000-0000-0000-0000-000000000006'

export function DeploymentIngress({ orgId, id }: { orgId: string; id: string }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const query = useQuery({
    queryKey: ['deployment-ingress', orgId, id],
    enabled: open,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Settings }>(`/orgs/${orgId}/services/${id}/ingress`, { signal })).data.data,
  })
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)} className="panel p-3">
      <summary className="cursor-pointer font-medium">{t('network.ingress')}</summary>
      {open && (
        <ReportQueryState query={query}>
          {query.data && <IngressEditor key={query.data.version} {...{ id, orgId }} value={query.data} />}
        </ReportQueryState>
      )}
    </details>
  )
}
function IngressEditor({ orgId, id, value }: { orgId: string; id: string; value: Settings }) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const [owner, setOwner] = useState(value.owner_id || '')
  const [ids, setIds] = useState(value.entries.map((e) => e.id))
  const [selection, setSelection] = useState('')
  const members = useQuery({
    queryKey: ['deployment-owner-members', orgId],
    queryFn: async ({ signal }) => {
      const rows: Member[] = []
      for (let page = 1; ; page++) {
        const { data } = await api.get<Paginated<Member>>(`/organizations/${orgId}/members`, {
          params: { page, per_page: 200 },
          signal,
        })
        rows.push(...data.data)
        if (page >= data.meta.total_pages) return rows
      }
    },
  })
  const save = useMutation({
    mutationFn: () =>
      api.put(`/orgs/${orgId}/services/${id}/ingress`, {
        owner_id: owner || null,
        ingress_ids: ids,
        expected: value.version,
      }),
    onSuccess: () => client.invalidateQueries(),
  })
  return (
    <div className="mt-3 grid gap-3">
      <ReportQueryState query={members}>
        <SelectField
          label={t('network.owner')}
          value={owner}
          onValueChange={setOwner}
          items={[
            { value: '', label: t('network.none') },
            ...(members.data || []).map((m) => ({ value: m.user_id, label: m.display_name + ' · ' + m.email })),
          ]}
        />
      </ReportQueryState>
      <CiPicker
        orgId={orgId}
        ciTypeId={loadBalancerType}
        value={selection}
        onChange={setSelection}
        excludeIds={ids}
        placeholder={t('network.pick')}
      />
      <Button
        size="sm"
        disabled={!selection}
        onClick={() => {
          setIds([...ids, selection])
          setSelection('')
        }}
      >
        {t('network.pick')}
      </Button>
      {ids.map((ci) => (
        <div key={ci} className="border-s-2 border-edge ps-2">
          <div className="flex items-center justify-between gap-2">
            <span className="break-all">{value.entries.find((e) => e.id === ci)?.name ?? ci}</span>
            <Button variant="ghost" size="sm" onClick={() => setIds(ids.filter((v) => v !== ci))}>
              {t('network.detach')}
            </Button>
          </div>
          <NetworkEvidence orgId={orgId} deploymentId={id} ciId={ci} />
        </div>
      ))}
      <Button variant="primary" disabled={save.isPending || !members.isSuccess} onClick={() => save.mutate()}>
        {t('common.save')}
      </Button>
      {save.isError && <p role="alert">{attributeError(save.error, t('cmdbExt.saveFailed'))}</p>}
    </div>
  )
}
