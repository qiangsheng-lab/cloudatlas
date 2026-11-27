import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { Table } from '@cloudflare/kumo/components/table'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import api from '../../lib/api'
import { listOrgCloudAccounts } from '../workspace/collectionAccounts'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import PaginationBar from '../../components/PaginationBar'
import type { Paginated } from '../../types'
import { OwnershipActions, PolicyEditor, type Policy } from './OwnershipActions'

type Status = 'issue' | 'unknown' | 'exempt' | 'ok'
type Metric = { metric: string; counts: { eligible: number; issue: number; unknown: number; exempt: number } }
type Counts = { metrics: Metric[]; can_edit: boolean; calculated_at: string }
type Row = { id: string; name: string; kind: string; status: Status; reason: string }
export function QualityQueues({ orgId, grouped }: { orgId: string; grouped: boolean }) {
  const { t, i18n } = useTranslation(),
    client = useQueryClient()
  const [metric, setMetric] = useState('ownership'),
    [status, setStatus] = useState<Status>('issue')
  const [page, setPage] = useState(1),
    [size, setSize] = useState(20)
  const [type, setType] = useState(''),
    [account, setAccount] = useState(''),
    [region, setRegion] = useState('')
  const [ids, setIds] = useState<string[]>([])
  function reset() {
    setPage(1)
    setIds([])
  }
  const filterCI = !['no_deployment', 'unmapped'].includes(metric)
  const filters = {
    ci_type_id: (filterCI && type) || undefined,
    cloud_account_id: (filterCI && account) || undefined,
    region: (filterCI && region.trim()) || undefined,
  }
  const base = `/orgs/${orgId}/cmdb`
  const summary = useQuery({
    queryKey: ['governance', orgId, 'summary', filters],
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Counts }>(base + '/quality', { params: filters, signal })).data.data,
  })
  const policies = useQuery({
    queryKey: ['governance', orgId, 'policies'],
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Policy[] }>(base + '/ownership/policies', { signal })).data.data,
  })
  const accounts = useQuery({
    queryKey: ['governance', orgId, 'accounts'],
    queryFn: ({ signal }) => listOrgCloudAccounts<{ id: string; name: string }>(orgId, signal),
  })
  const list = useQuery({
    queryKey: ['governance', orgId, 'rows', metric, status, filters, page, size],
    queryFn: async ({ signal }) =>
      (
        await api.get<Paginated<Row>>(base + '/quality/items', {
          params: { ...filters, metric, status, page, per_page: size },
          signal,
        })
      ).data,
  })
  const editable = Boolean(summary.data?.can_edit && metric === 'ownership')
  function toggle(id: string) {
    setIds((cur) => (cur.includes(id) ? cur.filter((i) => i !== id) : [...cur, id].slice(0, 200)))
  }
  return (
    <section className="panel space-y-4 p-4">
      <h2 className="panel-title">{t('governance.title')}</h2>
      <ReportQueryState query={summary}>
        {summary.data && (
          <>
            <p className="panel-caption">
              {t('governance.live')} · {new Date(summary.data.calculated_at).toLocaleString(i18n.language)}
            </p>
            <div className="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">
              {summary.data.metrics.map((m) => (
                <button
                  key={m.metric}
                  className="rounded border border-edge p-3 text-left aria-pressed:border-accent aria-pressed:bg-accent-soft"
                  aria-pressed={m.metric === metric}
                  onClick={() => {
                    setMetric(m.metric)
                    setStatus('issue')
                    reset()
                  }}
                >
                  <strong>{t('governance.' + m.metric)}</strong>
                  <span className="mt-1 block text-sm text-secondary">
                    {m.metric === 'cardinality'
                      ? t('governance.conflictCount', { count: m.counts.issue })
                      : t('governance.qualityCount', {
                          issue: m.counts.issue,
                          eligible: m.counts.eligible || t('governance.notApplicable'),
                          unknown: m.counts.unknown,
                          exempt: m.counts.exempt,
                        })}
                  </span>
                </button>
              ))}
            </div>
          </>
        )}
      </ReportQueryState>
      <div className="flex flex-wrap items-end gap-3">
        <SelectField
          label={t('governance.status')}
          value={status}
          onValueChange={(v) => {
            setStatus(v as Status)
            reset()
          }}
          items={(metric === 'cardinality' ? ['issue'] : ['issue', 'ok', 'unknown', 'exempt']).map((value) => ({
            value,
            label: t('governance.' + value),
          }))}
        />
        {filterCI && (
          <>
            <SelectField
              label={t('governance.model')}
              value={type}
              onValueChange={(v) => {
                setType(v)
                reset()
              }}
              items={[
                { value: '', label: t('catalog.all') },
                ...(policies.data ?? []).map((p) => ({ value: p.ci_type_id, label: p.name })),
              ]}
            />
            <SelectField
              label={t('governance.account')}
              value={account}
              onValueChange={(v) => {
                setAccount(v)
                reset()
              }}
              items={[
                { value: '', label: t('catalog.all') },
                ...(accounts.data ?? []).map((a) => ({ value: a.id, label: a.name })),
              ]}
            />
            <Input
              label={t('governance.region')}
              value={region}
              onChange={(e) => {
                setRegion(e.target.value)
                reset()
              }}
            />
          </>
        )}
      </div>
      {(policies.isError || accounts.isError) && (
        <p role="alert">
          {t('governance.failed')}{' '}
          <Button
            size="sm"
            onClick={() => {
              void policies.refetch()
              void accounts.refetch()
            }}
          >
            {t('dashboard.retry')}
          </Button>
        </p>
      )}
      <ReportQueryState query={list}>
        {list.data && (
          <>
            <div className="table-scroll" tabIndex={0} role="region" aria-label={t('governance.' + metric)}>
              <Table>
                <Table.Header>
                  <Table.Row>
                    {editable && (
                      <Table.Head>
                        <input
                          type="checkbox"
                          aria-label={t('governance.selectPage')}
                          checked={list.data.data.length > 0 && list.data.data.every((r) => ids.includes(r.id))}
                          onChange={(e) => setIds(e.target.checked ? list.data!.data.map((r) => r.id) : [])}
                        />
                      </Table.Head>
                    )}
                    <Table.Head>{t('catalog.name')}</Table.Head>
                    <Table.Head>{t('governance.reason')}</Table.Head>
                  </Table.Row>
                </Table.Header>
                <Table.Body>
                  {list.data.data.map((r) => (
                    <Table.Row key={r.id}>
                      {editable && (
                        <Table.Cell>
                          <input
                            type="checkbox"
                            aria-label={r.name}
                            checked={ids.includes(r.id)}
                            onChange={() => toggle(r.id)}
                          />
                        </Table.Cell>
                      )}
                      <Table.Cell>
                        {['conflict', 'observation'].includes(r.kind) ? (
                          r.name
                        ) : (
                          <Link
                            className="text-link"
                            to={
                              r.kind === 'ci'
                                ? '/ci-topology?view=graph&ci=' + r.id
                                : r.kind === 'service'
                                  ? '/services?service=' + r.id
                                  : '/services?view=catalog&deployment=' + r.id + '#unmapped-deployments'
                            }
                          >
                            {r.name}
                          </Link>
                        )}
                      </Table.Cell>
                      <Table.Cell>
                        {t('governance.' + (r.status === 'ok' ? 'ok' : r.reason), { defaultValue: r.reason })}
                      </Table.Cell>
                    </Table.Row>
                  ))}
                </Table.Body>
              </Table>
            </div>
            {!list.data.data.length && <p role="status">{t('governance.noRows')}</p>}
            <PaginationBar
              total={list.data.meta.total}
              page={page}
              perPage={size}
              totalPages={list.data.meta.total_pages}
              onPageChange={(n) => {
                setPage(n)
                setIds([])
              }}
              onPerPageChange={(n) => {
                setSize(n)
                reset()
              }}
            />
          </>
        )}
      </ReportQueryState>
      {editable && ids.length > 0 && (
        <OwnershipActions
          orgId={orgId}
          grouped={grouped}
          ids={ids}
          onApplied={() => {
            for (const cache of [
              'governance',
              'scope-activity',
              'scope-costs',
              'cmdb-dependencies',
              'cmdb-business-impact',
              'cmdb-relationship-overview',
              'cmdb-overview-pairs',
              'workspace-catalog',
              'service-cis',
              'service-costs',
              'cmdb-perspective-subjects',
            ]) {
              void client.invalidateQueries({ queryKey: [cache, orgId] })
            }
          }}
        />
      )}
      {summary.data?.can_edit && policies.data && <PolicyEditor orgId={orgId} policies={policies.data} />}
    </section>
  )
}
