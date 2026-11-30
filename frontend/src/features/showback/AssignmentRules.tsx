import { useState, type FormEvent } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Button } from '@cloudflare/kumo/components/button'
import { Input } from '@cloudflare/kumo/components/input'
import { Table } from '@cloudflare/kumo/components/table'
import { useTranslation } from 'react-i18next'
import { SelectField } from '../../components/shared/SelectField'
import { ReportQueryState } from '../../components/shared/ReportQueryState'
import { billingDateRange } from '../../lib/billingDates'
import api from '../../lib/api'
import { useAssignments, type Assignment } from './ledger'

export function AssignmentRules({ orgId }: { orgId: string }) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const directory = useAssignments(orgId)
  const [service, setService] = useState('')
  const [center, setCenter] = useState('')
  const [date, setDate] = useState(() => billingDateRange(null).endDate)
  const save = useMutation({
    mutationFn: (body: { service_id: string; cost_center_id: string | null; effective_from: string }) =>
      api.post(`/orgs/${orgId}/showback/assignments`, body),
    onSuccess: async () => {
      await Promise.all([
        cache.invalidateQueries({ queryKey: ['showback-assignments', orgId] }),
        cache.invalidateQueries({ queryKey: ['showback', orgId] }),
      ])
    },
  })
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (service && center && date && !save.isPending) {
      save.mutate({ service_id: service, cost_center_id: center === 'unassigned' ? null : center, effective_from: date })
    }
  }
  const data = directory.data
  return <section className="panel space-y-4 p-5">
    <h2 className="panel-title">{t('showbackLedger.assignmentHistory')}</h2>
    <ReportQueryState query={directory}>
      {data && <>
        <form onSubmit={submit}>
          <fieldset disabled={save.isPending} className="flex flex-wrap items-end gap-3">
          <SelectField label={t('showbackLedger.service')} placeholder={t('showbackLedger.chooseService')}
            value={service} onValueChange={value => { setService(value); save.reset() }}
            items={data.services.map(s => ({ value: s.id, label: s.name }))} />
          <SelectField label={t('showbackLedger.costCenter')} placeholder={t('showbackLedger.chooseCenter')}
            value={center} onValueChange={value => { setCenter(value); save.reset() }}
            items={[{ value: 'unassigned', label: t('showbackLedger.unassigned') }, ...data.cost_centers.map(c => ({ value: c.id, label: c.name }))]} />
          <Input label={t('showbackLedger.effectiveFrom')} type="date" required value={date} onChange={e => { setDate(e.target.value); save.reset() }} />
          <Button type="submit" variant="primary" disabled={save.isPending || !service || !center || !date}>{t('showbackLedger.saveRule')}</Button>
          </fieldset>
        </form>
        {save.isError && <p role="alert" className="text-danger">{t('showbackLedger.ruleFailed')}</p>}
        {save.isSuccess && <p role="status" className="text-success">{t('showbackLedger.ruleSaved')}</p>}
        <AssignmentTable rules={data.assignments} />
      </>}
    </ReportQueryState>
  </section>
}

export function AssignmentTable({ rules }: { rules: Assignment[] }) {
  const { t } = useTranslation()
  return rules.length ? <div className="table-scroll" tabIndex={0}><Table>
          <Table.Header><Table.Row>
            <Table.Head>{t('showbackLedger.service')}</Table.Head><Table.Head>{t('showbackLedger.costCenter')}</Table.Head>
            <Table.Head>{t('showbackLedger.effectiveFrom')}</Table.Head><Table.Head>{t('showbackLedger.revision')}</Table.Head>
          </Table.Row></Table.Header>
          <Table.Body>{rules.map(a => <Table.Row key={a.id}>
            <Table.Cell>{a.service_name && <strong>{a.service_name}</strong>}<span className="block text-xs">{a.service_id}</span></Table.Cell>
            <Table.Cell>{a.cost_center_name && <strong>{a.cost_center_name}</strong>}<span className="block text-xs">{a.cost_center_id || t('showbackLedger.unassigned')}</span></Table.Cell>
            <Table.Cell>{a.effective_from}</Table.Cell><Table.Cell>{a.revision}{a.source === 'legacy_name_match' && <span className="block text-muted">{t('showbackLedger.legacy')}</span>}</Table.Cell>
          </Table.Row>)}</Table.Body>
        </Table></div> : <p className="panel-caption">{t('showbackLedger.noRules')}</p>
}
