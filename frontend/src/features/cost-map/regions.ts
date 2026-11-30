import type { GeometryCollection, Topology } from 'topojson-specification'

export type WorldGeography = Topology<{ countries: GeometryCollection }>

export interface MapCoordinates { lat: number; lon: number }

export interface RegionExpense {
  region: string
  cloud_type: string
  total_cost: number
  resource_count: number
  pct: number
  coordinates: MapCoordinates | null
  label: string
  label_zh?: string
  location_kind?: 'region' | 'billing_area' | 'cross_region' | 'global' | 'unspecified' | 'unrecognized'
}

export type LocatedRegion = RegionExpense & { coordinates: MapCoordinates }

export function regionKey(entry: RegionExpense) {
  return JSON.stringify([entry.cloud_type, entry.region, entry.location_kind])
}

export function locationLabel(entry: RegionExpense, language: string) {
  return (language.startsWith('zh') && entry.label_zh) || entry.label || entry.region
}

export function hasMapLocation(entry: RegionExpense): entry is LocatedRegion {
  const { coordinates, location_kind, label } = entry
  // Older servers used "Unknown" at (0, 0) for rows without a geographic point.
  return (!location_kind || location_kind === 'region') && !!coordinates
    && Number.isFinite(coordinates.lat) && Math.abs(coordinates.lat) <= 90
    && Number.isFinite(coordinates.lon) && Math.abs(coordinates.lon) <= 180
    && !(label === 'Unknown' && coordinates.lat === 0 && coordinates.lon === 0)
}
