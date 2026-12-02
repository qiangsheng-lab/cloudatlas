import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import PaginationBar from '../../components/PaginationBar'
import type { PageMeta } from '../../types'
import api from '../../lib/api'
import { EvidenceValue, useReconciliationAccess } from './Reconciliation'

interface Evidence {
  meta: PageMeta
  data: Array<{ source: string; external_id: string; observation: unknown; observed_at: string }>
  fields: Array<{ field: string; source: string; value: unknown }>
  history: Array<{ source: string; external_id: string; observation: unknown; action: string; actor?: string; reason?: string; created_at: string }>
}

export function SourceEvidence({ org, ci }: { org: string; ci: string }) {
  const { t } = useTranslation()
  const canManage = useReconciliationAccess(org)
  const [open, setOpen] = useState(false)
  const [page, setPage] = useState(1)
  const [perPage, setPerPage] = useState(20)
  const query = useQuery({
    queryKey: ['source-evidence', org, ci, page, perPage], enabled: open,
    queryFn: async ({ signal }) => (await api.get<Evidence>(`/orgs/${org}/cis/${ci}/source-evidence`, {
      params: { page, per_page: perPage }, signal,
    })).data,
  })
  const evidence = query.data
  if (!canManage) return null
  return <details onToggle={e => setOpen(e.currentTarget.open)}>
    <summary className="cursor-pointer text-sm font-semibold">{t('reconcile.evidence')}</summary>
    {open && <ReportQueryState query={query}>
      {evidence && <div className="space-y-3 pt-3 text-sm">
        {evidence.data.map(row => <details key={row.source + ':' + row.external_id}>
          <summary className="cursor-pointer break-all">{row.source} · {row.external_id} · {new Date(row.observed_at).toLocaleString()}</summary>
          <EvidenceValue value={row.observation} />
        </details>)}
        {evidence.fields.length > 0 && <div><h4>{t('reconcile.effectiveFields')}</h4><dl>
          {evidence.fields.map(f => <div key={f.field} className="py-1"><dt className="break-all">{f.field} · {f.source}</dt><dd><EvidenceValue value={f.value} /></dd></div>)}
        </dl></div>}
        {evidence.history.length > 0 && <section><h4>{t('reconcile.history')}</h4>
          <ol>{evidence.history.map((h, i) => <li className="my-2 break-all" key={i}>
            {new Date(h.created_at).toLocaleString()} · {h.source} · {h.action} · {h.actor} {h.reason}
            <EvidenceValue value={h.observation} />
          </li>)}</ol>
          {evidence.meta.total > perPage && <PaginationBar page={page} totalPages={evidence.meta.total_pages} total={evidence.meta.total} perPage={perPage}
            onPageChange={setPage} onPerPageChange={size => { setPerPage(size); setPage(1) }} />}
        </section>}
        {!evidence.data.length && !evidence.fields.length && !evidence.history.length && <p>{t('reconcile.noEvidence')}</p>}
      </div>}
    </ReportQueryState>}
  </details>
}
