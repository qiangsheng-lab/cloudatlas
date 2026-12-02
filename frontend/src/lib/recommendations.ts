import type { TFunction } from 'i18next'
import en from '../i18n/locales/enRecommendationCopy'

type Finding = Extract<keyof typeof en, `recommendations.findingTitle.${string}`> extends
  `recommendations.findingTitle.${infer Name}` ? Name : never

// Existing and archived records store English engine copy. Match the known
// copy within each type so custom text and resource names remain intact.
const findings = new Map<string, readonly Finding[]>([
  ['abandoned_volume', ['abandoned_volume', 'unattached_volume', 'demo_unattached_volume']],
  ['abandoned_snapshot', ['abandoned_snapshot']],
  ['abandoned_lb', ['abandoned_lb']],
  ['abandoned_ip', ['abandoned_ip']],
  ['rightsizing_instance', ['rightsizing_instance', 'demo_rightsizing_instance']],
  ['s3_intelligent_tiering', ['billed_tiering', 's3_intelligent_tiering']],
  ['inactive_iam_user', ['inactive_iam_user']],
  ['reserved_instance', ['reserved_instance']],
  ['abandoned_s3_bucket', ['billed_bucket', 'abandoned_s3_bucket']],
  ['instance_for_shutdown', ['instance_for_shutdown']],
  ['rightsizing_rds', ['billed_rds', 'rightsizing_rds']],
  ['savings_plan_opportunity', ['savings_plan_opportunity']],
  ['abandoned_image', ['abandoned_image']],
  ['abandoned_kinesis_stream', ['abandoned_kinesis_stream']],
  ['instance_in_stopped_state', ['instance_in_stopped_state']],
  ['instance_generation_upgrade', ['instance_generation_upgrade']],
  ['obsolete_snapshot_chain', ['obsolete_snapshot_chain']],
  ['snapshot_with_non_used_image', ['snapshot_with_non_used_image']],
  ['insecure_security_group', ['insecure_security_group']],
  ['s3_public_bucket', ['s3_public_bucket']],
  ['inactive_user', ['inactive_user']],
  ['inactive_console_user', ['inactive_console_user']],
  ['instance_subscription', ['instance_subscription']],
  ['short_living_instance', ['short_living_instance']],
  ['abandoned_instance', ['abandoned_instance', 'possibly_idle_instance']],
])

const legacyTitles: Partial<Record<Finding, readonly string[]>> = {
  abandoned_s3_bucket: ['Abandoned S3 Bucket'],
  s3_intelligent_tiering: ['Enable S3 Intelligent-Tiering'],
  s3_public_bucket: ['Public S3 Bucket'],
}

const legacyDescriptions: Partial<Record<Finding, string>> = {
  abandoned_s3_bucket: 'S3 bucket has minimal activity — consider archiving or deleting',
  s3_intelligent_tiering: 'Enable Intelligent-Tiering to automatically move data to lower-cost tiers',
}

const demoDescriptions = new Map([
  ['abandoned_instance', {
    key: 'demo_idle_instance',
    template: /^Instance (?<resource>\S+) has CPU usage below 5% and network below 1000bps for 7\+ days\.$/,
  }],
  ['abandoned_volume', {
    key: 'demo_unattached_volume',
    template: /^Volume (?<resource>\S+) \((?<size>\d+) GB\) has been detached for (?<days>\d+) days\.$/,
  }],
  ['rightsizing_instance', {
    key: 'demo_rightsizing_instance',
    template: /^Instance consistently uses <10% CPU\. Downsize from (?<current>\S+) to (?<target>\S+)\.$/,
  }],
])

export function recommendationType(t: TFunction, type: string) {
  return t(`recType.${type}`, { defaultValue: type })
}

export function recommendationTitle(t: TFunction, rec: { rec_type: string; title: string }) {
  const separator = rec.title.indexOf(': ')
  if (separator < 0) return rec.title

  const prefix = rec.title.slice(0, separator)
  const finding = findings.get(rec.rec_type)?.find(key =>
    en[`recommendations.findingTitle.${key}`] === prefix || legacyTitles[key]?.includes(prefix),
  )
  if (!finding) return rec.title

  return t('recommendations.titleWithResource', {
    title: t(`recommendations.findingTitle.${finding}`),
    resource: rec.title.slice(separator + 2),
  })
}

export function recommendationDescription(t: TFunction, rec: { rec_type: string; description?: string | null }) {
  const original = rec.description
  if (!original) return original

  const finding = findings.get(rec.rec_type)?.find(key =>
    en[`recommendations.findingDescription.${key}`] === original || legacyDescriptions[key] === original,
  )
  if (finding) return t(`recommendations.findingDescription.${finding}`)

  const demo = demoDescriptions.get(rec.rec_type)
  const values = demo?.template.exec(original)?.groups
  return demo && values ? t(`recommendations.findingDescription.${demo.key}`, values) : original
}
