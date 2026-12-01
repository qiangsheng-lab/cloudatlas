import { useId } from 'react'
import { useTranslation } from 'react-i18next'

export interface RelationEvidence {
  source_key: string
  rule: string
  status: string
  first_confirmed_at?: string | null
  last_confirmed_at?: string | null
  run_id?: string | null
  generation?: number | null
}

export function RelationEvidenceList({ evidence, compact = false }: { evidence?: readonly RelationEvidence[] | null; compact?: boolean }) {
  const { t, i18n } = useTranslation()
  const title = useId()
  if (!evidence?.length) return null
  const dates = new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium', timeStyle: 'short' })
  const rows = <div className="grid gap-2 py-2">
    {evidence.map(item => {
      const family = item.source_key.split('/')[0]
      const name = t('relationEvidence.rule.' + item.rule, { defaultValue: item.rule })
      const label = t('relationEvidence.source.' + family, { defaultValue: family })
      const date = item.last_confirmed_at ? new Date(item.last_confirmed_at) : null
      return <div key={item.source_key} className="grid gap-1 border-s-2 border-edge ps-3 text-xs">
        <div className="flex flex-wrap items-center justify-between gap-1">
          <strong className="text-primary">{label}{family !== 'manual' && name && ' · ' + name}</strong>
          <span className={item.status === 'review' ? 'text-warning' : 'text-secondary'}>
            {t('relationEvidence.state.' + item.status, { defaultValue: item.status })}
          </span>
        </div>
        <div className="flex flex-wrap gap-x-1 text-secondary">
          <span>{t('relationEvidence.lastConfirmed')}</span>
          {date && Number.isFinite(date.getTime())
            ? <time dateTime={item.last_confirmed_at!}>{dates.format(date)}</time>
            : <span>{t('relationEvidence.unknownTime')}</span>}
        </div>
        {family !== 'manual' && family !== 'legacy' && <small className="break-all text-muted">{item.source_key}</small>}
      </div>
    })}
  </div>
  const heading = t('relationEvidence.title', { count: evidence.length })
  if (compact) return <details className="mt-2"><summary className="cursor-pointer text-xs font-medium">{heading}</summary>{rows}</details>
  return <section className="pt-2" aria-labelledby={title}><h4 id={title} className="text-sm font-semibold">{heading}</h4>{rows}</section>
}
