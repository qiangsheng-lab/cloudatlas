import { describe, it, expect, beforeEach } from 'vitest'
import i18n, { getStoredLanguage, setStoredLanguage, isSupportedLanguage } from '../i18n'
import en, { workspace as enWorkspace } from '../i18n/locales/en'
import zh, { workspace as zhWorkspace } from '../i18n/locales/zh'
import enShell from '../i18n/locales/enShell'
import zhShell from '../i18n/locales/zhShell'
import { recommendationDescription, recommendationTitle, recommendationType } from '../lib/recommendations'
import { budgetAlertMessage, notificationCopy } from '../lib/systemMessages'

describe('i18n', () => {
  beforeEach(() => {
    window.localStorage.clear()
  })

  it('en and zh locales have identical key sets', () => {
    const enKeys = Object.keys(en).sort()
    const zhKeys = Object.keys(zh).sort()
    expect(zhKeys).toEqual(enKeys)
    expect(enKeys.length).toBeGreaterThan(100)
  })

  it('every translation value is non-empty in both locales', () => {
    for (const [key, value] of Object.entries(en)) {
      expect(value.trim().length, `en:${key}`).toBeGreaterThan(0)
    }
    for (const [key, value] of Object.entries(zh)) {
      expect(value.trim().length, `zh:${key}`).toBeGreaterThan(0)
    }
  })

  it('keeps the shell and workspace catalogs disjoint in both languages', () => {
    expect(Object.keys(enShell).sort()).toEqual(Object.keys(zhShell).sort())
    expect(Object.keys(enShell).filter(key => key in enWorkspace)).toEqual([])
    expect(Object.keys(zhShell).filter(key => key in zhWorkspace)).toEqual([])
  })

  it('resolves English by default', () => {
    expect(i18n.t('nav.dashboard')).toBe('Dashboard')
    expect(i18n.t('nav.expenses')).toBe('Cost Explorer')
    expect(i18n.t('common.logout')).toBe('Logout')
  })

  it('resolves Chinese after switching language', async () => {
    await i18n.changeLanguage('zh')
    expect(i18n.t('nav.dashboard')).toBe('仪表盘')
    expect(i18n.t('nav.expenses')).toBe('成本浏览器')
    expect(i18n.t('common.logout')).toBe('退出登录')
    expect(i18n.t('login.signIn')).toBe('登录')
    // restore for other tests
    await i18n.changeLanguage('en')
  })

  it('persists language preference to localStorage', () => {
    expect(getStoredLanguage()).toBe('en')
    setStoredLanguage('zh')
    expect(getStoredLanguage()).toBe('zh')
    expect(window.localStorage.getItem('cloudatlas-language')).toBe('zh')
    setStoredLanguage('en')
  })

  it('guards unsupported languages', () => {
    expect(isSupportedLanguage('en')).toBe(true)
    expect(isSupportedLanguage('zh')).toBe(true)
    expect(isSupportedLanguage('fr')).toBe(false)
    expect(isSupportedLanguage(null)).toBe(false)
  })

  it('syncs the html lang attribute', async () => {
    document.documentElement.lang = ''
    await i18n.changeLanguage('zh')
    expect(document.documentElement.lang).toBe('zh')
    await i18n.changeLanguage('en')
    expect(document.documentElement.lang).toBe('en')
  })

  it('localizes generated recommendation copy and preserves the exact resource name', () => {
    const record = {
      rec_type: 'abandoned_instance',
      title: 'Possibly idle instance: prod: API Server',
      description: 'Instance cost is very low — may be stopped but still allocated',
    }
    const chinese = i18n.getFixedT('zh')
    expect(recommendationTitle(chinese, record)).toBe('可能闲置的实例 · prod: API Server')
    expect(recommendationDescription(chinese, record)).toBe('该实例的成本很低，可能已停止但仍占用资源。')
    expect(recommendationTitle(i18n.getFixedT('en'), record)).toBe('Possibly idle instance · prod: API Server')
    expect(recommendationType(chinese, 'abandoned_kinesis_stream')).toBe('闲置 Kinesis 流')
  })

  it('localizes saved demo evidence and preserves unrecognized recommendation text', () => {
    const t = i18n.getFixedT('zh')
    const record = {
      rec_type: 'abandoned_volume',
      title: 'Unattached volume: orphan-volume',
      description: 'Volume vol-123 (200 GB) has been detached for 14 days.',
    }
    expect(recommendationTitle(t, record)).toBe('未挂载云盘 · orphan-volume')
    expect(recommendationDescription(t, record)).toBe('云盘 vol-123（200 GB）已卸载 14 天。')
    expect(recommendationTitle(t, { ...record, title: 'Custom review: prod' })).toBe('Custom review: prod')
    expect(recommendationDescription(t, { ...record, description: 'Review with the storage team.' })).toBe('Review with the storage team.')
  })

  it('localizes saved notification summaries and preserves provider diagnostic text', () => {
    const english = i18n.getFixedT('en')
    const chinese = i18n.getFixedT('zh')
    expect(notificationCopy(english, {
      kind: 'sync', title: '资源同步完成', body: 'prod: east: 发现 5 · 新建 2 · 更新 1',
    })).toEqual({ title: 'Resource sync completed', body: 'prod: east: 5 discovered · 2 created · 1 updated' })
    expect(notificationCopy(english, {
      kind: 'sync', title: '资源同步失败', body: 'prod: provider error 403',
    })).toEqual({ title: 'Resource sync failed', body: 'prod: provider error 403' })
    expect(budgetAlertMessage(chinese, 'Spend $195.00 exceeded absolute alert threshold $180.00 on budget $200.00')).toBe(
      '实际支出 $195.00 超过预算 $200.00 的绝对值告警阈值 $180.00',
    )
  })
})
