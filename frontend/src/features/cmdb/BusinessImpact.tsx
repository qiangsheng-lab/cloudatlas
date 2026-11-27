import { useSearchParams } from 'react-router-dom'
import { Input } from '@cloudflare/kumo/components/input'
import { useQuery } from '@tanstack/react-query'
import { topologyError } from './topologyError'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import PaginationBar from '../../components/PaginationBar'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'
import type { PageMeta } from '../../types'
import type { PathStep } from './perspective'
import { PathEvidence } from './PathEvidence'

interface ImpactRow {
  kind: 'service' | 'deployment'
  id: string
  name: string
  min_hops: number
  deployment_count: number
  service_id: string | null
  service_name: string | null
  team_name: string | null
  application_name: string | null
  product_name: string | null
  witness: { deployment_name: string; owner_name: string | null; owner_state?: string; steps: PathStep[] }
}
interface ImpactResponse {
  data: { summary: { services: number; deployments: number; unmapped_deployments: number }; items: ImpactRow[] }
  meta: PageMeta
}
interface Scope {
  networkMode?: 'forwarding'
  orgId: string
  ciId: string
  direction: string
  hops: string
}
interface Filters {
  group: string
  distance: string
  search: string
  serviceId?: string
}
function useImpact(scope: Scope, filters: Filters, page: number, perPage: number) {
  const params = {
    network_mode: scope.networkMode,
    direction: scope.direction,
    hops: scope.hops,
    group: filters.group,
    distance: filters.distance,
    search: filters.search.trim() || undefined,
    service_id: filters.serviceId,
    page,
    per_page: perPage,
  }
  return useQuery({
    queryKey: ['cmdb-business-impact', scope.orgId, scope.ciId, params],
    queryFn: async ({ signal }) =>
      (await api.get<ImpactResponse>(`/orgs/${scope.orgId}/cis/${scope.ciId}/business-impact`, { params, signal }))
        .data,
  })
}

function ImpactRowDetail({ row, scope }: { row: ImpactRow; scope: Scope }) {
  const { t } = useTranslation()
  const [expanded, setExpanded] = useState(false)
  return (
    <li className="border-t border-edge py-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <strong className="text-sm">{row.name}</strong>
        <span className="text-xs text-secondary">
          {row.min_hops ? t('perspective.hops', { count: row.min_hops }) : t('perspective.direct')}
        </span>
      </div>
      <p className="text-xs text-secondary">
        {[row.team_name, row.product_name, row.application_name, row.service_name].filter(Boolean).join(' / ') ||
          t('business.noCatalog')}
      </p>
      <p className="my-1 text-xs text-secondary">
        {t('business.witnessDeployment', {
          name: row.witness.deployment_name,
          owner: [row.witness.owner_name || t('business.unset'), row.witness.owner_state && t('ownership.'+row.witness.owner_state)].filter(Boolean).join(' · '),
        })}
      </p>
      <details>
        <summary className="cursor-pointer text-sm text-accent">{t('perspective.pathFor', { name: row.name })}</summary>
        <PathEvidence path={row.witness.steps} resourceId={null} />
      </details>
      {row.kind === 'service' && row.deployment_count > 1 && (
        <details onToggle={e => setExpanded(e.currentTarget.open)}>
          <summary className="cursor-pointer text-sm text-accent">
            {t('business.deployDetails', { count: row.deployment_count })}
          </summary>
          {expanded && <DeploymentImpact scope={scope} serviceId={row.id} />}
        </details>
      )}
    </li>
  )
}

function DeploymentImpact({ scope, serviceId }: { scope: Scope; serviceId: string }) {
  const [page, setPage] = useState(1)
  const [size, setSize] = useState(20)
  const q = useImpact(scope, { group: 'deployment', distance: 'all', search: '', serviceId }, page, size)
  return (
    <ReportQueryState query={q}>
      {q.data && (
        <div className="border-l border-edge pl-3">
          <ul>
            {q.data.data.items.map(row => (
              <ImpactRowDetail key={row.id} row={row} scope={scope} />
            ))}
          </ul>
          {q.data.meta.total_pages > 1 && (
            <PaginationBar
              total={q.data.meta.total}
              totalPages={q.data.meta.total_pages}
              perPage={size}
              page={page}
              onPageChange={setPage}
              onPerPageChange={n => {
                setSize(n)
                setPage(1)
              }}
            />
          )}
        </div>
      )}
    </ReportQueryState>
  )
}

export function BusinessImpact({ orgId, ciId }: { orgId: string; ciId: string }) {
  return <ImpactExplorer key={orgId + '/' + ciId} orgId={orgId} ciId={ciId} />
}

function ImpactExplorer({ orgId, ciId }: { orgId: string; ciId: string }) {
  const { t } = useTranslation()
  const [locationParams] = useSearchParams()
  const dir=locationParams.get('direction')||'downstream'
  const depth=locationParams.get('hops')||'2'
  const [direction, setDirection] = useState(['upstream','downstream','both'].includes(dir)?dir:'downstream')
  const [hops, setHops] = useState(['0','1','2','3','4'].includes(depth)?depth:'2')
  const [distance, setDistance] = useState('all')
  const [group, setGroup] = useState('service')
  const [search, setSearch] = useState('')
  const [term, setTerm] = useState('')
  const [page, setPage] = useState(1)
  const [size, setSize] = useState(20)
  useEffect(() => {
    const timer = window.setTimeout(() => {
      setTerm(search)
      setPage(1)
    }, 220)
    return () => window.clearTimeout(timer)
  }, [search])
  const scope: Scope = { orgId, ciId, direction, hops, networkMode: locationParams.get('network_mode') === 'forwarding' ? 'forwarding' : undefined }
  const q = useImpact(scope, { distance, group, search: term }, page, size)
  const summary = q.data?.data.summary
  return (
    <section className="space-y-3" aria-label={t('business.impact')}>
      <h3 className="panel-title">{t('business.impact')}</h3>
      <p className="panel-caption">{t('business.impactHint')}</p>
      <div className="grid grid-cols-2 gap-2">
        <SelectField
          label={t('perspective.direction')}
          value={direction}
          items={['downstream', 'upstream', 'both'].map(value => ({ value, label: t('perspective.' + value) }))}
          onValueChange={v => {
            setDirection(v)
            setPage(1)
          }}
        />
        <SelectField
          label={t('perspective.depth')}
          value={hops}
          items={['0', '1', '2', '3', '4'].map(value => ({
            value,
            label: t('perspective.hops', { count: Number(value) }),
          }))}
          onValueChange={v => {
            setHops(v)
            setPage(1)
          }}
        />
        <SelectField
          label={t('perspective.dimension')}
          value={group}
          items={['service', 'deployment'].map(value => ({ value, label: t('perspective.by.' + value) }))}
          onValueChange={v => {
            setGroup(v)
            setPage(1)
          }}
        />
        <SelectField
          label={t('perspective.distance')}
          value={distance}
          items={['all', 'direct', 'indirect'].map(value => ({
            value,
            label: t(value === 'all' ? 'catalog.all' : 'perspective.' + value + 'CI'),
          }))}
          onValueChange={v => {
            setDistance(v)
            setPage(1)
          }}
        />
      </div>
      <Input type="search" label={t('business.findService')} value={search} onChange={e => setSearch(e.target.value)} />
      <ReportQueryState
        query={q}
        errorMessage={t(topologyError(q.error,'business.missingCI'))}
      >
        {q.data && summary && (
          <>
            <p className="text-sm text-secondary">{t('business.summary', summary)}</p>
            {q.data.data.items.length ? (
              <ul>
                {q.data.data.items.map(row => (
                  <ImpactRowDetail key={row.kind + row.id} row={row} scope={scope} />
                ))}
              </ul>
            ) : (
              <p role="status" className="empty-state">
                {t(summary.deployments ? 'business.noMatches' : 'business.noImpact')}
              </p>
            )}
            {q.data.meta.total_pages > 1 && (
              <PaginationBar
                total={q.data.meta.total}
                totalPages={q.data.meta.total_pages}
                perPage={size}
                page={page}
                onPageChange={setPage}
                onPerPageChange={n => {
                  setSize(n)
                  setPage(1)
                }}
              />
            )}
          </>
        )}
      </ReportQueryState>
    </section>
  )
}
