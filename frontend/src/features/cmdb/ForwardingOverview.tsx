import { useQuery } from '@tanstack/react-query'
import { Button } from '@cloudflare/kumo/components/button'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'
import type { Paginated } from '../../types'
import { ImpactLink } from './ImpactLink'
import { NetworkEvidence } from './NetworkEvidence'

interface Row {
  deployment_id: string
  deployment_name: string
  lb_id: string
  lb_name: string
  target_id: string | null
  target_name: string | null
  edge_id: string | null
  coverage: string
}
export function ForwardingOverview(props: { orgId: string; by: string; subject: string }) {
  return <Paths key={[props.orgId, props.by, props.subject].join('/')} {...props} />
}
function Paths({ orgId, by, subject }: { orgId: string; by: string; subject: string }) {
  const { t } = useTranslation(),
    [page, setPage] = useState(1)
  const q = useQuery({
    queryKey: ['forwarding-overview', orgId, by, subject, page],
    queryFn: async ({ signal }) =>
      (
        await api.get<Paginated<Row>>('/orgs/' + orgId + '/cmdb/network/forwarding', {
          params: { by, subject, page, per_page: 6 },
          signal,
        })
      ).data,
  })
  return (
    <section className="panel p-3">
      <h3 className="panel-title">{t('network.paths')}</h3>
      <ReportQueryState query={q}>
        {q.data && (
          <>
            {!q.data.meta.total && <p className="text-sm text-muted">{t('network.noIngress')}</p>}
            {q.data.data.map((r) => (
              <article
                key={[r.deployment_id, r.lb_id, r.edge_id].join('/')}
                className="min-w-0 border-b border-edge py-2 text-sm [overflow-wrap:anywhere]"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <span>{r.deployment_name}</span>
                  <span aria-hidden>→</span>
                  <Link className="text-link" state={{cmdbReturn:true,orgId}} to={'/cmdb?' + new URLSearchParams({ ci: r.lb_id, org: orgId })}>
                    {r.lb_name}
                  </Link>
                  <span aria-hidden>→</span>
                  {r.target_id && r.target_name ? (
                    <ImpactLink orgId={orgId} id={r.target_id} name={r.target_name} showName networkMode="forwarding" />
                  ) : (
                    <span>{t('network.' + (r.coverage === 'complete' ? 'empty' : r.coverage))}</span>
                  )}
                </div>
                {r.target_id && r.coverage !== 'complete' && (
                  <small className={r.coverage==='scoped'?'text-muted':'text-warning'}>{t('network.'+r.coverage)}</small>
                )}
                <NetworkEvidence orgId={orgId} deploymentId={r.deployment_id} edgeId={r.edge_id ?? undefined} ciId={r.lb_id} />
              </article>
            ))}
            {q.data.meta.total_pages > 1 && (
              <div className="flex gap-2 pt-2">
                <Button size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>
                  {t('network.prev')}
                </Button>
                <Button size="sm" disabled={page >= q.data.meta.total_pages} onClick={() => setPage(page + 1)}>
                  {t('network.more')}
                </Button>
              </div>
            )}
          </>
        )}
      </ReportQueryState>
    </section>
  )
}
