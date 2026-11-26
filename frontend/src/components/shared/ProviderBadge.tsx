import { Badge, type BadgeVariant } from '@cloudflare/kumo/components/badge'
import { useTranslation } from 'react-i18next'
import { providerKey, providerLabel } from '../../lib/providers'

const variants: Record<string, BadgeVariant> = {
  aws: 'warning',
  alibaba: 'warning',
  azure: 'info',
  gcp: 'red',
  kubernetes: 'info',
}

export function ProviderBadge({ provider }: { provider: string | null | undefined }) {
  const { t } = useTranslation()
  return (
    <Badge variant={variants[providerKey(provider) ?? ''] ?? 'secondary'} className="normal-case whitespace-nowrap">
      {providerLabel(provider, t)}
    </Badge>
  )
}
