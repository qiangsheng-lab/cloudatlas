import { Input } from '@cloudflare/kumo/components/input'
import { Button } from '@cloudflare/kumo/components/button'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { attributeError } from '../cmdb/AttributeFields'
import api from '../../lib/api'

interface Entry {
  id: string
  name: string
  email?: string
}
interface Grant {
  kind: 'account' | 'product' | 'expense'
  resource_id: string
  user_id: string
}
interface Directory {
  members: Entry[]
  accounts: Entry[]
  products: Entry[]
  grants: Grant[]
  history: {
    id: string
    action: string
    actor: string
    created_at: string
    kind: string
    resource_id: string
    subject_id: string
  }[]
}
export function ReadGrants({ ws }: { ws: string }) {
  const { t, i18n } = useTranslation(),
    client = useQueryClient(),
    [open, setOpen] = useState(false)
  const [kind, setKind] = useState<Grant['kind']>('account'),
    [id, select] = useState(''),
    [user, setUser] = useState('')
  const [email, setEmail] = useState('')
  const join = useMutation({
    mutationFn: () => api.post('/workspaces/' + ws + '/read-members', { email: email.trim() }),
    onSuccess: async (res) => {
      setEmail('')
      await client.invalidateQueries({ queryKey: ['ws-grants', ws] })
      setUser(res.data.data.id)
    },
  })
  const path = '/workspaces/' + ws + '/read-grants'
  const q = useQuery({
    queryKey: ['ws-grants', ws],
    enabled: open,
    queryFn: async ({ signal }) => (await api.get<{ data: Directory }>(path, { signal })).data.data,
  })
  const save = useMutation({
    mutationFn: (v: { grant: Grant; remove: boolean }) => {
      const g = v.grant,
        url = path + '/' + g.kind + '/' + g.resource_id + '/' + g.user_id
      return v.remove ? api.delete(url) : api.put(url, {})
    },
    onSuccess: () => client.invalidateQueries({ predicate: (q) => q.queryKey[1] === ws }),
  })
  const resource = (g: Grant) =>
    (g.kind === 'product' ? q.data?.products : q.data?.accounts)?.find((i) => i.id === g.resource_id)?.name ||
    g.resource_id
  return (
    <details className="panel p-4 mb-4" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer font-semibold">{t('ws.grants')}</summary>
      {open && (
        <ReportQueryState query={q}>
          {q.data && (
            <div className="space-y-3 pt-3">
              <details>
                <summary className="text-link cursor-pointer text-sm">{t('ws.addMember')}</summary>
                <form
                  className="flex flex-wrap items-end gap-2 py-2"
                  onSubmit={(e) => {
                    e.preventDefault()
                    join.mutate()
                  }}
                >
                  <Input
                    type="email"
                    label={t('ws.email')}
                    required
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                  />
                  <Button size="sm" type="submit" disabled={!email.trim() || join.isPending}>
                    {t('ws.addMember')}
                  </Button>
                </form>
                {join.isError && (
                  <p role="alert" className="text-danger">
                    {attributeError(join.error, t('ws.failed'))}
                  </p>
                )}
              </details>
              <div className="grid gap-3 sm:grid-cols-3">
                <SelectField
                  label={t('ws.action')}
                  value={kind}
                  onValueChange={(k) => {
                    setKind(k as Grant['kind'])
                    select('')
                  }}
                  items={(['account', 'expense', 'product'] as const).map((value) => ({
                    value,
                    label: t('ws.read.' + value),
                  }))}
                />
                <SelectField
                  label={t('ws.target')}
                  value={id}
                  onValueChange={select}
                  items={[
                    { value: '', label: t('ws.choose') },
                    ...(kind === 'product' ? q.data.products : q.data.accounts).map((i) => ({
                      value: i.id,
                      label: i.name,
                    })),
                  ]}
                />
                <SelectField
                  label={t('ws.member')}
                  value={user}
                  onValueChange={setUser}
                  items={[
                    { value: '', label: t('ws.choose') },
                    ...q.data.members.map((i) => ({ value: i.id, label: i.name + ' · ' + i.email })),
                  ]}
                />
              </div>
              <Button
                variant="primary"
                size="sm"
                disabled={!id || !user || save.isPending}
                onClick={() => save.mutate({ grant: { kind, resource_id: id, user_id: user }, remove: false })}
              >
                {t('ws.grant')}
              </Button>
              {save.isError && (
                <p role="alert" className="text-danger">
                  {attributeError(save.error, t('ws.failed'))}
                </p>
              )}
              <ul className="divide-y divide-edge">
                {q.data.grants.map((g) => (
                  <li
                    key={[g.kind, g.resource_id, g.user_id].join('/')}
                    className="flex flex-wrap justify-between gap-2 py-2 text-sm"
                  >
                    <span>
                      {resource(g)} · {t('ws.read.' + g.kind)} ·{' '}
                      {q.data!.members.find((m) => m.id === g.user_id)?.email || g.user_id}
                    </span>
                    <Button
                      size="sm"
                      variant="secondary-destructive"
                      disabled={save.isPending}
                      onClick={() => save.mutate({ grant: g, remove: true })}
                    >
                      {t('ws.revoke')}
                    </Button>
                  </li>
                ))}
              </ul>
              {!!q.data.history.length && (
                <details>
                  <summary>{t('ws.audit')}</summary>
                  <ul className="text-sm">
                    {q.data.history.map((h) => (
                      <li key={h.id}>
                        {new Date(h.created_at).toLocaleString(i18n.language)} · {h.actor} ·{' '}
                        {t('ws.audit.' + h.action)} ·{' '}
                        {h.kind === 'workspace'
                          ? t('ws.workspace')
                          : (h.kind === 'product' ? q.data!.products : q.data!.accounts).find(
                              (r) => r.id === h.resource_id,
                            )?.name || h.resource_id}{' '}
                        · {q.data!.members.find((m) => m.id === h.subject_id)?.email || h.subject_id}
                      </li>
                    ))}
                  </ul>
                </details>
              )}
            </div>
          )}
        </ReportQueryState>
      )}
    </details>
  )
}
