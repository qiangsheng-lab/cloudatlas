import { CurInvoices } from '../features/expenses/CurInvoices'
import { Table } from '@cloudflare/kumo/components/table'
import { Input } from '@cloudflare/kumo/components/input'
import { Button } from '@cloudflare/kumo/components/button'
import { SelectField } from '../components/shared/SelectField'
import { useEffect, useState, type FormEvent } from 'react'
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import api, { cancelJob, listJobs, cancelWorkspaceJob, listWorkspaceJobs } from '../lib/api'
import { useSearchParams } from 'react-router-dom'
import { useDirectoryWorkspace, useWorkspaceRevision, type Workspace } from '../features/workspace/directory'
import { listOrgCloudAccounts, supportsBilling, useWorkspaceAccounts } from '../features/workspace/collectionAccounts'
import { ReportQueryState } from '../components/shared/ReportQueryState'
import { useActiveJobs, useJob } from '../lib/hooks/useJobs'
import { isJobTerminal, type AccountJob, type CloudAccount } from '../types'
import { providerLabel } from '../lib/providers'

interface ImportHistoryRow {
  cloud_account_id: string
  provider: string
  account_name?: string
  raw_rows: number
  expense_rows: number
  last_import_at: string | null
}

function phaseLabelKey(phase: string | null): string | null {
  if (!phase) return null
  const map: Record<string, string> = {
    discovering: 'jobs.phase.discovering',
    upserting: 'jobs.phase.upserting',
    k8s_clusters: 'jobs.phase.k8sClusters',
    finalizing: 'jobs.phase.finalizing',
    fetching: 'jobs.phase.fetching',
    importing: 'jobs.phase.importing',
    aggregating: 'jobs.phase.aggregating',
  }
  return map[phase] ?? null
}

function JobStatusBadge({ status }: { status: string }) {
  const { t } = useTranslation()
  const colors: Record<string, string> = {
    pending: 'bg-emphasis text-secondary',
    running: 'bg-accent-soft/60 text-accent',
    succeeded: 'bg-success/10 text-success',
    failed: 'bg-danger/10 text-danger',
    partial: 'bg-warning/10 text-warning',
    cancelled: 'bg-warning/10 text-warning',
  }
  return (
    <span className={`px-2 py-0.5 rounded-full text-xs font-medium ${colors[status] ?? colors.pending}`}>
      {t(`jobs.status.${status}`, { defaultValue: status })}
    </span>
  )
}

export default function BillingImport() {
  const {workspace,org}=useDirectoryWorkspace()
  const visibility=useWorkspaceRevision(workspace?.id)
  if(workspace)return <ReportQueryState query={visibility}><WorkspaceBilling key={workspace.id+'/'+visibility.data?.revision} workspace={workspace}/></ReportQueryState>
  return <ImportPanel key={org?.id} scope={org?.id}/>
}
function WorkspaceBilling({workspace}:{workspace:Workspace}){
  const [params]=useSearchParams()
  const target=params.get('account') || ''
  return <ImportPanel key={target} scope={workspace.id} workspace={workspace} initialAccount={target}/>
}
function ImportPanel({scope:orgId,workspace,initialAccount=''}:{scope?:string;workspace?:Workspace;initialAccount?:string}){
  const queryClient = useQueryClient()
  const ws=workspace?.id
  const base=ws?'/workspaces/'+ws:'/orgs/'+orgId
  const {t}=useTranslation()
  const [accountId, setAccountId] = useState(initialAccount)
  const [days, setDays] = useState('30')
  const [activeJobId, setActiveJobId] = useState<string | null>(null)
  const [error, setError] = useState('')
  const [confirmCancel, setConfirmCancel] = useState(false)
  const [page,setPage]=useState(1)
  const directory=useWorkspaceAccounts(ws)
  const legacy=useQuery<CloudAccount[]>({
    queryKey:['cloud-accounts',orgId],enabled:!!orgId&&!ws,
    queryFn: ({signal}) => listOrgCloudAccounts<CloudAccount>(orgId!, signal),
  })
  const accountsQuery=ws?directory:legacy
  const accounts=accountsQuery.data || []
  const eligible=accounts.filter(a=>a.is_active && supportsBilling(a.provider))
  const chosen=eligible.find(a=>a.id===accountId)
  const historyQuery=useQuery({
    queryKey:ws?['ws-billing-history',ws,page]:['billing-history',orgId,page],enabled:!!orgId,
    queryFn:async({signal})=>(await api.get<{data:ImportHistoryRow[];meta?:{total_pages:number}}>(base+'/billing/history',{params:{page,per_page:50},signal})).data,
  })
  const history=historyQuery.data?.data || [],pages=historyQuery.data?.meta?.total_pages || 1
  const activeQuery=useActiveJobs(orgId,!!ws)
  const activeJobs=activeQuery.data || []
  const running=activeJobs.find(j=>j.job_kind==='billing_import' && j.cloud_account_id===accountId)
  useEffect(()=>{
    if(ws && running && !activeJobId){setActiveJobId(running.id);setConfirmCancel(false)}
  },[ws,running,activeJobId])
  const billingActiveFor=(id:string)=>activeJobs.some(j=>j.job_kind==='billing_import' && j.cloud_account_id===id)
  const submitDisabled=!chosen || billingActiveFor(accountId) || accountsQuery.isLoading || accountsQuery.isError
  const jobQuery=useJob(orgId,activeJobId,!!ws)
  const job=jobQuery.isError?undefined:jobQuery.data
  const recentQuery=useQuery({
    queryKey:ws?['ws-jobs',ws,'recent','billing_import']:['jobs','recent','billing_import',orgId],
    enabled:!!orgId,queryFn:({signal})=>ws?listWorkspaceJobs(ws,{kind:'billing_import',limit:10},signal):listJobs(orgId!,{kind:'billing_import',limit:10}),
  })
  const recentJobs=recentQuery.data || []
  const selectAccount=(id:string)=>{setAccountId(id);setActiveJobId(null);setConfirmCancel(false);setError('')}
  const importMutation = useMutation({
    mutationFn: (payload: { cloud_account_id: string; days?: number }) =>
      api.post<{ data: AccountJob }>(base+'/billing/import', payload),
    onSuccess: (res) => {
      // 202 + job handle — the progress card takes over from here.
      setActiveJobId(res.data.data.id)
      setError('')
      queryClient.invalidateQueries({ queryKey: ws?['ws-jobs',ws]:['jobs'] })
    },
    onError: (err) => {
      const axiosErr = err as { response?: { status?: number; data?: { error?: { message?: string } } } }
      const msg = axiosErr.response?.data?.error?.message
      if (axiosErr.response?.status === 409) {
        setError(t('jobs.conflictBody'))
        if(ws)void queryClient.invalidateQueries({queryKey:['ws-jobs',ws]})
      } else {
        setError(msg ?? t('billingImport.importFailed'))
      }
    },
  })

  const cancelMutation = useMutation({
    mutationFn: (jobId: string) => ws?cancelWorkspaceJob(ws,jobId):cancelJob(orgId!, jobId),
    onSuccess: () => setConfirmCancel(false),
    onError: () => {
      setConfirmCancel(false)
      setError(t('billingImport.importFailed'))
    },
  })

  function handleSubmit(e: FormEvent) {
    e.preventDefault()
    setError('')
    setActiveJobId(null)
    if (!chosen) {
      setError(t('billingImport.selectAccountRequired'))
      return
    }
    importMutation.mutate({ cloud_account_id: accountId, days: Number(days) })
  }

  const accountName = (id: string) => accounts.find((a) => a.id === id)?.name ?? id.slice(0, 8)

  const jobAccountName = job ? job.account_name ?? accountName(job.cloud_account_id) : ''
  const pct =
    job && job.progress_total && job.progress_total > 0 && job.progress_current !== null
      ? Math.min(100, Math.round((job.progress_current / job.progress_total) * 100))
      : null
  const elapsed =
    job && job.started_at
      ? Math.max(
          0,
          Math.round(
            ((job.completed_at ? new Date(job.completed_at).getTime() : Date.now()) -
              new Date(job.started_at).getTime()) /
              1000,
          ),
        )
      : null

  return (
    <div>
      <div className="page-header">
        <div><h1 className="page-title">{t('billingImport.title')}</h1>{workspace&&<p className="page-description">{workspace.name}</p>}</div>
      </div>

      <div className="bg-surface border border-edge rounded-xl p-5 mb-6">
        <h3 className="text-sm font-semibold text-primary mb-3">{t('billingImport.triggerImport')}</h3>
        <form onSubmit={handleSubmit} className="flex flex-wrap items-end gap-3">
          <div className="min-w-[260px] flex-1">
            <SelectField
              label={t('billingImport.cloudAccount')}
              value={chosen?.id || ''}
              onValueChange={selectAccount}
              className="w-full"
              items={[{value:'',label:t('billingImport.selectAccount')},...eligible.map(a=>({value:a.id,label:a.name+' ('+providerLabel(a.provider)+')'}))]}
            />
          </div>
          <div className="w-[140px]">
            <Input
              label={t('billingImport.daysLabel')}
              type="number"
              required
              min={1}
              max={90}
              value={days}
              onChange={e => setDays(e.target.value)}
              className="w-full"
            />
          </div>
          <Button
            variant="primary"
            type="submit"
            disabled={submitDisabled || importMutation.isPending}
          >
            {billingActiveFor(accountId) ? t('billingImport.importing') : t('billingImport.runImport')}
          </Button>
        </form>

        {accountsQuery.isError && <ReportQueryState query={accountsQuery}>{null}</ReportQueryState>}
        {activeQuery.isError && <ReportQueryState query={activeQuery}>{null}</ReportQueryState>}
        {activeJobId && jobQuery.isError && <ReportQueryState query={jobQuery}>{null}</ReportQueryState>}
        {error && (
          <div className="mt-4 p-3 rounded-lg bg-danger/10 border border-danger/25 text-danger text-sm">
            {error}
          </div>
        )}

        {/* ── Live progress card (spec §5.2) ─────────────────────────────── */}
        {job && !isJobTerminal(job) && (
          <div className="mt-4 p-4 rounded-lg bg-accent-soft/40 border border-accent" data-testid="billing-progress-card">
            <div className="flex items-center justify-between mb-2">
              <div>
                <p className="text-sm font-medium text-primary">{t('billingImport.progressTitle')}</p>
                <p className="text-xs text-secondary mt-0.5">
                  {jobAccountName} ·{' '}
                  {phaseLabelKey(job.phase)
                    ? t(phaseLabelKey(job.phase)!)
                    : t('jobs.status.running')}
                </p>
              </div>
              <div className="flex items-center gap-3">
                {elapsed !== null && (
                  <span className="text-xs text-muted font-mono">{elapsed}s</span>
                )}
                {(!ws || job.can_cancel) && (!confirmCancel ? (
                  <Button
                    variant="secondary-destructive" size="sm"
                    onClick={() => setConfirmCancel(true)}
                  >
                    {t('jobs.cancel')}
                  </Button>
                ) : (
                  <div className="flex items-center gap-2">
                    <Button
                      variant="destructive" size="sm"
                      onClick={() => cancelMutation.mutate(job.id)}
                      disabled={cancelMutation.isPending}
                    >
                      {t('jobs.cancelConfirm')}
                    </Button>
                    <button
                      onClick={() => setConfirmCancel(false)}
                      className="px-3 py-1.5 text-xs rounded text-secondary hover:text-primary"
                    >
                      {t('common.cancel')}
                    </button>
                  </div>
                ))}
              </div>
            </div>
            {pct !== null ? (
              <div className="w-full bg-subtle rounded-full h-2.5 overflow-hidden">
                <div
                  className="bg-accent h-full transition-all duration-300"
                  style={{ width: `${pct}%` }}
                />
              </div>
            ) : (
              <div className="w-full bg-subtle rounded-full h-2.5 overflow-hidden">
                <div className="bg-accent/60 h-full w-1/3 animate-pulse" />
              </div>
            )}
            {job.progress_total !== null && job.progress_current !== null && (
              <p className="text-xs text-muted mt-1.5 font-mono">
                {job.progress_current.toLocaleString()} / {job.progress_total.toLocaleString()}
              </p>
            )}
          </div>
        )}

        {/* ── Terminal result box — same numbers as the old completed box ── */}
        {job && isJobTerminal(job) && (
          <div
            className={`mt-4 p-3 rounded-lg text-sm ${
              job.status === 'succeeded'
                ? 'bg-success/10 border border-success/25 text-success'
                : job.status === 'cancelled' || job.status === 'partial'
                  ? 'bg-warning/10 border border-warning/25 text-warning'
                  : 'bg-danger/10 border border-danger/25 text-danger'
            }`}
            data-testid="billing-result-box"
          >
            <div className="flex items-center gap-2 mb-1">
              <JobStatusBadge status={job.status} />
              <span className="text-xs text-muted">{jobAccountName}</span>
            </div>
            {job.status === 'succeeded' ? (
              <>
                {t('billingImport.importCompleted')} —{' '}
                {t('billingImport.importResult', {
                  count: job.result?.raw_rows_inserted ?? 0,
                  days: job.result?.days_imported ?? 0,
                  provider: providerLabel(job.result?.provider ?? ''),
                })}
              </>
            ) : job.status === 'cancelled' ? (
              t('jobs.cancelled')
            ) : (
              job.result?.oss_split_incomplete ? t('storage.partialSplitImport') :
                job.issue ? t('collection.issue.'+job.issue) : job.error_message ?? t(job.status === 'partial' ? 'jobs.status.partial' : 'billingImport.importFailed')
            )}
          </div>
        )}
      </div>

      {orgId && accounts.some(a => a.id === accountId && a.provider === 'aws') &&
        <CurInvoices key={orgId + accountId} scopeId={orgId} accountId={accountId} revision={job?.status} />}

      <div className="bg-surface border border-edge rounded-xl overflow-hidden mb-6">
        <div className="px-5 py-4 border-b border-edge">
          <h3 className="text-sm font-semibold text-primary">{t('billingImport.importHistory')}</h3>
        </div>
        {historyQuery.isError ? <ReportQueryState query={historyQuery}>{null}</ReportQueryState> : historyQuery.isLoading ? (
          <div className="p-5 text-muted text-sm">{t('common.loading')}</div>
        ) : history.length === 0 ? (
          <div className="p-5 text-center text-muted text-sm">
            {t('billingImport.empty')}
          </div>
        ) : (
          <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table className="text-left">
            <Table.Header variant="compact" className="border-b border-edge">
              <Table.Row>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colAccount')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('providers.field')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colRawRows')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colExpenseRows')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colLastImport')}</Table.Head>
              </Table.Row>
            </Table.Header>
            <Table.Body>
              {history.map((h) => (
                <Table.Row key={h.cloud_account_id} className="border-b border-strong last:border-0 hover:bg-subtle/40 transition-colors">
                  <Table.Cell className="px-4 py-3 text-sm text-primary">{h.account_name || accountName(h.cloud_account_id)}</Table.Cell>
                  <Table.Cell className="px-4 py-3 text-sm text-secondary">{providerLabel(h.provider)}</Table.Cell>
                  <Table.Cell className="px-4 py-3 text-sm text-secondary">{h.raw_rows.toLocaleString()}</Table.Cell>
                  <Table.Cell className="px-4 py-3 text-sm text-secondary">{h.expense_rows.toLocaleString()}</Table.Cell>
                  <Table.Cell className="px-4 py-3 text-xs text-muted">
                    {h.last_import_at ? new Date(h.last_import_at).toLocaleString() : t('common.never')}
                  </Table.Cell>
                </Table.Row>
              ))}
            </Table.Body>
          </Table></div>
        )}
      </div>

      {pages>1&&<div className="flex items-center gap-2 mb-3"><Button size="sm" disabled={page<=1} onClick={()=>setPage(page-1)}>{t('network.prev')}</Button>{page} / {pages}<Button size="sm" disabled={page>=pages} onClick={()=>setPage(page+1)}>{t('network.more')}</Button></div>}
      {/* ── 最近导入任务 (spec §5.2) ───────────────────────────────────────── */}
      <div className="bg-surface border border-edge rounded-xl overflow-hidden">
        <div className="px-5 py-4 border-b border-edge">
          <h3 className="text-sm font-semibold text-primary">{t('billingImport.recentImports')}</h3>
        </div>
        {recentQuery.isPending || recentQuery.isError ? <ReportQueryState query={recentQuery}>{null}</ReportQueryState> : recentJobs.length === 0 ? (
          <div className="p-5 text-center text-muted text-sm">{t('billingImport.empty')}</div>
        ) : (
          <div role="region" aria-label={t('design.dataTable')} className="table-scroll" tabIndex={0}><Table className="text-left">
            <Table.Header variant="compact" className="border-b border-edge">
              <Table.Row>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colAccount')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('common.status')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colRawRows')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.daysLabel')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colTriggeredBy')}</Table.Head>
                <Table.Head className="px-4 py-3 font-medium">{t('billingImport.colStarted')}</Table.Head>
              </Table.Row>
            </Table.Header>
            <Table.Body>
              {recentJobs.map((j) => (
                <Table.Row key={j.id} className="border-b border-strong last:border-0 hover:bg-subtle/40 transition-colors">
                  <Table.Cell className="px-4 py-3 text-sm text-primary">{j.account_name ?? accountName(j.cloud_account_id)}</Table.Cell>
                  <Table.Cell className="px-4 py-3"><button type="button" aria-label={t('collection.viewJob',{name:j.account_name??accountName(j.cloud_account_id),status:t('jobs.status.'+j.status)})} onClick={()=>{setActiveJobId(j.id);setConfirmCancel(false);setError('')}}><JobStatusBadge status={j.status} /></button></Table.Cell>
                  <Table.Cell className="px-4 py-3 text-sm text-secondary">
                    {j.status === 'succeeded' ? (j.result?.raw_rows_inserted ?? 0).toLocaleString() : '—'}
                  </Table.Cell>
                  <Table.Cell className="px-4 py-3 text-sm text-secondary">
                    {j.params?.days != null ? String(j.params.days) : '—'}
                  </Table.Cell>
                  <Table.Cell className="px-4 py-3 text-sm text-secondary">
                    {j.triggered_by === 'scheduler'
                      ? t('jobs.triggeredBy.scheduler')
                      : t('jobs.triggeredBy.user')}
                  </Table.Cell>
                  <Table.Cell className="px-4 py-3 text-xs text-muted">
                    {j.started_at ? new Date(j.started_at).toLocaleString() : '—'}
                  </Table.Cell>
                </Table.Row>
              ))}
            </Table.Body>
          </Table></div>
        )}
      </div>
    </div>
  )
}
