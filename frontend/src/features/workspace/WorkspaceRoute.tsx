import { FinancialWorkspaceContext } from './financialAccounts'
import { lazy, useMemo, type ReactNode } from 'react'
import { Link, useLocation, useSearchParams } from 'react-router-dom'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { ResourceScopeNotice } from '../cmdb/ResourceScopeNotice'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { routeForPath, type ProductRoute } from '../../app/routeCatalog'
import api from '../../lib/api'
import { useOrgStore, workspaceKey } from '../../store/orgStore'
import { useWorkspaceRevision, type Workspace } from './directory'

const WorkspaceConsole = lazy(() => import('./WorkspaceConsole'))
interface Source {
  id: string
  name: string
  accounts: string[]
}

function Operation({ workspace, headingKey, children }: { workspace: Workspace; headingKey?: string; children: ReactNode }) {
  const { t } = useTranslation()
  const { organizations, currentOrg } = useOrgStore()
  const members = organizations.filter((o) => workspaceKey(o) === workspace.id)
  const [params, setParams] = useSearchParams()
  const requested = params.get('org')
  const targets = useQuery({
    queryKey: ['ws-management-sources', workspace.id],
    enabled: members.length > 1,
    queryFn: async ({ signal }) =>
      (await api.get<{ data: Source[] }>('/workspaces/' + workspace.id + '/management-scopes', { signal })).data
        .data,
  })
  const heading = headingKey && (!currentOrg || targets.isError) && (
    <header className="page-header"><h1 className="page-title">{t(headingKey)}</h1></header>
  )
  if (requested && !members.some((o) => o.id === requested))
    return (
      <p role="alert" className="panel p-4">
        {t('ws.targetDenied')}
      </p>
    )
  if (!members.length)
    return (
      <div className="space-y-4">
        {heading}
        <div className="empty-state">
          {t('ws.noOperation')}{' '}
          <Link to="/services" className="text-link">
            {t('ws.businessTopology')}
          </Link>
        </div>
      </div>
    )
  if (members.length === 1) return <>{children}</>
  return (
    <div className="space-y-4">
      {heading}
      <ReportQueryState query={targets}>
        <div className="max-w-lg">
          <SelectField
            label={t('ws.operationTarget')}
            value={currentOrg?.id || ''}
            items={[
              { value: '', label: t('ws.choose') },
              ...(targets.data || []).map((o) => ({
                value: o.id,
                label: o.accounts.length ? o.accounts.join(' / ') + ' · ' + o.name : o.name,
              })),
            ]}
            onValueChange={(id) =>
              setParams((previous) => {
                const p = new URLSearchParams(previous)
                p.set('org', id)
                return p
              })
            }
          />
        </div>
      </ReportQueryState>
      {currentOrg && !targets.isError && children}
    </div>
  )
}

export default function WorkspaceRoute({
  view,
  children,
}: {
  view?: ProductRoute['workspaceView']
  children: ReactNode
}) {
  const { workspaceId, directories, organizations, membershipsReady } = useOrgStore()
  const [params] = useSearchParams()
  const { pathname } = useLocation()
  const workspace =
    directories.find((w) => w.id === workspaceId) ||
    organizations.find((o) => o.workspace?.id === workspaceId)?.workspace
  const localTarget = organizations.some(
    (o) => workspaceKey(o) === workspaceId && (!params.get('org') || o.id === params.get('org')),
  )
  const native =
    view && view !== 'ci-topology' &&
    !(
      (view === 'business' &&
        localTarget &&
        (params.has('service') || ['catalog', 'topology'].includes(params.get('view') || ''))) ||
      ((view === 'resources' || view === 'recommendations') && params.has('org')) ||
      (view === 'inventory' && localTarget && params.has('org') && params.has('ci')) ||
      (view === 'relationships' &&
        (params.has('org') ||
          params.has('root') ||
          params.has('ci') ||
          params.has('type') ||
          params.get('view') === 'tree' ||
          params.get('layer') === 'model'))
    )
  // Accounts and services own their visibility subscriptions.
  const visibility = useWorkspaceRevision(
    native && view !== 'accounts' && view !== 'business' && view !== 'billing' ? workspace?.id : undefined,
  )
  const revision = visibility.data?.revision
  const financialWorkspace = useMemo(() => workspace && { ...workspace, visibilityRevision: revision }, [workspace, revision])
  const linkedOrg=organizations.find(o=>o.id===params.get('org'))
  if (!membershipsReady) return <div role="status" className="skeleton h-28" />
  if(linkedOrg && workspaceKey(linkedOrg)!==workspaceId)return <ResourceScopeNotice requested={linkedOrg.id}/>
  if (!workspace && !organizations.length && view) return <NoWorkspace/>
  if (!workspace) return <>{children}</>
  if (!native)
    return (
      <Operation
        key={workspace.id + (routeForPath(pathname)?.screenPath ?? pathname)}
        workspace={workspace}
        headingKey={view === 'ci-topology' ? 'nav.ciTopology' : undefined}
      >
        {children}
      </Operation>
    )
  if (view === 'expenses' || view === 'cost-map' || view === 'storage' || view === 'data-flow' || view === 'resources' || view === 'recommendations' || view === 'rightsizing') return (
    <ReportQueryState query={visibility}><FinancialWorkspaceContext.Provider key={workspace.id + visibility.data?.revision} value={financialWorkspace ?? null}>{children}</FinancialWorkspaceContext.Provider></ReportQueryState>
  )
  if (view === 'accounts' || view === 'business' || view === 'billing') return <>{children}</>
  return (
    <ReportQueryState query={visibility}>
      <WorkspaceConsole key={workspace.id + visibility.data?.revision} workspace={workspace} view={view!} />
    </ReportQueryState>
  )
}

function NoWorkspace(){const {t}=useTranslation();return <p className="empty-state">{t('ws.noWorkspace')}</p>}
