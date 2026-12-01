import { Link, useSearchParams } from 'react-router-dom'
import { Workflow } from 'lucide-react'
import { useTranslation } from 'react-i18next'

export function ImpactLink({
  orgId,
  id,
  name,
  compact = false,
  networkMode,
  showName,
}: {
  orgId: string
  id: string
  name: string
  networkMode?: 'forwarding'
  showName?: boolean
  compact?: boolean
}) {
  const { t } = useTranslation()
  const [params] = useSearchParams()
  const mode = networkMode ?? params.get('network_mode')
  const query = new URLSearchParams({ci:id,org:orgId,panel:'impact'})
  if(mode==='forwarding') query.set('network_mode',mode)
  for(const key of ['direction','hops']) { const value=params.get(key); if(value) query.set(key,value) }
  return (
    <Link
      className="text-link shrink-0"
      to={'/cmdb?' + query}
      state={{ cmdbReturn: true, orgId }}
      aria-label={t('business.impactFor', { name })}
    >
      {showName ? name : compact ? <Workflow size={14} aria-hidden /> : t('business.impact')}
    </Link>
  )
}
