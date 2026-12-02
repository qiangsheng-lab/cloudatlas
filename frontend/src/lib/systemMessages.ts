import type { TFunction } from 'i18next'

const budgetProgress = /^Budget alert: (?<spent>\d+(?:\.\d+)?) spent of (?<budget>\$\d+(?:\.\d+)?) budget$/
const budgetThreshold = /^Spend (?<spent>\$\d+\.\d{2}) exceeded (?<type>absolute|percentage) alert threshold (?<threshold>\$\d+\.\d{2}) on budget (?<budget>\$\d+\.\d{2})$/

export function budgetAlertMessage(t: TFunction, message: string) {
  const progress = budgetProgress.exec(message)?.groups
  if (progress) return t('alerts.budgetProgress', progress)

  const threshold = budgetThreshold.exec(message)?.groups
  if (threshold) return t('alerts.budgetThreshold', { ...threshold, type: t(`status.${threshold.type}`) })

  return message
}

const constraintMessages = new Map([
  ['total_expense_limit', /^Monthly spend (?<actual>\$\d+\.\d{2}) exceeds limit (?<limit>\$\d+\.\d{2})$/],
  ['resource_count', /^Resource count (?<actual>\d+) exceeds limit (?<limit>\d+(?:\.\d+)?)$/],
  ['expense_anomaly', /^Yesterday spend (?<actual>\$\d+\.\d{2}) is (?<ratio>\d+\.\d)x the (?<days>\d+)-day average (?<baseline>\$\d+\.\d{2}) \(threshold (?<threshold>\d+(?:\.\d+)?)x\)$/],
  ['resource_tag_coverage', /^Tag coverage (?<actual>\d+\.\d)% is below required (?<limit>\d+)% \((?<missing>\d+) of (?<total>\d+) resources missing required tags: (?<tags>.*)\)$/s],
])

export function constraintViolationMessage(t: TFunction, type: string, message: string) {
  const values = constraintMessages.get(type)?.exec(message)?.groups
  return values ? t(`constraints.violation.${type}`, values) : message
}

const jobCopy = new Map([
  ['资源同步完成', {
    title: 'discoveryComplete',
    body: 'discoveryCounts',
    pattern: /^(?<account>.+): 发现 (?<discovered>\d+) · 新建 (?<created>\d+) · 更新 (?<updated>\d+)$/s,
  }],
  ['资源同步部分完成', {
    title: 'discoveryPartial',
    body: 'discoveryPartialCounts',
    pattern: /^(?<account>.+): 已保存 (?<total>\d+) 项资源（新增 (?<created>\d+)，更新 (?<updated>\d+)），(?<scopes>\d+) 个采集范围未完成。详见云账号同步记录。$/s,
  }],
  ['资源同步失败', { title: 'discoveryFailed' }],
  ['账单导入完成', {
    title: 'billingComplete',
    body: 'billingCounts',
    pattern: /^(?<account>.+): (?<rows>\d+) 行 · (?<days>\d+) 天$/s,
  }],
  ['账单导入失败', { title: 'billingFailed' }],
])

export function notificationCopy(t: TFunction, { kind, title, body }: { kind: string; title: string; body: string }) {
  if (kind === 'budget_alert' && title === 'Budget alert fired') {
    return { title: t('notifications.copy.budgetAlert'), body: budgetAlertMessage(t, body) }
  }
  if (kind === 'system' && title === 'Demo data ready' && body === 'A demo pool, account and 60 days of expenses have been created for you.') {
    return { title: t('notifications.copy.demoReady'), body: t('notifications.copy.demoBody') }
  }

  const copy = kind === 'sync' ? jobCopy.get(title) : undefined
  if (!copy) return { title, body }

  const values = copy.pattern?.exec(body)?.groups
  return {
    title: t(`notifications.copy.${copy.title}`),
    body: copy.body && values ? t(`notifications.copy.${copy.body}`, values) : body,
  }
}
