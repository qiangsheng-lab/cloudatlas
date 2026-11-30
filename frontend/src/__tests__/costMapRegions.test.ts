import { describe, expect, it } from 'vitest'
import { hasMapLocation, locationLabel, regionKey, type RegionExpense } from '../features/cost-map/regions'

const hongKong: RegionExpense = {
  cloud_type: 'alibaba', region: 'cn-hongkong', total_cost: 12, resource_count: 2, pct: 80,
  label: 'Hong Kong', label_zh: '中国香港', location_kind: 'region', coordinates: { lat: 22.32, lon: 114.17 },
}

describe('cost map locations', () => {
  it('uses translated place names and keeps the provider and billing-area identity', () => {
    expect(locationLabel(hongKong, 'zh-CN')).toBe('中国香港')
    expect(locationLabel(hongKong, 'en')).toBe('Hong Kong')
    expect(locationLabel({ ...hongKong, label_zh: undefined }, 'zh')).toBe('Hong Kong')
    expect(hasMapLocation(hongKong)).toBe(true)
    expect(regionKey(hongKong)).not.toBe(regionKey({ ...hongKong, cloud_type: 'aws' }))
    const area = { ...hongKong, region: 'NA', location_kind: 'billing_area' } as const
    expect(regionKey(area)).not.toBe(regionKey({ ...area, location_kind: 'unrecognized' }))
  })

  it('keeps non-geographic and invalid rows off the map', () => {
    for (const kind of ['billing_area', 'global', 'unspecified', 'cross_region', 'unrecognized'] as const) {
      expect(hasMapLocation({ ...hongKong, location_kind: kind })).toBe(false)
    }
    expect(hasMapLocation({ ...hongKong, coordinates: null })).toBe(false)
    expect(hasMapLocation({ ...hongKong, coordinates: { lat: 91, lon: 0 } })).toBe(false)
    expect(hasMapLocation({ ...hongKong, coordinates: { lat: 0, lon: NaN } })).toBe(false)
    const legacy = { ...hongKong, location_kind: undefined, coordinates: { lat: 0, lon: 0 } }
    expect(hasMapLocation({ ...legacy, label: 'Unknown' })).toBe(false)
    expect(hasMapLocation({ ...legacy, label: 'Known point at origin' })).toBe(true)
  })
})
