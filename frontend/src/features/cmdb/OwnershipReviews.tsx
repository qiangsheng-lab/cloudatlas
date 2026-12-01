import { useQuery } from '@tanstack/react-query'
import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'

type Kind = 'internal' | 'external' | 'owner'
interface Queue {
  counts: { [K in Kind]: number }
  total: number
  items: { id: string; name: string; kind: Kind; item: string; state: string }[]
}
export function OwnershipReviews({ orgId }: { orgId: string }) {
  const { t } = useTranslation()
  const [kind, select] = useState<Kind | ''>('')
  const [page, setPage] = useState(1)
  const [q, search] = useState('')
  const query = useQuery({
    queryKey: ['ownership-reviews', orgId, kind, page, q],
    queryFn: async ({ signal }) =>
      (
        await api.get<{ data: Queue }>('/orgs/' + orgId + '/cmdb/ownership/reviews', {
          params: { kind: kind.trim(), page, q },
          signal,
        })
      ).data.data,
  })
  return (
    <section className="panel p-4 space-y-3">
      <h2 className="panel-title">{t('ownership.queue')}</h2>
      <Input
        type="search"
        label={t('ownership.findDeployment')}
        value={q}
        onChange={(e) => {
          search(e.target.value)
          setPage(1)
        }}
      />
      <ReportQueryState query={query}>
        {query.data && (
          <>
            <div className="flex flex-wrap gap-2">
              {(['internal', 'external', 'owner'] as const).map((k) => (
                <Button
                  key={k}
                  size="sm"
                  aria-pressed={kind === k}
                  variant={kind === k ? 'primary' : 'secondary'}
                  onClick={() => {
                    select(kind === k ? '' : k)
                    setPage(1)
                  }}
                >
                  {t('ownership.' + k)} · {query.data!.counts[k]}
                </Button>
              ))}
            </div>
            {kind.trim() && (
              <>
                <ul className="divide-y divide-edge">
                  {query.data.items.map((row) => (
                    <li key={row.id + row.item} className="flex flex-wrap justify-between gap-2 py-2 text-sm">
                      <Link
                        className="text-link break-all"
                        to={
                          '/services?' +
                          new URLSearchParams({ view: 'topology', org: orgId, by: 'deployment', subject: row.id })
                        }
                      >
                        {row.name}
                      </Link>
                      <span>{t('ownership.' + row.state)}</span>
                    </li>
                  ))}
                </ul>
                {!query.data.items.length && <p>{t('ownership.nonePending')}</p>}
                {query.data.total > 25 && (
                  <div className="flex items-center gap-2">
                    <Button size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>
                      {t('network.prev')}
                    </Button>
                    <span>
                      {page} / {Math.ceil(query.data.total / 25)}
                    </span>
                    <Button size="sm" disabled={page * 25 >= query.data.total} onClick={() => setPage(page + 1)}>
                      {t('network.more')}
                    </Button>
                  </div>
                )}
              </>
            )}
          </>
        )}
      </ReportQueryState>
    </section>
  )
}
