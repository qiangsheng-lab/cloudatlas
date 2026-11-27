import { Button } from '@cloudflare/kumo/components/button'
import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'
import { ImpactLink } from './ImpactLink'
import type { PageMeta } from '../../types'

interface Binding {
  current?: boolean
  backend_port?: number
  listener_status?: string
  rule_status?: string
  condition_types?: string[]
  kind: string
  listener_id?: string
  listener_port?: number
  protocol?: string
  rule_id?: string
  weight?: number
}
interface Observation {
  id: string
  product: string
  group_kind: string
  group_id: string
  target_type: string
  target_id?: string
  target_name?: string
  forwarding?: boolean
  target_ci_id?: string
  registration_status?: string
  health?: string
  role?: string
  server_ip?: string
  port?: number
  weight?: number
  confirmed_at?: string
  resolution: string
  status: string
  bindings: Binding[]
}
interface Evidence {
  data: Observation[]
  meta: PageMeta & { coverage: string; issues?: string[]; observed_at?: string; pending?: number }
}
export function NetworkEvidence({ orgId, edgeId, ciId, deploymentId }: { orgId: string; edgeId?: string; ciId?: string; deploymentId?: string }) {
  const { t, i18n } = useTranslation()
  const [open, setOpen] = useState(false)
  const [page, setPage] = useState(1)
  const endpoint = edgeId ? 'cmdb/network/edges/' + edgeId + '/evidence' : 'cis/' + ciId + '/network-evidence'
  const query = useQuery({
    queryKey: ['network-evidence', orgId, endpoint, deploymentId, page],
    enabled: open,
    queryFn: async ({ signal }) =>
      (await api.get<Evidence>('/orgs/' + orgId + '/' + endpoint, { params: { page, per_page: 20, deployment_id: deploymentId }, signal })).data,
  })
  const result = query.data
  const date = (iso: string) => new Date(iso).toLocaleString(i18n.language)
  return (
    <details className="basis-full py-2" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer text-xs text-accent">{t('network.evidence')}</summary>
      {open && (
        <ReportQueryState query={query}>
          {result && (
            <div className="grid min-w-0 gap-2 text-xs [overflow-wrap:anywhere]">
              {result.meta.coverage !== 'complete' && (
                <p>{t('network.' + result.meta.coverage, { defaultValue: result.meta.coverage })}</p>
              )}
              {result.meta.issues?.length ? (
                <p>
                  {t('network.reason')} · {result.meta.issues.join(' · ')}
                </p>
              ) : null}
              {result.meta.observed_at && (
                <time dateTime={result.meta.observed_at}>
                  {t('network.confirmed')} · {date(result.meta.observed_at)}
                </time>
              )}
              {result.meta.pending != null && result.meta.pending > 0 && (
                <p>
                  {t('network.pending')} · {result.meta.pending}
                </p>
              )}
              {result.meta.coverage === 'complete' && !result.data.length && !result.meta.pending && (
                <p>{t('network.empty')}</p>
              )}
              {result.data.map((o) => (
                <article className="rounded border border-edge p-2" key={o.id}>
                  <strong>
                    {o.product?.toUpperCase()} · {o.group_kind} · {o.group_id}
                  </strong>
                  <p>
                    {t('network.source')} ·{' '}
                    {o.target_ci_id && o.target_name && <ImpactLink orgId={orgId} id={o.target_ci_id} name={o.target_name} showName networkMode={o.forwarding?'forwarding':undefined}/>} 
                    {[o.target_type, o.target_id ?? o.target_ci_id, o.server_ip, o.port, o.role]
                      .filter((v) => v != null)
                      .join(' · ')}
                  </p>
                  <p>
                    {t('network.status')} · {t('network.value.'+o.resolution,{defaultValue:o.resolution})} · {t('network.value.'+o.status,{defaultValue:o.status})} {o.registration_status}{' '}
                    {o.health && t('network.health') + ' ' + o.health}
                    {o.weight != null && ' · ' + t('network.weight') + ' ' + o.weight}
                  </p>
                  {o.bindings.map((b, index) => (
                    <p key={index}>
                      {t('network.route')} ·{' '}
                      {[
                        b.current === false ? t('network.historical') : undefined,
                        t('network.value.'+b.kind,{defaultValue:b.kind}),
                        b.protocol,
                        b.listener_port,
                        b.listener_id,
                        b.rule_id,
                        b.rule_status,
                        b.listener_status,
                        b.backend_port,
                        b.condition_types?.join(', '),
                        b.weight != null ? t('network.weight') + ' ' + b.weight : undefined,
                      ]
                        .filter((v) => v != null)
                        .join(' · ')}
                    </p>
                  ))}
                  {o.confirmed_at && (
                    <time dateTime={o.confirmed_at}>
                      {t('network.confirmed')} · {date(o.confirmed_at)}
                    </time>
                  )}
                </article>
              ))}
              {result.meta.total_pages > 1 && (
                <div className="flex gap-2">
                  <Button size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>
                    {t('network.prev')}
                  </Button>
                  <Button size="sm" disabled={page >= result.meta.total_pages} onClick={() => setPage(page + 1)}>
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
