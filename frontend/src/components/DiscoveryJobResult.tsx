import { useTranslation } from 'react-i18next'
import type { AccountJob } from '../types'

export default function DiscoveryJobResult({ job }: { job: AccountJob }) {
  const { t } = useTranslation()
  const sources = (job.result?.incomplete_sources ?? []).filter(source => !job.error_message?.includes(source))
  return <div className="space-y-1 text-xs text-secondary">
    {job.resources_discovered != null && <p>{t('jobs.discoveredCount', { count: job.resources_discovered })}</p>}
    {job.issue && <p>{t('collection.issue.'+job.issue)}</p>}
    {typeof job.result?.incomplete_source_count === 'number' && job.result.incomplete_source_count>0 && <p>{t('collection.incomplete',{count:job.result.incomplete_source_count})}</p>}
    {job.error_message && <p className="whitespace-pre-line break-words">{job.error_message}</p>}
    {sources.length > 0 && <ul className="list-disc pl-5">{sources.map(source => <li key={source}>{source}</li>)}</ul>}
  </div>
}
