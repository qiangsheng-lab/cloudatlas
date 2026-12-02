import { useDirectoryWorkspace, useWorkspaceRevision, type Workspace } from '../features/workspace/directory'
import { ConnectionMaintenance } from '../features/workspace/ConnectionMaintenance'
import { supportsBilling } from '../features/workspace/collectionAccounts'
import { ReadGrants } from '../features/workspace/ReadGrants'
import { DiscoveryProfile } from '../features/workspace/DiscoveryProfile'
import { ReportQueryState } from '../components/shared/ReportQueryState'
import { AccountNetworkCoverage } from '../features/cmdb/AccountNetworkCoverage'
import { Badge } from '@cloudflare/kumo/components/badge'
import { Table } from '@cloudflare/kumo/components/table'
import { Input } from '@cloudflare/kumo/components/input'
import { Button } from '@cloudflare/kumo/components/button'
import { SelectField } from '../components/shared/SelectField'
import { useState, type FormEvent, type ReactElement } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import api, { listJobs, listWorkspaceJobs } from '../lib/api'
import DiscoveryJobResult from '../components/DiscoveryJobResult'
import { useOrgStore } from '../store/orgStore'
import { useActiveJobs, useJob } from '../lib/hooks/useJobs'
import { Modal } from '../components/shared/Modal'
import { ProviderBadge } from '../components/shared/ProviderBadge'
import { CLOUD_PROVIDERS, providerKey, providerLabel } from '../lib/providers'
import type { CloudAccount } from '../types'

interface NewAccountForm {
  name: string
  provider: string
  external_id: string
  credentials: Record<string, string>
  config: Record<string, string>
}

interface ConnectionResult {
  success?: boolean
  message?: string
  region_count?: number | null
}

function ConnectionMessage({ provider, result }: { provider: string; result?: ConnectionResult }) {
  const { t } = useTranslation()
  if (result?.success) {
    const key = providerKey(provider)
    if (result.message === 'Connection successful (mock)') return t('cloudAccounts.testMock')
    if ((key === 'aws' || key === 'alibaba') && result.region_count != null) {
      return t('cloudAccounts.testRegions', { provider: providerLabel(provider, t), count: result.region_count })
    }
    if (key === 'gcp' && result.message === 'GCP project reachable') return t('cloudAccounts.testProject', { provider: providerLabel(provider, t) })
    if (key === 'azure' && result.message === 'Azure subscription reachable') return t('cloudAccounts.testSubscription', { provider: providerLabel(provider, t) })
  }
  if (result?.message) return result.message
  if (result?.success === false) return t('cloudAccounts.testFailed')
  return t(result?.success ? 'cloudAccounts.testSucceeded' : 'cloudAccounts.testCompleted')
}

// Per-provider credential fields, keyed by the backend `credentials` JSON key.
// `required: false` fields are optional (tokens). Labels are i18n keys.
const CREDENTIAL_FIELDS: Record<string, { key: string; label: string; secret?: boolean; required?: boolean }[]> = {
  aws: [
    { key: 'access_key_id', label: 'cloudAccounts.credAwsAccessKey' },
    { key: 'secret_access_key', label: 'cloudAccounts.credAwsSecret', secret: true },
    { key: 'session_token', label: 'cloudAccounts.credAwsToken', secret: true, required: false },
  ],
  alibaba: [
    { key: 'access_key_id', label: 'cloudAccounts.credAliyunAccessKey' },
    { key: 'access_key_secret', label: 'cloudAccounts.credAliyunSecret', secret: true },
    { key: 'security_token', label: 'cloudAccounts.credAliyunToken', secret: true, required: false },
  ],
  azure: [
    { key: 'client_id', label: 'cloudAccounts.credAzureClientId' },
    { key: 'client_secret', label: 'cloudAccounts.credAzureClientSecret', secret: true },
    { key: 'tenant_id', label: 'cloudAccounts.credAzureTenantId' },
    { key: 'subscription_id', label: 'cloudAccounts.credAzureSubscriptionId' },
  ],
  gcp: [
    { key: 'access_token', label: 'cloudAccounts.credGcpAccessToken', secret: true },
    { key: 'project_id', label: 'cloudAccounts.credGcpProjectId' },
  ],
  kubernetes: [
    { key: 'server', label: 'cloudAccounts.credK8sServer' },
    { key: 'token', label: 'cloudAccounts.credK8sToken', secret: true },
  ],
}

// Optional per-provider `config` fields shown next to the credential fields.
// `type: 'number'` values are sent as JSON numbers (e.g. k8s cost rates).
// `regions` is sent as an array split on commas.
const CONFIG_FIELDS: Record<string, { key: string; label: string; placeholder?: string; placeholderKey?: string; type?: string }[]> = {
  alibaba: [
    { key: 'region_id', label: 'cloudAccounts.cfgAliyunRegionId', placeholder: 'cn-hangzhou' },
    { key: 'regions', label: 'cloudAccounts.cfgAliyunRegions', placeholder: 'cn-hangzhou,cn-hongkong' },
    { key: 'lb_backend_discovery', label: 'network.pilot', type: 'checkbox' },
    { key: 'extended_inventory', label: 'cloudAccounts.cfgAliyunExtendedInventory', type: 'checkbox' },
  ],
  kubernetes: [
    { key: 'namespace', label: 'cloudAccounts.cfgK8sNamespace', placeholderKey: 'cloudAccounts.cfgK8sAllNamespaces' },
    { key: 'cluster_name', label: 'cloudAccounts.cfgK8sClusterName', placeholderKey: 'cloudAccounts.cfgK8sClusterExample' },
    { key: 'cpu_hourly_cost', label: 'cloudAccounts.cfgK8sCpuCost', placeholder: '0.04', type: 'number' },
    { key: 'memory_hourly_cost', label: 'cloudAccounts.cfgK8sMemCost', placeholder: '0.005', type: 'number' },
  ],
}

// Turn a stored account `config` object back into editable string fields
// (arrays like `regions` become CSV for the input).
function prefillConfig(cfg: Record<string, unknown>): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [k, v] of Object.entries(cfg)) {
    if (k === 'extended_inventory' || k === 'lb_backend_discovery') out[k] = v === true ? 'true' : 'false'
    else if (Array.isArray(v)) out[k] = v.join(', ')
    else if (typeof v === 'string' || typeof v === 'number') out[k] = String(v)
  }
  return out
}

// PUT replaces the provider config. Preserve fields not changed in this form.
function changedAccountConfig(provider: string, values: Record<string, string>, previous: Record<string, unknown> = {}) {
  const initial = prefillConfig(previous)
  let next: Record<string, unknown> | undefined
  for (const field of CONFIG_FIELDS[provider] ?? []) {
    const value = values[field.key]?.trim() ?? ''
    if (value === (initial[field.key] ?? '')) continue
    next ??= { ...previous }
    if (!value) delete next[field.key]
    else if (field.type === 'checkbox') next[field.key] = value === 'true'
    else if (field.type === 'number') next[field.key] = Number(value)
    else if (field.key === 'regions') next[field.key] = value.split(',').map(region => region.trim()).filter(Boolean)
    else next[field.key] = value
  }
  return next
}

function AccountConfigFields({ provider, prefix, values, onChange }: {
  provider: string
  prefix: string
  values: Record<string, string>
  onChange: (values: Record<string, string>) => void
}) {
  const { t } = useTranslation()
  return (CONFIG_FIELDS[provider] ?? []).map(field => field.type === 'checkbox' ? (
    <label key={field.key} className="flex items-start gap-2 text-sm text-secondary sm:col-span-full">
      <input type="checkbox" className="mt-0.5 size-4 shrink-0" name={field.key} checked={values[field.key] === 'true'}
        onChange={e => onChange({ ...values, [field.key]: String(e.target.checked) })} />
      {t(field.label)}
    </label>
  ) : (
    <Input key={field.key} label={t(field.label)} id={prefix + field.key}
      type={field.type ?? 'text'} value={values[field.key] ?? ''}
      placeholder={field.placeholderKey ? t(field.placeholderKey) : field.placeholder}
      onChange={e => onChange({ ...values, [field.key]: e.target.value })} className="w-full" />
  ))
}

function LastDiscoveryStatus({ account, orgId, workspace=false }: { account: CloudAccount; orgId: string;workspace?:boolean }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const status = account.last_sync_status
  const hasIssues = status === 'partial' || status === 'failed'
  const detail = useQuery({
    queryKey: workspace ? ['ws-jobs',orgId,'last-discovery',account.id,status,account.last_sync_at] : ['jobs', 'last-discovery', orgId, account.id, status, account.last_sync_at],
    enabled: open && hasIssues,
    queryFn: async ({signal}) => {
      const params={kind:'discovery',cloud_account_id:account.id,status:status!,limit:1}
      return (await (workspace?listWorkspaceJobs(orgId,params,signal):listJobs(orgId,params)))[0] ?? null
    },
  })
  if (!status) return null
  const label = t(`jobs.status.${status}`, { defaultValue: status })
  if (!hasIssues) return <p>{label}</p>
  return <details className="mt-1 max-w-sm" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary className={status === 'partial' ? 'cursor-pointer text-warning' : 'cursor-pointer text-danger'}>{label}</summary>
    {open && <div className="mt-1">
      {detail.data ? <DiscoveryJobResult job={detail.data} /> : <p>{t(detail.isPending ? 'common.loading' : 'jobs.detailsUnavailable')}</p>}
    </div>}
  </details>
}

export default function CloudAccounts() {
  const scope=useDirectoryWorkspace(),ws=scope.workspace
  const visibility=useWorkspaceRevision(ws?.id)
  if(!scope.org && !ws) return <ReportQueryState query={scope.query}>{null}</ReportQueryState>
  return <>{ws
    ? <ReportQueryState query={visibility}><AccountPanel key={[ws.id,visibility.data?.revision].join('/')} workspace={ws}/></ReportQueryState>
    : <AccountPanel key={scope.org?.id}/>}</>
}
interface AccountRow extends CloudAccount {
  can_manage?:boolean;credential_status?:string;access_key_tail?:string|null;legacy_org_id?:string|null
}
function AccountPanel({workspace}:{workspace?:Workspace}) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const { currentOrg } = useOrgStore()
  const orgId = currentOrg?.id
  const ws=workspace?.id
  const base=ws?'/workspaces/'+ws+'/cloud-accounts':'/orgs/'+orgId+'/cloud-accounts'
  const [page,setPage]=useState(1),[profile,setProfile]=useState<Pick<AccountRow,'id'|'name'>|null>(null)
  const key=ws?['ws-accounts',ws]:['cloud-accounts',orgId]
  const refresh=async()=>{
    await queryClient.invalidateQueries({queryKey:key})
    if(ws)await Promise.all([
      queryClient.invalidateQueries({queryKey:['ws-sources',ws]}),
      queryClient.invalidateQueries({queryKey:['ws-billing-history',ws]}),
    ])
  }
  const defaultProvider = ws ? 'alibaba' : 'aws'
  const [submittedSync,trackSync]=useState<string|null>(null)
  useJob(ws,submittedSync,!!ws)
  const [maintenance,setMaintenance]=useState(false)
  const [showForm, setShowForm] = useState(false)
  const [form, setForm] = useState<NewAccountForm>({ name: '', provider: defaultProvider, external_id: '', credentials: {}, config: {} })
  const [formError, setFormError] = useState('')
  const [editAcct, setEditAcct] = useState<CloudAccount | null>(null)
  const [editSource,setEditSource]=useState<string|null>(null)
  const editingOrg=ws?editSource:orgId
  const [editName, setEditName] = useState('')
  const [editCurrency, setEditCurrency] = useState('USD')
  const [editCreds, setEditCreds] = useState<Record<string, string>>({})
  const [editConfig, setEditConfig] = useState<Record<string, string>>({})
  const [withdrawAccount,setWithdrawAccount]=useState<string | null>(null)
  const [editClear, setEditClear] = useState(false)
  const [deleteAcct, setDeleteAcct] = useState<Pick<CloudAccount,'id'|'name'> | null>(null)
  const [alertMsg, setAlertMsg] = useState<string | ReactElement | null>(null)

  const query=useQuery({queryKey:[...key,page],enabled:!!(ws||orgId),queryFn:async({signal})=>
    (await api.get<{data:AccountRow[];meta?:{total_pages:number};can_create?:boolean;can_grant?:boolean;can_maintain?:boolean}>(base,{params:{page,per_page:50},signal})).data})
  const {isLoading,isError}=query
  const data=query.data?.data||[]
  function edit(account:CloudAccount){setEditAcct(account);setEditName(account.name);setEditCurrency(account.currency??(account.provider==='alibaba'?'CNY':'USD'));
      setEditCreds({});updateMutation.reset();setEditConfig(prefillConfig(account.config??{}));setEditClear(false)}
  const editDetails=useMutation({mutationFn:async(id:string)=>(await api.get<{data:CloudAccount}>(base+'/'+id)).data.data,
    onSuccess:edit,onError:()=>setAlertMsg(t('cloudAccounts.loadFailed'))})
  // Inline per-account job chips, derived from the shared active-jobs poll —
  // no per-row polling query (spec §5.3). On terminal transition the hook
  // invalidates ['cloud-accounts'], replacing the old blind 4 s re-fetch.
  const { data: activeJobs = [] } = useActiveJobs(ws || orgId, !!ws)
  const activeJobFor = (id: string, kind: string) =>
    activeJobs.find((j) => j.cloud_account_id === id && j.job_kind === kind)
  const syncDisabled = (id: string) => !!activeJobFor(id, 'discovery')

  const addMutation = useMutation({
    mutationFn: (payload: NewAccountForm) => {
      const creds = Object.fromEntries(
        Object.entries(payload.credentials).filter(([, v]) => v.trim() !== ''),
      )
      const config = {
        ...changedAccountConfig(payload.provider, payload.config),
        external_id: payload.external_id || null,
      }
      return api.post(base, {
        name: payload.name,
        provider: payload.provider,
        credentials: Object.keys(creds).length > 0 ? creds : {},
        config,
      })
    },
    onSuccess: () => {
      refresh()
      setForm({ name: '', provider: defaultProvider, external_id: '', credentials: {}, config: {} })
      setShowForm(false)
      setFormError('')
    },
    onError: () => setFormError(t('cloudAccounts.addFailed')),
  })

  const updateMutation = useMutation({
    mutationFn: ({ id, name, currency, credentials, config }: {
      id: string; name: string; currency: string; credentials: Record<string, string>; config?: Record<string, unknown>
    }) => {
      const body: Record<string, unknown> = { name, currency }
      const creds = Object.fromEntries(
        Object.entries(credentials).filter(([, v]) => v.trim() !== ''),
      )
      if (Object.keys(creds).length > 0) body.credentials = creds
      if (config) body.config = config
      return api.put(base+'/'+id, body)
    },
    onSuccess: (_, { id }) => {
      refresh()
      setEditAcct(current => current?.id === id ? null : current)
    },
  })

  const withdrawEvidence = useMutation({
    mutationFn: (id:string) => api.post('/orgs/'+editingOrg+'/cloud-accounts/'+id+'/network-evidence/withdraw'),
    onSuccess: res => {setWithdrawAccount(null);setAlertMsg(t('network.withdrawn',{count:res.data.data.withdrawn_members}));queryClient.invalidateQueries()},
  })
  const clearMutation = useMutation({
    mutationFn: (id: string) => api.put(base+'/'+id, { credentials: '__CLEAR__' }),
    onSuccess: () => {
      refresh()
      setEditAcct(null)
      setEditClear(false)
    },
  })

  const deleteMutation = useMutation({
    mutationFn: (id: string) => api.delete(base+'/'+id),
    onSuccess: () => refresh(),
  })

  const testMutation = useMutation({
    mutationFn: (id: string) => api.post<{ data: ConnectionResult }>(base+'/'+id+'/test'),
  })

  const syncMutation = useMutation({
    mutationFn: (id: string) => api.post(base+'/'+id+'/sync'),
    onSuccess: res => {
      if(ws && res.data?.data?.id)trackSync(res.data.data.id)
      // 202 + job handle — the active-jobs poll drives the chip lifecycle and
      // the terminal-transition invalidation refreshes this table.
      queryClient.invalidateQueries({ queryKey: ws?['ws-jobs',ws]:['jobs'] })
    },
    onError: (err) => {
      const axiosErr = err as { response?: { status?: number; data?: { error?: { message?: string } } } }
      if (axiosErr.response?.status === 409) {
        setAlertMsg(t('jobs.conflictBody'))
      } else {
        setAlertMsg(axiosErr.response?.data?.error?.message ?? t('cloudAccounts.syncFailed'))
      }
    },
  })

  function handleSubmit(e: FormEvent) {
    e.preventDefault()
    const fields = CREDENTIAL_FIELDS[form.provider] ?? []
    const missing = fields.some((f) => f.required !== false && !form.credentials[f.key]?.trim())
    if (missing) {
      setFormError(t('cloudAccounts.credRequired'))
      return
    }
    setFormError('')
    addMutation.mutate(form)
  }

  return (
    <>
    <div>
      <div className="page-header">
        <div><h1 className="page-title">{t('cloudAccounts.title')}</h1>{workspace&&<p className="page-description">{workspace.name}</p>}</div>
        <div className="flex flex-wrap gap-2">
        {ws && query.data?.can_maintain && <Button onClick={()=>setMaintenance(true)}>{t('collection.maintenance')}</Button>}
        {(!ws||query.data?.can_create) && <Button
          variant={showForm ? 'secondary' : 'primary'}
          onClick={() => setShowForm((v) => !v)}
        >
          {showForm ? t('common.cancel') : t('cloudAccounts.addAccount')}
        </Button>}</div>
      </div>

      {ws && maintenance && <ConnectionMaintenance ws={ws} onClose={()=>setMaintenance(false)}
         onEdit={a=>{setMaintenance(false);setEditSource(a.legacy_org_id||null);editDetails.mutate(a.id)}} onProfile={a=>{setMaintenance(false);setProfile(a)}}
         onArchive={a=>{setMaintenance(false);setDeleteAcct(a)}}/>}
      {ws && query.data?.can_grant && <ReadGrants ws={ws}/>}
      {ws && profile && <DiscoveryProfile ws={ws} id={profile.id} name={profile.name} onClose={()=>setProfile(null)}/>}
      {/* Add account form */}
      {showForm && (
        <div className="bg-surface border border-edge rounded-xl p-5 mb-6">
          <h3 className="text-sm font-semibold text-primary mb-4">{t('cloudAccounts.newAccount')}</h3>
          {formError && (
            <div className="mb-3 p-2 rounded bg-danger/10 border border-danger/25 text-danger text-sm">{formError}</div>
          )}
          <form onSubmit={handleSubmit} className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <div>
              <Input
                label={t('cloudAccounts.accountName')}
                id="account-name"
                required
                value={form.name}
                onChange={(e) => setForm({ ...form, name: e.target.value })}
                className="w-full"
                placeholder={t('cloudAccounts.namePlaceholder')}
              />
            </div>
            <div>
              <SelectField
                label={t('providers.field')}
                id="provider"
                value={form.provider}
                onValueChange={value => setForm({ ...form, provider: value })}
                className="w-full"
                items={CLOUD_PROVIDERS.map((p) => ({ value: p, label: providerLabel(p, t) }))}
              />
            </div>
            {(CREDENTIAL_FIELDS[form.provider] ?? []).map((f) => (
              <div key={f.key}>
                <Input
                  label={t(f.label)}
                  id={`cred-${f.key}`}
                  type={f.secret ? 'password' : 'text'}
                  value={form.credentials[f.key] ?? ''}
                  onChange={(e) => setForm({ ...form, credentials: { ...form.credentials, [f.key]: e.target.value } })}
                  className="w-full"
                />
              </div>
            ))}
            <AccountConfigFields provider={form.provider} prefix="cfg-" values={form.config}
              onChange={config => setForm({ ...form, config })} />
            {form.provider === 'other' && (
              <div className="sm:col-span-3">
                <p className="text-xs text-muted">{t('cloudAccounts.credOtherHint')}</p>
              </div>
            )}
            {form.provider === 'kubernetes' && (
              <div className="sm:col-span-3">
                <p className="text-xs text-muted">{t('cloudAccounts.credK8sHint')}</p>
              </div>
            )}
            <div>
              <Input
                label={t('cloudAccounts.externalId')}
                id="external-id"
                value={form.external_id}
                onChange={(e) => setForm({ ...form, external_id: e.target.value })}
                className="w-full"
                placeholder="123456789012"
              />
            </div>
            <div className="sm:col-span-3 flex justify-end">
              <Button
                variant="primary"
                type="submit"
                disabled={addMutation.isPending}
              >
                {addMutation.isPending ? t('cloudAccounts.adding') : t('cloudAccounts.addAccount')}
              </Button>
            </div>
          </form>
        </div>
      )}

      {isError && (
        <div className="mb-4 p-3 rounded-lg bg-warning/10 border border-warning/25 text-warning text-sm">
          {t('cloudAccounts.loadFailed')}
        </div>
      )}

      <div className="bg-surface border border-edge rounded-xl overflow-hidden">
        <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table>
          <Table.Header variant="compact">
            <Table.Row className="border-b border-edge text-secondary text-left">
              <Table.Head className="px-4 py-3 font-medium">{t('common.name')}</Table.Head>
              <Table.Head className="px-4 py-3 font-medium">{t('providers.field')}</Table.Head>
              {ws && <Table.Head className="px-4 py-3 font-medium">{t('ws.credentials')}</Table.Head>}
              <Table.Head className="px-4 py-3 font-medium">{t('cloudAccounts.currency')}</Table.Head>
              <Table.Head className="px-4 py-3 font-medium">{t('cloudAccounts.resources')}</Table.Head>
              <Table.Head className="px-4 py-3 font-medium">{t('cloudAccounts.lastSync')}</Table.Head>
              <Table.Head className="px-4 py-3 font-medium">{t('common.status')}</Table.Head>
              <Table.Head className="px-4 py-3 font-medium text-right">{t('common.actions')}</Table.Head>
            </Table.Row>
          </Table.Header>
          <Table.Body>
            {isLoading ? (
              <Table.Row>
                <Table.Cell colSpan={ws?8:7} className="px-4 py-8 text-center text-muted">{t('common.loading')}</Table.Cell>
              </Table.Row>
            ) : isError ? null : data.length === 0 ? (
              <Table.Row>
                <Table.Cell colSpan={ws?8:7} className="px-4 py-8 text-center text-muted">{t('cloudAccounts.noAccounts')}</Table.Cell>
              </Table.Row>
            ) : (
              data.map((acct) => (
                <Table.Row key={acct.id} className="border-b border-edge hover:bg-subtle/50 transition-colors">
                  <Table.Cell className="px-4 py-3 font-medium text-primary">{acct.name}</Table.Cell>
                  <Table.Cell className="px-4 py-3"><ProviderBadge provider={acct.provider} /></Table.Cell>
                  {ws && <Table.Cell className="px-4 py-3"><span>{t('ws.credential.'+(acct.credential_status||'pending'))}</span>
                    {acct.access_key_tail && <div className="font-mono text-xs text-secondary">AccessKey ID ···· {acct.access_key_tail}</div>}</Table.Cell>}
                  <Table.Cell className="px-4 py-3"><span className="px-2 py-0.5 rounded-full text-xs font-mono font-medium bg-emphasis text-secondary">{acct.currency||'—'}</span></Table.Cell>
                  <Table.Cell className="px-4 py-3 text-secondary">{acct.resource_count?.toLocaleString()??'—'}</Table.Cell>
                  <Table.Cell className="px-4 py-3 text-secondary text-xs">
                    {acct.last_sync_at ? new Date(acct.last_sync_at).toLocaleString() : '—'}
                    {(ws||orgId) && <LastDiscoveryStatus account={acct} orgId={(ws||orgId)!} workspace={!!ws} />}
                  </Table.Cell>
                  <Table.Cell className="px-4 py-3">
                    <div className="flex items-center gap-1.5 flex-wrap">
                      <Badge variant={acct.is_active ? 'success' : 'secondary'}>
                        {acct.is_active ? t('common.active') : t('common.inactive')}
                      </Badge>
                      {(() => {
                        const job = activeJobFor(acct.id, 'discovery')
                        if (job) {
                          return (
                            <span
                              data-testid={`job-chip-${acct.id}`}
                              className="px-2 py-0.5 rounded-full text-xs font-medium bg-accent-soft/60 text-accent inline-flex items-center gap-1"
                            >
                              {t('cloudAccounts.syncInProgress')}
                              {job.progress_current !== null && job.progress_total !== null && job.progress_total > 0 && (
                                <span className="font-mono">
                                  {' '}{job.progress_current}/{job.progress_total}
                                </span>
                              )}
                            </span>
                          )
                        }
                        const billing = activeJobFor(acct.id, 'billing_import')
                        if (billing) {
                          return (
                            <span
                              data-testid={`job-chip-${acct.id}`}
                              className="px-2 py-0.5 rounded-full text-xs font-medium bg-info/10 text-info"
                            >
                              {t('cloudAccounts.importInProgress')}
                              {billing.phase ? ` · ${t(`jobs.phase.${billing.phase}`, { defaultValue: billing.phase })}` : ''}
                            </span>
                          )
                        }
                        return null
                      })()}
                    </div>
                  </Table.Cell>
                  <Table.Cell className="px-4 py-3">
                    <div className="flex flex-wrap items-center justify-end gap-2">
                      {!ws && <Button
                        size="sm"
                        onClick={event=>{event.currentTarget.focus();edit(acct)}}
                      >
                        {t('common.edit')}
                      </Button>}
                      <Button
                        size="sm"
                        disabled={(!!ws && !acct.is_active) || (testMutation.isPending && testMutation.variables===acct.id)}
                        onClick={() => testMutation.mutate(acct.id, {
                          onSuccess: res => setAlertMsg(<ConnectionMessage provider={acct.provider} result={res.data?.data} />),
                          onError: () => setAlertMsg(t('cloudAccounts.testFailed')),
                        })}
                      >
                        {t('cloudAccounts.test')}
                      </Button>
                      <Button
                        size="sm"
                        onClick={() => syncMutation.mutate(acct.id)}
                        disabled={syncDisabled(acct.id) || (!!ws && !acct.is_active) || (syncMutation.isPending && syncMutation.variables===acct.id)}
                        title={syncDisabled(acct.id) ? t('jobs.conflictBody') : undefined}
                      >
                        {syncDisabled(acct.id) ? t('cloudAccounts.syncing') : t('cloudAccounts.sync')}
                      </Button>
                      {ws && supportsBilling(acct.provider) && <a className="text-link text-sm whitespace-nowrap" href={'/billing-import?account='+encodeURIComponent(acct.id)}>{t('nav.billingImport')}</a>}
                      {!ws && <Button
                        variant="secondary-destructive" size="sm"
                        onClick={() => setDeleteAcct(acct)}
                      >
                        {t('common.delete')}
                      </Button>}
                    </div>
                  </Table.Cell>
                </Table.Row>
              ))
            )}
          </Table.Body>
        </Table></div>
        {(query.data?.meta?.total_pages||0)>1 && <div className="flex items-center gap-2 p-3"><Button size="sm" disabled={page===1} onClick={()=>setPage(page-1)}>{t('network.prev')}</Button>
        <span>{page} / {query.data?.meta?.total_pages}</span><Button size="sm" disabled={page>=(query.data?.meta?.total_pages||1)} onClick={()=>setPage(page+1)}>{t('network.more')}</Button></div>}
      </div>
    </div>

    {/* Edit Account Modal */}
    {editAcct && (
      <Modal title={t('cloudAccounts.editAccount')} onClose={() => setEditAcct(null)}>
        <form
          onSubmit={(e) => {
            e.preventDefault()
            const trimmed = editName.trim()
            const buildConfig = changedAccountConfig(editAcct.provider, editConfig, editAcct.config)
            updateMutation.mutate({ id: editAcct.id, name: trimmed || editAcct.name, currency: editCurrency, credentials: editCreds, config: buildConfig })
          }}
        >
          <div className="flex items-center gap-3 mb-4">
            <label id="edit-account-label" htmlFor="edit-account-name" className="text-base font-medium text-primary">{t('cloudAccounts.accountName')}</label>
            {editAcct.has_credentials && (
              <span className="px-2 py-0.5 rounded-full text-xs font-medium bg-success/10 text-success">
                {t('cloudAccounts.credsConfigured')}
              </span>
            )}
          </div>
          <Input
            autoFocus
            id="edit-account-name"
            aria-labelledby="edit-account-label"
            value={editName}
            onChange={(e) => setEditName(e.target.value)}
            className="w-full mb-5"
          />
          <SelectField
            label={t('cloudAccounts.currency')}
            description={t('cloudAccounts.currencyHint')}
            value={editCurrency}
            onValueChange={setEditCurrency}
            className="w-full mb-5"
            items={['USD', 'CNY', 'EUR', 'GBP', 'JPY', 'AUD', 'CAD'].map((c) => ({ value: c, label: c }))}
          />

          {(CREDENTIAL_FIELDS[editAcct.provider] ?? []).length > 0 && (
            <div className="border-t border-edge pt-4 mb-5">
              <p className="text-xs text-secondary mb-3">{t('cloudAccounts.credentials')}</p>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                {(CREDENTIAL_FIELDS[editAcct.provider] ?? []).map((f) => (
                  <div key={f.key}>
                    <Input
                      label={t(f.label)}
                      id={`edit-cred-${f.key}`}
                      type={f.secret ? 'password' : 'text'}
                      value={editCreds[f.key] ?? ''}
                      onChange={(e) => setEditCreds({ ...editCreds, [f.key]: e.target.value })}
                      placeholder={t('cloudAccounts.credsKeepPlaceholder')}
                      className="w-full"
                    />
                  </div>
                ))}
              </div>
              {editAcct.has_credentials && (
                <button
                  type="button"
                  onClick={() => (editClear ? clearMutation.mutate(editAcct.id) : setEditClear(true))}
                  disabled={clearMutation.isPending}
                  className={`mt-3 px-3 py-1.5 text-xs rounded transition-colors ${
                    editClear ? 'bg-danger-solid hover:bg-danger-solid/90 text-white' : 'bg-danger/10 hover:bg-danger/10 text-danger'
                  }`}
                >
                  {clearMutation.isPending ? t('cloudAccounts.deleting') : (editClear ? t('cloudAccounts.credsClearConfirm') : t('cloudAccounts.credsClear'))}
                </button>
              )}
            </div>
          )}

          {(CONFIG_FIELDS[editAcct.provider] ?? []).length > 0 && (
            <div className="border-t border-edge pt-4 mb-5">
              <p className="text-xs text-secondary mb-3">{t('cloudAccounts.configuration')}</p>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                {editingOrg && editAcct.provider==='alibaba' && <AccountNetworkCoverage orgId={editingOrg} id={editAcct.id} />}
                <AccountConfigFields provider={editAcct.provider} prefix="edit-cfg-" values={editConfig}
                  onChange={setEditConfig} />
                {editingOrg && editAcct.provider === 'alibaba' && editAcct.config?.lb_backend_discovery !== true && <Button type="button" variant="secondary-destructive" onClick={()=>{withdrawEvidence.reset();setWithdrawAccount(editAcct.id)}}>{t('network.withdraw')}</Button>}
              </div>
            </div>
          )}

          {updateMutation.isError && updateMutation.variables?.id === editAcct.id && (
            <p role="alert" className="mb-3 text-sm text-danger">{t('cloudAccounts.updateFailed')}</p>
          )}

          <div className="flex justify-end gap-2">
            <Button
              variant="ghost"
              type="button"
              onClick={() => setEditAcct(null)}
            >
              {t('common.cancel')}
            </Button>
            <Button
              variant="primary"
              type="submit"
              disabled={updateMutation.isPending}
            >
              {updateMutation.isPending ? t('cloudAccounts.saving') : t('common.save')}
            </Button>
          </div>
        </form>
      </Modal>
    )}

    {/* Delete Confirm Modal */}
    {deleteAcct && (
      <Modal title={t('cloudAccounts.deleteTitle')} onClose={() => setDeleteAcct(null)}>
        <p className="text-sm text-secondary mb-6">
          {t('cloudAccounts.deleteConfirm', { name: deleteAcct.name })}
        </p>
        <div className="flex justify-end gap-2">
          <Button
            variant="ghost"
            onClick={() => setDeleteAcct(null)}
          >
            {t('common.cancel')}
          </Button>
          <Button
            variant="destructive"
            onClick={() => { deleteMutation.mutate(deleteAcct.id); setDeleteAcct(null) }}
            disabled={deleteMutation.isPending}
          >
            {deleteMutation.isPending ? t('cloudAccounts.deleting') : t('common.delete')}
          </Button>
        </div>
      </Modal>
    )}

    {withdrawAccount && <Modal title={t('network.withdraw')} onClose={()=>setWithdrawAccount(null)}>
      <p>{t('network.withdrawConfirm')}</p>{withdrawEvidence.isError && <p role="alert">{t('cmdbExt.saveFailed')}</p>}
      <div className="mt-4 flex gap-2"><Button type="button" variant="secondary" onClick={()=>setWithdrawAccount(null)}>{t('common.cancel')}</Button><Button type="button" variant="destructive" disabled={withdrawEvidence.isPending} onClick={()=>withdrawEvidence.mutate(withdrawAccount)}>{t('network.withdraw')}</Button></div>
    </Modal>}
    {/* Test Result Alert Modal */}
    {alertMsg && (
      <Modal title={t('cloudAccounts.testTitle')} onClose={() => setAlertMsg(null)}>
        <p className="text-sm text-secondary mb-6">{alertMsg}</p>
        <div className="flex justify-end">
          <Button
            variant="primary"
            onClick={() => setAlertMsg(null)}
          >
            {t('cloudAccounts.ok')}
          </Button>
        </div>
      </Modal>
    )}
    </>
  )
}
