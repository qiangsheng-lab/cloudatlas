import { Button } from '@cloudflare/kumo/components/button'
import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'
import type { Paginated } from '../../types'

type Props = { orgId: string; by: string; subject?: string | null; panel: 'activity' | 'costs' }
type Cost = {
  amount: number | null
  currency: string
  from: string
  through: string
  matched_cis: number
  direct_cis: number
  other_currency_bills: number
}
type Entry = { id: string; name: string; at: string; action: string; records: number }
export function ScopeOperations(props: Props) {
  return <Operations key={[props.orgId, props.by, props.subject, props.panel].join('/')} {...props} />
}
function Operations({ orgId, by, subject, panel }: Props) {
  const { t, i18n } = useTranslation()
  const [page, setPage] = useState(1)
  const params = { by, subject: subject || undefined }
  const costs = useQuery({
    queryKey: ['scope-costs', orgId, by, subject],
    enabled: panel === 'costs',
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Cost }>(`/orgs/${orgId}/catalog/costs`, { params, signal })).data.data,
  })
  const activity = useQuery({
    queryKey: ['scope-activity', orgId, by, subject, page],
    enabled: panel === 'activity',
    queryFn: async ({ signal }) =>
      (
        await api.get<Paginated<Entry>>(`/orgs/${orgId}/catalog/activity`, {
          params: { ...params, page, per_page: 20 },
          signal,
        })
      ).data,
  })
  if (panel === 'costs')
    return (
      <ReportQueryState query={costs}>
        {costs.data && (
          <section className="panel space-y-2 p-4">
            <h3 className="panel-title">{t('governance.costs')}</h3>
            <strong>
              {costs.data.amount === null
                ? t('governance.noBills')
                : new Intl.NumberFormat(i18n.language, {
                    style: 'currency',
                    currency: costs.data.currency,
                  }).format(costs.data.amount)}
            </strong>
            <p className="text-sm text-secondary">
              {costs.data.from} – {costs.data.through} · {costs.data.currency}
            </p>
            <p className="text-sm">
              {t('governance.billCoverage', {
                matched: costs.data.matched_cis,
                total: costs.data.direct_cis,
                other: costs.data.other_currency_bills,
              })}
            </p>
          </section>
        )}
      </ReportQueryState>
    )
  return (
    <ReportQueryState query={activity}>
      {activity.data && (
        <section className="panel space-y-3 p-4">
          <h3 className="panel-title">{t('governance.activity')}</h3>
          <p className="panel-caption">{t('governance.currentHistory')}</p>
          {activity.data.data.length === 0 && <p>{t('governance.noRows')}</p>}
          <ul className="divide-y divide-edge">
            {activity.data.data.map((e) => (
              <li key={e.id} className="flex flex-wrap gap-2 py-2 text-sm">
                <time dateTime={e.at}>{new Date(e.at).toLocaleString(i18n.language)}</time>
                <strong>{e.name}</strong>
                <span>{e.action}</span>
                {e.records > 1 && <span>× {e.records}</span>}
              </li>
            ))}
          </ul>
          <div className="flex gap-2">
            <Button size="sm" disabled={page <= 1} onClick={() => setPage(page - 1)}>
              {t('pagination.prev')}
            </Button>
            <Button size="sm" disabled={page >= activity.data.meta.total_pages} onClick={() => setPage(page + 1)}>
              {t('pagination.next')}
            </Button>
          </div>
        </section>
      )}
    </ReportQueryState>
  )
}
