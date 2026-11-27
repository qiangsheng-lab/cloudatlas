import { Button } from '@cloudflare/kumo/components/button'
import { Combobox } from '@cloudflare/kumo/components/combobox'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router-dom'
import { CiPicker } from '../../components/shared/CiPicker'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import api from '../../lib/api'
import { PinnedProcesses } from './ProcessInventory'

interface Revision { id: string; revision: number }
interface Deployment { id: string; name: string }
interface Compared {
  item: { id: string; ci_type_id: string; ci_type_display: string; role: string | null; min_count: number; max_count: number | null; is_required: boolean }
  bindings: Bound[]
  count: number; missing: number; excess: number
}
interface Bound { ci_id: string; name: string }
interface Report { operation_id: string; revision: number; current_revision: string | null; items: Compared[]; additional_bindings: Bound[]; fingerprint: string }
interface Candidate { item_id: string; ci_id: string; name: string }

function ApplyRevision({ org, report, base, writable, versions, refresh }: {
  org: string; report: Report; base: string; writable: boolean; versions: Revision[]; refresh: () => Promise<unknown>
}) {
  const { t } = useTranslation()
  const [selected, choose] = useState<Candidate[]>([])
  const [picker, setPicker] = useState('')
  const operation = useRef(report.operation_id)
  const cache = useQueryClient()
  const mutation = useMutation({
    mutationFn: () => {
      const bindings = selected.map(({ item_id, ci_id }) => ({ item_id, ci_id }))
      return api.post(base + '/apply', { fingerprint: report.fingerprint, operation_id: operation.current, bindings })
    },
    onSuccess: async () => {
      await Promise.all([
        cache.invalidateQueries({ queryKey: ['workspace-catalog', org] }),
        cache.invalidateQueries({ queryKey: ['service-cis', org] }),
        cache.invalidateQueries({ queryKey: ['process-instances', org] }),
        cache.invalidateQueries({ queryKey: ['cmdb-relationship-overview', org] }),
        cache.invalidateQueries({ queryKey: ['cmdb-dependencies', org] }),
        cache.invalidateQueries({ queryKey: ['cmdb-business-impact', org] }),
        refresh(),
      ])
    },
  })
  const excluded = [...report.items.flatMap(i => i.bindings.map(b => b.ci_id)), ...report.additional_bindings.map(b => b.ci_id), ...selected.map(c => c.ci_id)]
  const enough = report.items.every(group => group.excess === 0 && group.missing <= selected.filter(c => c.item_id === group.item.id).length)
  const pinned = versions.find(v => v.id === report.current_revision)
  return <section className="space-y-3" aria-label={t('templateRollout.compare')}>
    <p className="text-sm text-secondary">{t('templateRollout.current', { value: pinned ? t('templateRollout.version', { n: pinned.revision }) : t(report.current_revision ? 'templateRollout.anotherTemplate' : 'templateRollout.unbound') })}</p>
    {report.items.map(({ item, count, missing, excess, bindings }) => {
      const chosen = selected.filter(c => c.item_id === item.id)
      return <div key={item.id} className="rounded-lg border border-edge p-3 space-y-2">
        <h4 className="font-medium text-primary">{item.ci_type_display}{item.role && ' · ' + item.role}</h4>
        <p className="text-sm text-secondary">{t('templateRollout.count', { actual: count, min: item.is_required ? Math.max(1,item.min_count) : item.min_count, max: item.max_count ?? '∞' })}
          {!item.is_required && ' · ' + t('templateRollout.optional')}</p>
        {excess > 0 && <p className="text-sm text-warning">{t('templateRollout.excess', { n: excess })}</p>}
        {bindings.map(b => <Link key={b.ci_id} className="text-link me-2" to={'/ci-topology?view=graph&ci=' + b.ci_id}>{b.name}</Link>)}
        {chosen.map(c => <Button key={c.ci_id} size="sm" variant="ghost" disabled={mutation.isPending}
          aria-label={t('templateRollout.removeSelected', { name: c.name })} onClick={() => choose(v => v.filter(s => s.ci_id !== c.ci_id))}>{c.name} ×</Button>)}
        {missing > chosen.length && <div className="space-y-2">
          <p className="text-sm text-warning">{t('templateRollout.missing', { n: missing - chosen.length })}</p>
          {writable && (picker === item.id ? <CiPicker orgId={org} ciTypeId={item.ci_type_id} excludeIds={excluded}
            value="" placeholder={t('templateRollout.selectCI')} onChange={(id, ci) => {
              if (id && ci) { choose(v => [...v, { item_id: item.id, ci_id: id, name: ci.display_name || ci.name }]); setPicker('') }
            }} /> : <Button size="sm" disabled={mutation.isPending || selected.length >= 200} onClick={() => setPicker(item.id)}>{t('templateRollout.selectCI')}</Button>)}
        </div>}
      </div>
    })}
    {report.additional_bindings.length > 0 && <details><summary className="cursor-pointer text-sm">{t('templateRollout.additional', { n: report.additional_bindings.length })}</summary>
      {report.additional_bindings.map(b => <Link key={b.ci_id} className="text-link me-2" to={'/ci-topology?view=graph&ci=' + b.ci_id}>{b.name}</Link>)}</details>}
    {mutation.isError && <div role="alert" className="text-sm text-danger">
      {t('templateRollout.applyFailed')} <Button size="sm" onClick={() => void refresh()}>{t('templateRollout.refresh')}</Button></div>}
    {pinned?.revision === report.revision && enough && !selected.length
      ? <p className="text-sm text-success" role="status">{t('templateRollout.applied')}</p>
      : writable && <Button variant="primary" disabled={!enough || mutation.isPending}
        onClick={() => mutation.mutate()}>{t('templateRollout.apply', { n: report.revision, count: selected.length })}</Button>}
  </section>
}

export function TemplateRollout({ org, template, active }: { org: string; template: string; active: boolean }) {
  const { t } = useTranslation()
  const [revision, setRevision] = useState('')
  const [deployment, setDeployment] = useState<Deployment | null>(null)
  const path = '/orgs/' + org + '/service-templates/' + template + '/revisions'
  const revisions = useQuery({
    queryKey: ['template-revisions', org, template], queryFn: async ({ signal }) =>
      (await api.get<{ data: Revision[]; can_manage: boolean }>(path, { signal })).data,
  })
  const publish = useMutation({ mutationFn: () => api.post<{ data: Revision }>(path), onSuccess: async response => {
    await revisions.refetch(); setRevision(response.data.data.id)
  } })
  const options = revisions.data?.data ?? []
  const currentVersion = revision || options[0]?.id
  const deployments = useQuery({
    queryKey: ['cmdb-perspective-subjects', org, 'deployment'], enabled: Boolean(currentVersion),
    queryFn: async ({ signal }) => (await api.get<{ data: Deployment[] }>(`/orgs/${org}/cmdb/relationship-overview/subjects`,
      { params: { by: 'deployment' }, signal })).data.data,
  })
  const base = path + '/' + currentVersion + '/deployments/' + deployment?.id
  const diff = useQuery({
    queryKey: ['service-template-diff', org, template, currentVersion, deployment?.id],
    enabled: Boolean(currentVersion && deployment),
    queryFn: async ({ signal }) => (await api.get<{ data: Report }>(base + '/diff', { signal })).data.data,
  })
  return <section className="border-y border-edge py-4 space-y-3" aria-label={t('templateRollout.title')}>
    <header className="flex flex-wrap items-center justify-between gap-2">
      <h3 className="font-semibold">{t('templateRollout.title')}</h3>
      {active && revisions.data?.can_manage && <Button size="sm" disabled={publish.isPending} onClick={() => publish.mutate()}>{t('templateRollout.publish')}</Button>}
    </header>
    {publish.isError && <p className="text-sm text-danger" role="alert">{t('templateRollout.publishFailed')}</p>}
    <ReportQueryState query={revisions} errorMessage={t('templateRollout.loadFailed')}>
      {!options.length && <p className="text-sm text-muted">{t('templateRollout.empty')}</p>}
      {currentVersion && <div className="grid gap-3 sm:grid-cols-2">
        <SelectField value={currentVersion} label={t('templateRollout.revision')} onValueChange={setRevision}
          items={options.map(r => ({ value: r.id, label: t('templateRollout.version', { n: r.revision }) }))} />
        <ReportQueryState query={deployments} errorMessage={t('templateRollout.loadFailed')}>
          <Combobox<Deployment> items={deployments.data ?? []} value={deployment} onValueChange={setDeployment}
            label={t('perspective.by.deployment')} itemToStringLabel={d => d.name} isItemEqualToValue={(a,b) => a.id === b.id}>
            <Combobox.TriggerInput placeholder={t('templateRollout.pickDeployment')} clearLabel={t('perspective.clearSubject')} showOptionsLabel={t('perspective.options')} />
            <Combobox.Content><Combobox.Empty>{t('perspective.noOptions')}</Combobox.Empty>
              <Combobox.List>{(d: Deployment) => <Combobox.Item key={d.id} value={d}>{d.name}</Combobox.Item>}</Combobox.List>
            </Combobox.Content>
          </Combobox>
        </ReportQueryState>
      </div>}
    </ReportQueryState>
    {deployment && currentVersion && <PinnedProcesses key={deployment.id} org={org} deployment={deployment.id}/>}
    {deployment && currentVersion && <ReportQueryState query={diff} errorMessage={t('templateRollout.loadFailed')}>
      {diff.data && <ApplyRevision key={base + diff.data.fingerprint} org={org} report={diff.data} base={base}
        writable={active && (revisions.data?.can_manage ?? false)} versions={options} refresh={diff.refetch} />}
    </ReportQueryState>}
  </section>
}
