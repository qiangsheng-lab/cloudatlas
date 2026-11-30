import { Button } from '@cloudflare/kumo/components/button'
import { InputArea } from '@cloudflare/kumo/components/input'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { isAxiosError } from 'axios'
import PaginationBar from '../../components/PaginationBar'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { SelectField } from '../../components/shared/SelectField'
import api, { paginatedGet } from '../../lib/api'
import { usePagination } from '../../lib/hooks/usePagination'

export function useReconciliationAccess(org: string) {
  const query = useQuery({
    queryKey: ['cmdb-reconciliation-access', org],
    queryFn: async ({ signal }) => (await api.get(`/orgs/${org}/cmdb/reconciliation`, {
      params: { per_page: 1 }, signal,
    })).data,
    retry: false,
    staleTime: 15_000,
  })
  return query.isSuccess
}

export interface NamedSource { id: string; name: string; ci_type_id?: string | null }
export function sourceLabel(source: string, connections: NamedSource[]) {
  return connections.find(c => source === 'external:' + c.id)?.name ?? source
}

interface Review {
  id: string
  name: string
  source: string
  external_id: string
  reason: string | null
  observation: unknown
  version: number
  status: string
  candidates: Array<{ id: string; name: string; cloud_account_id?: string; cloud_resource_id?: string }>
  decision?: string
  chosen_ci_id?: string
  decision_reason?: string
  decided_by?: string
  decided_at?: string
  decision_history?: Array<{
    action: string; ci_id: string | null; reason: string; actor: string; created_at: string
    review?: { reason?: string; candidates?: string[] }
  }>
}

export function EvidenceValue({ value }: { value: unknown }) {
  return <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-all rounded bg-subtle p-2 text-xs">{JSON.stringify(value, null, 2)}</pre>
}

function ReviewItem({ org, item, connections, onDecision, reload }: {
  org: string; item: Review; connections: NamedSource[]; onDecision: () => Promise<void>; reload: () => void
}) {
  const { t } = useTranslation()
  const [action, setAction] = useState('')
  const [target, setTarget] = useState('')
  const [reason, setReason] = useState('')
  const decision = useMutation({
    mutationFn: () => api.post(`/orgs/${org}/cmdb/reconciliation/${item.id}/decision`, {
      version: item.version, action, ci_id: action === 'link' ? target : undefined, reason: reason.trim(),
    }),
    onSuccess: onDecision,
  })
  const ciLink = (ci: string) => `/cmdb?org=${org}&ci=${ci}`
  const pending = item.status === 'pending'
  return <details className="border-b border-edge py-3">
    <summary className="cursor-pointer text-sm font-medium">
      {item.name} · {sourceLabel(item.source, connections)} · {item.external_id}
    </summary>
    <div className="mt-3 space-y-3 text-sm">
      {item.reason && <p>{t('reconcile.reason.' + item.reason, { defaultValue: item.reason })}</p>}
      <details><summary className="cursor-pointer">{t('reconcile.observation')}</summary><EvidenceValue value={item.observation} /></details>
      {item.candidates.length > 0 && <ul className="list-disc pl-5">
        {item.candidates.map(c => <li key={c.id}><Link to={ciLink(c.id)} className="text-link">{c.name}</Link>
          <span className="ml-2 break-all text-xs text-secondary">{[c.cloud_account_id, c.cloud_resource_id, c.id].filter(Boolean).join(' · ')}</span></li>)}
      </ul>}
      {pending ? <form className="space-y-3" onSubmit={e => { e.preventDefault(); decision.mutate() }}>
        <SelectField label={t('reconcile.decision')} value={action} onValueChange={setAction}
          items={[{ value: '', label: t('reconcile.select') },
            ...(item.candidates.length ? [{ value: 'link', label: t('reconcile.link') }] : []),
            { value: 'create', label: t('reconcile.create') }, { value: 'ignore', label: t('reconcile.ignore') }]} />
        {action === 'link' && <SelectField label={t('reconcile.target')} value={target} onValueChange={setTarget}
          items={[{ value: '', label: t('reconcile.select') }, ...item.candidates.map(c => ({
            value: c.id, label: [c.name, c.cloud_resource_id, c.cloud_account_id, c.id].filter(Boolean).join(' · '),
          }))]} />}
        <InputArea label={t('reconcile.rationale')} value={reason} onChange={e => setReason(e.target.value)} required />
        <Button type="submit" disabled={decision.isPending || !reason.trim() || !action || (action === 'link' && !target)}>
          {t('reconcile.record')}
        </Button>
        {decision.isError && <p role="alert" className="text-danger">
          {isAxiosError(decision.error) && decision.error.response?.status === 409
            ? t('reconcile.conflict') : t('reconcile.saveFailed')}
          {' '}<Button type="button" size="sm" onClick={reload}>{t('reconcile.refresh')}</Button>
        </p>}
      </form> : <div className="space-y-1">
        <p>{t('reconcile.decision')} · {t('reconcile.' + item.decision, { defaultValue: item.decision ?? '' })}</p>
        {item.chosen_ci_id && <Link className="text-link" to={ciLink(item.chosen_ci_id)}>{item.chosen_ci_id}</Link>}
        <p>{item.decision_reason}</p>
        <p className="break-all text-xs text-secondary">{[item.decided_by, item.decided_at && new Date(item.decided_at).toLocaleString()].filter(Boolean).join(' · ')}</p>
      </div>}
      {!!item.decision_history?.length && <details>
        <summary className="cursor-pointer">{t('reconcile.decisionEvidence')}</summary>
        <ol className="space-y-2 pt-2">
          {item.decision_history.map((entry, index) => <li key={index} className="break-all text-xs">
            <p>{new Date(entry.created_at).toLocaleString()} · {t('reconcile.' + entry.action)} · {entry.actor}</p>
            <p>{entry.reason}</p>
            {entry.ci_id && <Link to={ciLink(entry.ci_id)} className="text-link">{entry.ci_id}</Link>}
            {!!entry.review?.candidates?.length && <p>{t('reconcile.originalCandidates')} · {entry.review.candidates.join(', ')}</p>}
          </li>)}
        </ol>
      </details>}
    </div>
  </details>
}

export function Reconciliation({ org, connections }: { org: string; connections: NamedSource[] }) {
  const { t } = useTranslation()
  const [status, setStatus] = useState('pending')
  const client = useQueryClient()
  const list = usePagination<Review>(['cmdb-reconciliation', org, status],
    (page, per_page) => paginatedGet(`/orgs/${org}/cmdb/reconciliation`, { page, per_page, status }),
    { defaultPerPage: 20 })
  async function refresh() {
    if (list.rows.length === 1 && list.page > 1 && status === 'pending') list.setPage(list.page - 1)
    await Promise.all(['cmdb-reconciliation', 'source-evidence', 'ci-detail', 'cmdb', 'cis'].map(key =>
      client.invalidateQueries({ queryKey: [key, org] })))
  }
  return <section id="reconciliation" className="panel my-4 space-y-3 p-4">
    <div className="flex items-center justify-between gap-2">
      <h2 className="panel-title">{t('reconcile.title')}</h2>
      <Button size="sm" disabled={list.query.isFetching} onClick={() => void list.query.refetch()}>{t('reconcile.refresh')}</Button>
    </div>
    <SelectField label={t('common.status')} value={status} onValueChange={setStatus}
      items={['pending', 'resolved'].map(value => ({ value, label: t('reconcile.' + value) }))} />
    <ReportQueryState query={list.query}>
      <div aria-busy={list.query.isFetching}>
        {list.rows.length === 0 && <p className="text-sm text-secondary">{t('reconcile.empty')}</p>}
        {list.rows.map(item => <ReviewItem key={item.id + ':' + item.version} org={org} item={item} connections={connections} onDecision={refresh} reload={() => void list.query.refetch()} />)}
      </div>
      {list.total > 0 && <PaginationBar page={list.page} perPage={list.perPage} total={list.total} totalPages={list.totalPages}
        onPageChange={list.setPage} onPerPageChange={list.setPerPage} />}
    </ReportQueryState>
  </section>
}
