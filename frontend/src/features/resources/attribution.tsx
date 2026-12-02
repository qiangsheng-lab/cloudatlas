import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { ResourceAttribution } from './types'
export type { ResourceAttribution } from './types'
import { SelectField } from '../../components/shared/SelectField'
import { useOrgCurrency } from '../../lib/format'
import { bucketBillAmount } from '../../lib/objectStorage'
import { reportingCurrency, useFinancialAccounts, useFinancialContext } from '../workspace/financialAccounts'

export function ResourceTeam({ asset, detail = false, bucket = false }: { asset: ResourceAttribution; detail?: boolean; bucket?: boolean }) {
  const { t } = useTranslation()
  const projects = asset.project_uses ?? []
  if (projects.length) {
    const teams = [...new Set([
      ...(asset.owners ?? []).map(owner => owner.team_name),
      ...projects.map(project => project.team_name),
    ].filter(Boolean))]
    const pending = projects.some(project => !project.team_id)
    return (
      <>
        {teams.length ? teams.join(' / ') : t('attribution.pendingProjectTeam')}
        {pending && teams.length > 0 && <small className="block text-muted">{t('attribution.somePending')}</small>}
        {detail && (
          <details className="mt-2">
            <summary className="cursor-pointer text-link">{t('attribution.reviewedProjects', { count: projects.length })}</summary>
            <ul className="mt-2 space-y-2">
              {projects.map(project => (
                <li key={[project.product_id, project.application_id, project.team_id, project.team_source].join('/')}>
                  <strong>{[project.product_name, project.application_name].filter(Boolean).join(' / ')}</strong>
                  <small className="block text-muted">{project.team_name ?? t('attribution.pendingProjectTeam')}
                    {project.team_source === 'catalog' && ' · ' + t('attribution.catalogTeam')}
                  </small>
                  {project.database_names?.length ? <code className="block break-all text-xs">{project.database_names.join(' / ')}</code> : null}
                </li>
              ))}
            </ul>
          </details>
        )}
        {detail && !!asset.owners?.length && <small className="block text-muted">{t('attribution.fromService')} · {[...new Set(asset.owners.map(owner => owner.service_name))].join(' / ')}</small>}
      </>
    )
  }
  if (asset.owners?.length) {
    const teams = [...new Set(asset.owners.map(owner => owner.team_name).filter(Boolean))]
    return <>{teams.join(' / ') || t('storage.noTeam')}{detail && <small className="block text-muted">{t('attribution.fromService')} · {[...new Set(asset.owners.map(owner => owner.service_name))].join(' / ')}</small>}</>
  }
  const candidates = asset.name_teams ?? []
  if (candidates.length === 1) {
    const [m] = candidates
    return <>{m.team_name}<small className="block text-muted">{t(bucket ? 'storage.bucketNameMatch' : 'attribution.nameMatch', { token: m.token })}</small>
      {detail && <small className="block text-muted">{t('storage.catalogEvidence', { name: m.catalog_name })}</small>}</>
  }
  return <>{t(candidates.length ? 'storage.conflictingTeams' : 'storage.teamUnmapped')}
    {detail && candidates.map(m => <small className="block text-muted" key={m.team_id}>{m.team_name} · {m.token} · {m.catalog_name}</small>)}</>
}

export function billedAmount(cost: number | null | undefined, currency: string | undefined, missing: string) {
  return cost == null ? missing : bucketBillAmount(cost, currency)
}

export function useResourceScope(initialAccount = '') {
  const workspace = useFinancialContext()
  const query = useFinancialAccounts(workspace?.id)
  const preferred = useOrgCurrency()
  const [account, setAccount] = useState(initialAccount)
  const [choice, setCurrency] = useState('')
  const accounts = query.data ?? []
  const { currency, currencies } = reportingCurrency(accounts, account, choice, preferred)
  return { workspace, accounts, query, account, setAccount, currency, currencies, setCurrency }
}

export function ResourceAccountFilter({ scope }: { scope: ReturnType<typeof useResourceScope> }) {
  const { t } = useTranslation()
  if (!scope.workspace) return null
  return <>
    <SelectField label={t('storage.account')} value={scope.account} onValueChange={scope.setAccount}
      items={[{ value: '', label: t('storage.allAccounts') }, ...scope.accounts.map(a => ({ value: a.id, label: a.name }))]} />
    {!scope.account && scope.currencies.length > 1 && <SelectField label={t('ws.reportingCurrency')} value={scope.currency}
      onValueChange={scope.setCurrency} items={scope.currencies.map(value => ({ value, label: value }))} />}
  </>
}
