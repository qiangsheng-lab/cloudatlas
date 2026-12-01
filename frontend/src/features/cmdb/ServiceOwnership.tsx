import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import { newUuid } from '../../lib/uuid'
import api from '../../lib/api'
import { attributeError } from './AttributeFields'

type Kind = 'internal' | 'external' | 'owner'
export interface Member {
  id: string
  name: string
  email?: string
}
interface Item {
  item: string
  kind: Kind
  value_id: string | null
  name: string | null
  state: string
  version: string
  basis: string
  reason?: string
  decided_by?: string
  decided_at?: string
  registered: boolean
  coverage?: string
  routes: { ingress: string; host: string; path: string; backend: string }[]
}
interface Record {
  access: { can_ingress: boolean; can_owner: boolean; can_revoke: boolean }
  default_contact: Member | null
  items: Item[]
}
export function MemberPicker({
  endpoint,
  value,
  onChange,
  label,
  initial,
}: {
  endpoint: string
  value: string
  onChange: (id: string) => void
  label: string
  initial?: Member | null
}) {
  const { t } = useTranslation()
  const [q, search] = useState('')
  const result = useQuery({
    queryKey: ['ownership-members', endpoint, q],
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Member[] }>(endpoint, { params: { q }, signal })).data.data,
  })
  const members = result.data || []
  const choices = initial && !members.some((m) => m.id === initial.id) ? [initial, ...members] : members
  return (
    <div className="grid gap-2 sm:grid-cols-2">
      <Input
        type="search"
        label={t('ownership.searchMember')}
        value={q}
        onChange={(e) => search(e.target.value)}
      />
      <ReportQueryState query={result}>
        <SelectField
          label={label}
          value={value}
          onValueChange={onChange}
          items={[
            { value: '', label: t('ownership.chooseMember') },
            ...choices.map((m) => ({ value: m.id, label: [m.name, m.email].filter(Boolean).join(' · ') })),
          ]}
        />
      </ReportQueryState>
    </div>
  )
}

function DecisionRow({ base, item, record }: { base: string; item: Item; record: Record }) {
  const { t, i18n } = useTranslation()
  const client = useQueryClient()
  const [action, setAction] = useState('')
  const [reason, setReason] = useState('')
  const [publication, setPublication] = useState('')
  const [member, setMember] = useState(item.kind === 'owner' ? item.value_id || '' : '')
  const [message, setMessage] = useState('')
  const [operation, setOperation] = useState('')
  const allowed = item.kind === 'owner' ? record.access.can_owner : record.access.can_ingress
  const referenceNeeded =
    item.kind !== 'owner' && action === 'confirm' && (item.basis !== 'route' || item.coverage !== 'complete')
  const save = useMutation({
    mutationFn: async () =>
      api.post(base + '/decisions', {
        operation_id: operation,
        item: item.item,
        expected_version: item.version,
        decision: action,
        reason,
        value_id: item.kind === 'owner' ? member || null : item.value_id,
        publication_reference: publication.trim() || null,
      }),
    onSuccess: async () => {
      setMessage(t('ownership.saved'))
      setAction('')
      await client.invalidateQueries()
    },
  })
  function edit(next: string) {
    setAction(next)
    setOperation(newUuid())
    setMessage('')
    setReason('')
    setPublication('')
    save.reset()
  }
  return (
    <article className="rounded-lg border border-edge p-3 space-y-2" aria-label={t('ownership.' + item.kind)}>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h4 className="font-semibold">{t('ownership.' + item.kind)}</h4>
        <span className={item.state === 'confirmed' ? 'text-sm text-success' : 'text-sm text-secondary'}>
          {t('ownership.' + item.state)}
        </span>
      </div>
      {item.name && <div className="break-words">{item.name}</div>}
      {item.kind !== 'owner' && item.basis !== 'none' && (
        <p className="text-sm text-muted">{t('ownership.basis.' + item.basis)}</p>
      )}
      {item.routes.length > 0 && (
        <details>
          <summary className="cursor-pointer text-sm text-link">
            {t('ownership.routeEvidence', { count: item.routes.length })}
          </summary>
          <ul className="mt-2 space-y-1 text-sm">
            {item.routes.map((r) => (
              <li className="break-all" key={JSON.stringify(r)}>
                {r.ingress} · {r.host || '*'}
                {r.path} → {r.backend}
              </li>
            ))}
          </ul>
        </details>
      )}
      {item.decided_by && (
        <p className="text-sm text-secondary">
          {item.decided_by} · {item.decided_at && new Date(item.decided_at).toLocaleString(i18n.language)} ·{' '}
          {item.reason}
        </p>
      )}
      {!action && (
        <div className="flex flex-wrap gap-2">
          {allowed && (item.kind === 'owner' || item.value_id) && (
            <Button size="sm" onClick={() => edit('confirm')}>
              {t(item.state === 'confirmed' ? (item.kind === 'owner' ? 'ownership.changeOwner' : 'ownership.reconfirm') : 'ownership.confirm')}
            </Button>
          )}
          {allowed && item.value_id && item.kind !== 'owner' && !item.registered && item.state !== 'rejected' && (
            <Button size="sm" onClick={() => edit('reject')}>
              {t('ownership.reject')}
            </Button>
          )}
          {allowed && !item.value_id && item.kind !== 'owner' && item.state !== 'not_applicable' && (
            <Button size="sm" onClick={() => edit('not_applicable')}>
              {t('ownership.not_applicable')}
            </Button>
          )}
          {record.access.can_revoke && item.decided_at && item.state !== 'revoked' && (
            <Button size="sm" variant="secondary-destructive" onClick={() => edit('revoke')}>
              {t('ownership.revoke')}
            </Button>
          )}
        </div>
      )}
      {action && (
        <form
          className="grid gap-3 border-t border-edge pt-3"
          onSubmit={(e) => {
            e.preventDefault()
            save.mutate()
          }}
        >
          {item.kind === 'owner' && action === 'confirm' && (
            <>
              <MemberPicker
                endpoint={base + '/members'}
                value={member}
                onChange={setMember}
                label={t('ownership.owner')}
                initial={record.default_contact}
              />
              {record.default_contact && (
                <Button type="button" size="sm" onClick={() => setMember(record.default_contact!.id)}>
                  {t('ownership.useDefault', { name: record.default_contact.name })}
                </Button>
              )}
            </>
          )}
          {referenceNeeded && (
            <Input
              required
              label={t('ownership.publication')}
              value={publication}
              maxLength={1200}
              onChange={(e) => setPublication(e.target.value)}
            />
          )}
          <Input
            required
            label={t('ownership.reason')}
            value={reason}
            maxLength={1200}
            onChange={(e) => setReason(e.target.value)}
          />
          <div className="flex gap-2">
            <Button
              type="submit"
              variant="primary"
              disabled={
                save.isPending ||
                !reason.trim() ||
                (referenceNeeded && !publication.trim()) ||
                (item.kind === 'owner' && action === 'confirm' && !member)
              }
            >
              {t('ownership.' + action)}
            </Button>
            <Button type="button" onClick={() => setAction('')}>
              {t('common.cancel')}
            </Button>
          </div>
          {save.isError && (
            <div role="alert" className="text-sm text-danger">
              {attributeError(save.error, t('ownership.failed'))}{' '}
              <Button size="sm" type="button" onClick={() => client.invalidateQueries()}>
                {t('dashboard.retry')}
              </Button>
            </div>
          )}
        </form>
      )}
      {message && (
        <p role="status" className="text-sm text-success">
          {message}
        </p>
      )}
    </article>
  )
}
interface AuditEntry {
  id: string
  item: string
  state: string
  reason: string
  actor: string | null
  source: string
  time: string
  publication_reference?: string
}
function OwnershipHistory({ base }: { base: string }) {
  const { t, i18n } = useTranslation()
  const [open, setOpen] = useState(false),
    [page, setPage] = useState(1)
  const history = useQuery({
    queryKey: ['ownership-history', base, page],
    enabled: open,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: AuditEntry[]; more: boolean }>(base + '/history', { params: { page }, signal })).data,
  })
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer text-sm font-medium">{t('ownership.history')}</summary>
      {open && (
        <ReportQueryState query={history}>
          {history.data && (
            <div className="space-y-2 pt-2">
              {!history.data.data.length && <p className="text-sm text-muted">{t('ownership.noHistory')}</p>}
              {history.data.data.map((h) => (
                <article key={h.id} className="border-b border-edge py-2 text-sm">
                  <p>
                    {t('ownership.' + h.item.split(':')[0])} · {t('ownership.' + h.state)}
                  </p>
                  <p className="text-secondary">
                    {h.actor || t('ownership.discovery')} · {new Date(h.time).toLocaleString(i18n.language)}
                  </p>
                  <p>{h.reason}</p>
                  {h.publication_reference && <p className="break-words">{h.publication_reference}</p>}
                </article>
              ))}
              {(page > 1 || history.data.more) && (
                <div className="flex gap-2">
                  <Button size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>
                    {t('network.prev')}
                  </Button>
                  <Button size="sm" disabled={!history.data.more} onClick={() => setPage(page + 1)}>
                    {t('network.more')}
                  </Button>
                </div>
              )}
            </div>
          )}
        </ReportQueryState>
      )}
    </details>
  )
}
export function ServiceOwnership({ orgId, id }: { orgId: string; id: string }) {
  const { t } = useTranslation()
  const base = '/orgs/' + orgId + '/services/' + id + '/ownership'
  const result = useQuery({
    queryKey: ['service-ownership', orgId, id],
    queryFn: async ({ signal }) => (await api.get<{ data: Record }>(base, { signal })).data.data,
  })
  return (
    <section className="panel space-y-3 p-4" aria-label={t('ownership.title')}>
      <h3 className="panel-title">{t('ownership.title')}</h3>
      <ReportQueryState query={result}>
        {result.data && (
          <div className="grid gap-3">
            {result.data.items.map((item) => (
              <DecisionRow
                key={base + '/' + item.item + '/' + item.version}
                base={base}
                item={item}
                record={result.data!}
              />
            ))}
          </div>
        )}
      </ReportQueryState>
      <OwnershipHistory base={base} />
    </section>
  )
}
