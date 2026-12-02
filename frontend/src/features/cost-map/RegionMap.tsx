import { Button } from '@cloudflare/kumo/components/button'
import { LocateFixed, Minus, Plus } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ComposableMap, Geographies, Geography, Marker, ZoomableGroup } from 'react-simple-maps'
import { providerChartColor } from '../../lib/chartTheme'
import { providerLabel } from '../../lib/providers'
import { locationLabel, regionKey, type LocatedRegion, type WorldGeography } from './regions'
import './regionMap.css'

const MIN_ZOOM = 0.8
const MAX_ZOOM = 8
const MARKER_SIZE = 54

function fitRegions(regions: LocatedRegion[]): { zoom: number; center: [number, number] } {
  if (regions.length === 0) return { zoom: 1, center: [0, 20] }
  const lons = regions.map(entry => entry.coordinates.lon)
  const lats = regions.map(entry => entry.coordinates.lat)
  const minLon = Math.min(...lons), maxLon = Math.max(...lons)
  const minLat = Math.min(...lats), maxLat = Math.max(...lats)
  const zFromLon = 360 / (Math.max(maxLon - minLon, 20) * 1.6)
  const zFromLat = 170 / (Math.max(maxLat - minLat, 20) * 1.6)
  return {
    zoom: Math.max(1, Math.min(6, zFromLon, zFromLat)),
    center: [(minLon + maxLon) / 2, (minLat + maxLat) / 2],
  }
}

function markerOffsets(regions: LocatedRegion[]) {
  const positions = new Map<string, LocatedRegion[]>()
  for (const entry of regions) {
    // Multiple providers and availability zones can share a chart location.
    const coordinate = `${entry.coordinates.lat.toFixed(1)},${entry.coordinates.lon.toFixed(1)}`
    const group = positions.get(coordinate) ?? []
    group.push(entry)
    positions.set(coordinate, group)
  }
  const offsets = new Map<string, [number, number]>()
  for (const group of positions.values()) {
    if (group.length < 2) continue
    const radius = Math.max(MARKER_SIZE / 2, MARKER_SIZE / (2 * Math.sin(Math.PI / group.length)))
    for (const [index, entry] of group.entries()) {
      const angle = 2 * Math.PI * index / group.length
      offsets.set(regionKey(entry), [radius * Math.cos(angle), radius * Math.sin(angle)])
    }
  }
  return offsets
}

function allowMapGesture(event: Event) {
  if (event instanceof WheelEvent) return event.ctrlKey || event.metaKey
  if (event.target instanceof Element && event.target.closest('button')) return false
  return !(event instanceof MouseEvent) || event.button === 0
}

export function RegionMap({ geography, regions, selectedKey, detailsId, onSelect }: {
  geography: WorldGeography
  regions: LocatedRegion[]
  selectedKey: string
  detailsId: string
  onSelect: (key: string, pointer: boolean) => void
}) {
  const { t, i18n } = useTranslation()
  const fit = useMemo(() => fitRegions(regions), [regions])
  const offsets = useMemo(() => markerOffsets(regions), [regions])
  const [manualView, setManualView] = useState<{ fit: typeof fit; view: typeof fit }>()
  const view = manualView?.fit === fit ? manualView.view : fit
  const maxCost = Math.max(...regions.map(entry => entry.total_cost), 1)

  function zoomBy(delta: number) {
    setManualView({ fit, view: { ...view, zoom: Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, view.zoom + delta)) } })
  }

  return (
    <div className="cost-region-map relative overflow-hidden rounded-lg bg-surface">
      <ComposableMap
        projection="geoMercator"
        projectionConfig={{ scale: 130, center: [0, 20] }}
        style={{ display: 'block', width: '100%', height: 'clamp(18rem, 43vw, 26.25rem)' }}
      >
        <ZoomableGroup
          zoom={view.zoom}
          center={view.center}
          minZoom={MIN_ZOOM}
          maxZoom={MAX_ZOOM}
          filterZoomEvent={allowMapGesture}
          onMoveEnd={({ zoom, coordinates }) => {
            if (zoom !== undefined && coordinates) setManualView({ fit, view: { zoom, center: coordinates } })
          }}
        >
          <Geographies aria-hidden="true" geography={geography}>
            {({ geographies }) => geographies.map(geo => (
              <Geography
                key={(geo as { rsmKey: string }).rsmKey}
                geography={geo}
                fill="rgb(var(--map-land))"
                stroke="rgb(var(--map-edge))"
                strokeWidth={0.5}
                style={{ default: { outline: 'none' } }}
              />
            ))}
          </Geographies>

          {regions.map(entry => {
            const key = regionKey(entry)
            const location = locationLabel(entry, i18n.language)
            const label = [location, providerLabel(entry.cloud_type, t), entry.region].filter(Boolean).join(' · ')
            const diameter = 14 + Math.sqrt(Math.max(0, entry.total_cost) / maxCost) * 26
            const [x, y] = offsets.get(key) ?? [0, 0]
            const size = MARKER_SIZE / view.zoom
            return (
              <Marker key={key} coordinates={[entry.coordinates.lon, entry.coordinates.lat]}>
                <foreignObject x={x / view.zoom - size / 2} y={y / view.zoom - size / 2} width={size} height={size}>
                  <button type="button" className="cost-region-marker" aria-label={label}
                    aria-pressed={key === selectedKey} aria-controls={detailsId} title={label}
                    onClick={event => onSelect(key, event.detail > 0)}>
                    <span style={{ width: `${diameter / MARKER_SIZE * 100}%`, backgroundColor: providerChartColor(entry.cloud_type) }} />
                  </button>
                </foreignObject>
                {key === selectedKey && (
                  <text className="cost-region-marker-label" aria-hidden="true" textAnchor="middle"
                    x={x / view.zoom} y={(y + MARKER_SIZE / 2 + 11) / view.zoom}
                    fontSize={14 / view.zoom} strokeWidth={4 / view.zoom}>{location}</text>
                )}
              </Marker>
            )
          })}
        </ZoomableGroup>
      </ComposableMap>
      <div className="absolute bottom-3 right-3 flex rounded border border-edge bg-surface shadow-sm">
        <Button variant="ghost" shape="square" type="button" onClick={() => zoomBy(-0.5)}
          aria-label={t('design.zoomOut')} title={t('design.zoomOut')}><Minus size={16} /></Button>
        <Button variant="ghost" shape="square" type="button" onClick={() => zoomBy(0.5)}
          aria-label={t('design.zoomIn')} title={t('design.zoomIn')}><Plus size={16} /></Button>
        <Button variant="ghost" shape="square" type="button" onClick={() => setManualView(undefined)}
          aria-label={t('costMap.resetFit')} title={t('costMap.resetFit')}><LocateFixed size={16} /></Button>
      </div>
    </div>
  )
}
