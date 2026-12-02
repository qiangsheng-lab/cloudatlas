import { Table } from '@cloudflare/kumo/components/table'
import { Button } from '@cloudflare/kumo/components/button'
import { UpdatingResults } from '../../components/shared/UpdatingResults'
import { usePagination } from '../../lib/hooks/usePagination'
import { useTranslation } from 'react-i18next'
import api from '../../lib/api'
import { bucketBillAmount } from '../../lib/objectStorage'
import type { Bill, Envelope, Period } from './types'
import { failure } from './types'
import type { PageMeta } from '../../types'

export function Pager({ meta, busy = false, change }: { meta: PageMeta; busy?: boolean; change: (n: number) => void }) {
  const { t } = useTranslation()
  if (meta.total_pages <= 1) return null
  return (
    <div className="storage-pager">
      <Button disabled={meta.page <= 1} aria-disabled={busy || undefined} onClick={() => {
        if (!busy) change(meta.page - 1)
      }}>
        {t('storage.previous')}
      </Button>
      <span>
        {meta.page} / {meta.total_pages}
      </span>
      <Button
        disabled={meta.page >= meta.total_pages}
        aria-disabled={busy || undefined}
        onClick={() => {
          if (!busy) change(meta.page + 1)
        }}
      >
        {t('storage.next')}
      </Button>
    </div>
  )
}
export function Bills({
  scopeId,
  workspace,
  visibilityRevision,
  currency,
  period,
  bucket,
  account,
  allocation,
}: {
  scopeId: string
  workspace?: boolean
  visibilityRevision?: string
  currency?: string
  period: Period
  bucket?: string
  account?: string
  allocation?: string
}) {
  const { t } = useTranslation()
  const scope = [workspace ? 'ws-storage-bills' : 'storage-bills', scopeId, visibilityRevision,
    currency, period.start_date, period.end_date, bucket, account, allocation]
  const { query: result, setPage } = usePagination<Bill>(
    scope,
    async (page, perPage, signal) =>
      (
        await api.get<Envelope<Bill[]>>(`/${workspace ? 'workspaces' : 'orgs'}/${scopeId}/object-storage/bills`, {
          params: {
            ...period,
            currency: workspace ? currency : undefined,
            bucket_id: bucket,
            account_id: account || undefined,
            allocation,
            page,
            per_page: perPage,
          },
          signal,
        })
      ).data,
    { defaultPerPage: 10, retainWithin: scope },
  )
  if (result.isPending) return <p role="status">{t('common.loading')}</p>
  if (result.isError) return <p role="alert">{failure(result.error, t('storage.failed'))}</p>
  return (
    <section>
      <h4>{t('storage.billEvidence')}</h4>
      <UpdatingResults updating={result.isPlaceholderData}>
        {result.data.data.length === 0 ? (
          <p className="storage-muted">{t('storage.noBilling')}</p>
        ) : (
          <div
            className="storage-table-wrap"
            role="region"
            tabIndex={0}
            aria-label={t('storage.billEvidence')}
          >
            <Table>
              <Table.Header variant="compact">
                <Table.Row>
                  {['day', 'source', 'category', 'amount', 'allocation'].map((k) => (
                    <th scope="col" key={k}>
                      {t('storage.' + k)}
                    </th>
                  ))}
                </Table.Row>
              </Table.Header>
              <Table.Body>
                {result.data.data.map((b) => (
                  <Table.Row key={b.expense_id + ':' + b.seq}>
                    <Table.Cell>{b.date}</Table.Cell>
                    <Table.Cell>
                      <strong>{b.account_name}</strong>
                      {b.billed_bucket_name && (
                        <small>{t('storage.splitBucket', { name: b.billed_bucket_name })}</small>
                      )}
                      <small>{b.cloud_resource_id}</small>
                      <details>
                        <summary aria-label={[t('storage.trace'), b.billed_bucket_name || b.cloud_resource_id, b.date, b.item].filter(Boolean).join(' · ')}>
                          {t('storage.trace')}
                        </summary>
                        {b.bill_source === 'ListSplitSummary' && <small>{t('storage.splitSource')}</small>}
                        <small>
                          {t('storage.ledgerId')} · {b.expense_id}
                        </small>
                        {b.raw_id && (
                          <small>
                            {t('storage.rawId')} · {b.raw_id}
                          </small>
                        )}
                        {b.imported_at && (
                          <small>
                            {t('storage.importedAt')} · {new Date(b.imported_at).toLocaleString()}
                          </small>
                        )}
                        {b.service && (
                          <small>
                            {t('storage.sourceProduct')} · {b.service}
                          </small>
                        )}
                        {b.item && <small>{b.item}</small>}
                        {b.original_cost !== null && (
                          <small>
                            {t('storage.original')} · {b.original_cost} {b.original_currency}
                          </small>
                        )}
                      </details>
                    </Table.Cell>
                    <Table.Cell>{t('storage.category.' + b.category)}</Table.Cell>
                    <Table.Cell>{bucketBillAmount(b.cost, b.currency)}</Table.Cell>
                    <Table.Cell>{t('storage.alloc.' + b.allocation)}</Table.Cell>
                  </Table.Row>
                ))}
              </Table.Body>
            </Table>
          </div>
        )}
      </UpdatingResults>
      <Pager meta={result.data.meta} busy={result.isPlaceholderData} change={setPage} />
    </section>
  )
}
