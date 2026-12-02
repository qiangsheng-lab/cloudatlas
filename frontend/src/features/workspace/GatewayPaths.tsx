import { Fragment, useId, useState } from 'react'
import { Button } from '@cloudflare/kumo/components/button'
import { useQuery } from '@tanstack/react-query'
import { ArrowRight } from 'lucide-react'
import { Link } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'
import './gatewayPaths.css'

interface GatewayEndpoint {
  deployment_id: string
  name: string
  region: string
  ingress: { id: string; name: string }
}

interface GatewayPath {
  id: string
  environment: number | null
  source: GatewayEndpoint
  target: GatewayEndpoint
  evidence: string
}

const segments = ['entry', 'forwarding', 'destination'] as const
type Segment = typeof segments[number]

function regionName(region: string, language: string, hongKong: string) {
  if (region === 'cn-hongkong') return hongKong
  const country = region.split('-')[0].toUpperCase()
  if (!/^[A-Z]{2}$/.test(country)) return region
  return new Intl.DisplayNames(language, { type: 'region', fallback: 'none' }).of(country) || region
}

function GatewayPathCard({ path }: { path: GatewayPath }) {
  const { t, i18n } = useTranslation()
  const detailsId = useId()
  const [selected, select] = useState<Segment>('forwarding')
  const hongKong = t('gatewayPath.hongKong')
  const sourceRegion = regionName(path.source.region, i18n.language, hongKong)
  const targetRegion = regionName(path.target.region, i18n.language, hongKong)
  const nodes = [
    t('gatewayPath.sourceService', { region: sourceRegion }),
    t('gatewayPath.gateway', { region: sourceRegion }),
    t('gatewayPath.gateway', { region: targetRegion }),
    t('gatewayPath.targetService', { region: targetRegion }),
  ]
  const source = { endpoint: path.source, region: sourceRegion }
  const target = { endpoint: path.target, region: targetRegion }
  const entries = selected === 'forwarding' ? [source, target] : [selected === 'entry' ? source : target]
  const segmentIndex = segments.indexOf(selected)
  return (
    <div className="gateway-path rounded-lg border border-edge p-3">
      {path.environment != null && <p className="mb-2 text-xs text-muted">{t('ws.env.' + path.environment)}</p>}
      <ol className="gateway-path-track" role="list" aria-label={t('gatewayPath.title')}>
        {nodes.map((node, index) => {
          const segment = segments[index]
          return (
            <Fragment key={index}>
              <li className="gateway-path-node rounded-md border border-edge bg-surface p-2 text-sm font-medium">
                {node}
              </li>
              {segment && (
                <li className="gateway-path-edge">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="gateway-path-edge-button"
                    aria-pressed={selected === segment}
                    aria-controls={detailsId}
                    onClick={() => select(segment)}
                  >
                    <ArrowRight className="gateway-path-arrow shrink-0" aria-hidden="true" size={16} />
                    {t('gatewayPath.' + segment)}
                  </Button>
                </li>
              )}
            </Fragment>
          )
        })}
      </ol>
      <div id={detailsId} aria-live="polite" aria-atomic="true" className="mt-3 space-y-2 rounded-md bg-subtle p-3 text-sm">
        <h4 className="font-semibold">{t('gatewayPath.' + selected)}</h4>
        <p className="text-xs text-muted">{nodes[segmentIndex]} → {nodes[segmentIndex + 1]}</p>
        <dl className="space-y-2">
          {entries.map(({ endpoint, region }) => (
            <div key={endpoint.ingress.id} className="break-words">
              <dt className="text-xs text-muted">
                {t('gatewayPath.innerIngress', { region })}
              </dt>
              <dd>
                <Link className="text-link" to={'/cmdb?ci_id=' + encodeURIComponent(endpoint.ingress.id)}>{endpoint.ingress.name}</Link>
                <span className="block text-muted">{endpoint.name}</span>
              </dd>
            </div>
          ))}
          <div>
            <dt className="text-xs text-muted">{t('gatewayPath.evidence')}</dt>
            <dd className="break-words">
              {selected === 'forwarding' ? path.evidence : t('gatewayPath.' + selected + 'Evidence')}
            </dd>
          </div>
        </dl>
      </div>
    </div>
  )
}

export function GatewayPaths({ workspaceId, serviceId, environment, visibilityRevision }: {
  workspaceId: string
  serviceId: string
  environment: string
  visibilityRevision?: string
}) {
  const { t } = useTranslation()
  const query = useQuery({
    queryKey: ['ws-gateway-paths', workspaceId, serviceId, visibilityRevision],
    queryFn: async ({ signal }) => (
      await api.get<{ data: GatewayPath[] }>(`/workspaces/${workspaceId}/topology/services/${serviceId}/gateway-paths`, { signal })
    ).data.data,
  })
  const paths = query.data?.filter(path => !environment || String(path.environment ?? 0) === environment) ?? []
  if (!paths.length && !query.isError) return null
  return (
    <section className="space-y-2">
      <h3 className="panel-title">{t('gatewayPath.title')}</h3>
      <ReportQueryState query={query} errorMessage={t('gatewayPath.loadFailed')}>
        {paths.map(path => <GatewayPathCard key={path.id} path={path} />)}
      </ReportQueryState>
    </section>
  )
}
