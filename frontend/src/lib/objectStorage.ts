import i18n from '../i18n'
import { fmtMoney } from './format'
import { providerLabel } from './providers'

// Display names only. Billing keys, identifiers, drill-down filters and bucket names
// retain the exact values supplied by the provider.
const serviceProviders = new Map<string, string>([
  ['s3', 'aws'], ['amazon s3', 'aws'], ['aws s3', 'aws'], ['amazon simple storage service', 'aws'],
  ['oss', 'alibaba'], ['aliyun oss', 'alibaba'], ['alibaba cloud oss', 'alibaba'], ['对象存储 oss', 'alibaba'],
])

export function cloudServiceLabel(value: string | null | undefined): string {
  if (!value) return '—'
  const key = value.trim().toLowerCase()
  const provider = serviceProviders.get(key)
  if (provider) return `${i18n.t('nav.objectStorage')} · ${providerLabel(provider)}`
  if (key === 'object storage' || key === '对象存储') return i18n.t('nav.objectStorage')
  return value
}

/** Preserve the ledger's precision for small metered charges and credits. */
export function bucketBillAmount(value: number, currency?: string): string {
  return fmtMoney(value, currency, value !== 0 && Math.abs(value) < 0.01 ? 6 : 2)
}
