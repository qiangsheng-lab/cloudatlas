import { Table } from '@cloudflare/kumo/components/table'
import { useTranslation } from 'react-i18next'
import { fmtMoney } from '../../lib/format'
import { providerLabel } from '../../lib/providers'

interface Coverage {
  status: string
  eligible: number | null
  ri_covered: number | null
  sp_covered: number | null
  percent: number | null
}
interface Utilization {
  status: string
  used: number | null
  purchased: number | null
  percent: number | null
  unused_cost: number | null
}
export interface CommitmentReportData {
  start_date: string
  end_date: string
  sources: Array<{
    account_id: string; account_name: string; provider: string; currency: string | null
    imported_at: string | null; covered_through: string | null; scope_status: string
    outstanding_refreshes?: Array<{ period_start: string; status: string }>
    assemblies: Array<{ period_start: string; period_end_exclusive: string; assembly_id: string; covered_through: string | null }>
    coverage: Coverage; savings_plans: Utilization; reservations: Utilization
  }>
}

export function CommitmentReport({ report }: { report?: CommitmentReportData | null }) {
  const { t, i18n } = useTranslation()
  const number = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 4 })
  const percent = (n: number | null) => n === null ? '—' : `${number.format(n)}%`
  if (!report || !Array.isArray(report.sources)) return <p className="empty-state">{t('commitments.unavailable')}</p>
  return <div className="space-y-4">
    <h2 className="panel-title">{t('commitments.title')}</h2>
    <p className="panel-caption">{report.start_date} – {report.end_date} · {t('commitments.currencyBasis')}</p>
    {!report.sources.length && <p className="empty-state">{t('commitments.noAccounts')}</p>}
    {report.sources.map(s => {
      const money = (n: number | null) => n === null || !s.currency ? '—' : fmtMoney(n, s.currency, 4)
      const hours = (n: number | null) => n === null ? '—' : t('commitments.hours', { value: number.format(n) })
      return <section key={s.account_id + '/' + s.currency} className="panel space-y-3 p-4">
        <h3 className="panel-title">{s.account_name} · {providerLabel(s.provider, t)}{s.currency && ' · ' + s.currency}</h3>
        {s.imported_at && <p className="text-xs text-secondary">{t('commitments.freshness', {
          time: new Date(s.imported_at).toLocaleString(i18n.language), date: s.covered_through || '—',
        })}</p>}
        {!!s.assemblies.length && <details className="text-xs text-secondary">
          <summary className="cursor-pointer">{t('commitments.assemblies')}</summary>
          <ul>{s.assemblies.map(a => <li key={a.period_start} className="break-all">
            {a.period_start.slice(0, 7)} · {a.assembly_id}
          </li>)}</ul>
        </details>}
        {!!s.outstanding_refreshes?.length && <ul className="text-xs text-secondary">
          {s.outstanding_refreshes.map(month => <li key={month.period_start}>
            {month.period_start.slice(0, 7)} · {t('commitments.attempt_' + month.status)}
          </li>)}
        </ul>}
        {s.scope_status !== 'available' ? <p className="text-sm text-secondary">{t('commitments.' + s.scope_status)}</p> :
          <div role="region" aria-label={t('commitments.title') + ' · ' + s.account_name} tabIndex={0} className="table-scroll">
            <Table><Table.Header><Table.Row>
              {['metric','used','denominator','ratio','unused'].map(k => <Table.Head key={k}>{t('commitments.' + k)}</Table.Head>)}
            </Table.Row></Table.Header><Table.Body>
              <Table.Row>
                <Table.Cell>{t('commitments.coverage')}<p className="text-xs text-secondary">{t('commitments.coverageScope')}</p></Table.Cell>
                {s.coverage.status === 'available' ? <>
                  <Table.Cell><p>RI · {money(s.coverage.ri_covered)}</p><p>SP · {money(s.coverage.sp_covered)}</p></Table.Cell>
                  <Table.Cell>{money(s.coverage.eligible)}</Table.Cell><Table.Cell>{percent(s.coverage.percent)}</Table.Cell><Table.Cell>—</Table.Cell>
                </> : <Table.Cell colSpan={4}>{t('commitments.' + s.coverage.status)}</Table.Cell>}
              </Table.Row>
              {(['savings_plans', 'reservations'] as const).map(k => {
                const m = s[k], format = k === 'reservations' ? hours : money
                return <Table.Row key={k}>
                  <Table.Cell>{t('commitments.' + k)}<p className="text-xs text-secondary">{t('commitments.scope_' + k)}</p></Table.Cell>
                  {m.status === 'available' ? <>
                    <Table.Cell>{format(m.used)}</Table.Cell><Table.Cell>{format(m.purchased)}</Table.Cell>
                    <Table.Cell>{percent(m.percent)}</Table.Cell>
                  </> : <Table.Cell colSpan={3}>{t('commitments.' + m.status)}</Table.Cell>}
                  <Table.Cell>{money(m.unused_cost)}</Table.Cell>
                </Table.Row>
              })}
            </Table.Body></Table>
          </div>}
      </section>
    })}
  </div>
}
