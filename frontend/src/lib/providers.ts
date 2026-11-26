import type { TFunction } from 'i18next'
import i18n from '../i18n'

/**
 * Stable values accepted by account and CI forms. Imported names are resolved
 * for display only. Account names and API filter values have their own identity.
 */
export const CLOUD_PROVIDERS = ['aws', 'alibaba', 'azure', 'gcp', 'kubernetes', 'other'] as const

type ProviderKey = (typeof CLOUD_PROVIDERS)[number] | 'mock' | 'unknown'
const providerKeys = [...CLOUD_PROVIDERS, 'mock', 'unknown'] as const
const aliases = new Map<string, ProviderKey>([
  ...providerKeys.map(key => [key, key] as const),
  ['aliyun', 'alibaba'],
  ['alicloud', 'alibaba'],
  ['alibabacloud', 'alibaba'],
  ['阿里云', 'alibaba'],
  ['amazonwebservices', 'aws'],
  ['amazonwebservices(aws)', 'aws'],
  ['亚马逊云科技', 'aws'],
  ['亚马逊云科技(aws)', 'aws'],
  ['microsoftazure', 'azure'],
  ['微软azure', 'azure'],
  ['googlecloud', 'gcp'],
  ['googlecloudplatform', 'gcp'],
  ['谷歌云', 'gcp'],
  ['k8s', 'kubernetes'],
  ['mockprovider', 'mock'],
  ['模拟数据源', 'mock'],
  ['其他', 'other'],
  ['unknownprovider', 'unknown'],
  ['未知云厂商', 'unknown'],
])

export function providerKey(value: string | null | undefined): ProviderKey | undefined {
  return value ? aliases.get(value.normalize('NFKC').toLowerCase().replace(/[\s_-]+/g, '')) : undefined
}

export function providerLabel(value: string | null | undefined, t: TFunction = i18n.t): string {
  const key = providerKey(value)
  return key ? t(`providers.${key}`) : value?.trim() || '—'
}
