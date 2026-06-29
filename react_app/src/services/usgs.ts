export type FeedSource = 'LIVE' | 'PROXY' | 'SNAPSHOT'

export interface QuakeEvent {
  id: string
  properties: {
    mag?: number
    place?: string
  }
  geometry: {
    coordinates: [number, number, number]
  }
}

interface RawFeed {
  metadata?: { generated?: number }
  features?: unknown
}

export interface BadgeState {
  label: string
  tone: 'live' | 'warning'
}

export const USGS_URL =
  'https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary/all_day.geojson'

export const SNAPSHOT: { metadata: { generated: number }; features: QuakeEvent[] } = {
  metadata: { generated: 1775761203000 },
  features: [
    event(4.9, 'Volcano Islands, Japan region', 145.0438, 22.4034, 22.1, 'us6000snpx'),
    event(5.1, '93 km ENE of Nabire, Indonesia', 136.2579, -2.9855, 10, 'us6000snmv'),
    event(4.8, 'Reykjanes Ridge', -35.3205, 53.3923, 10, 'us6000snlc'),
    event(4.6, '130 km ESE of Bitung, Indonesia', 126.2439, 1.0797, 35, 'us6000snjj'),
  ],
}

export function normalizeUSGSFeed(feed: RawFeed, seen: Set<string>, cap: number) {
  const features = Array.isArray(feed.features) ? feed.features : []
  return features
    .filter(isQuakeEvent)
    .filter((feature) => !seen.has(feature.id))
    .sort((a, b) => (b.properties.mag ?? 0) - (a.properties.mag ?? 0))
    .slice(0, cap)
}

export function sourceBadge(source: FeedSource): BadgeState {
  if (source === 'LIVE') return { label: 'REAL DATA · USGS LIVE', tone: 'live' }
  if (source === 'PROXY') return { label: 'REAL DATA · USGS PROXY', tone: 'live' }
  return { label: 'REAL DATA · SNAPSHOT OFFLINE', tone: 'warning' }
}

export async function fetchFeed(fetcher: typeof fetch = fetch): Promise<{ data: RawFeed; source: FeedSource }> {
  try {
    const response = await fetcher(USGS_URL, { cache: 'no-store' })
    if (response.ok) return { data: await response.json(), source: 'LIVE' }
  } catch {
    // Fall through to deterministic local snapshot. The backend can add a proxy later.
  }

  return { data: SNAPSHOT, source: 'SNAPSHOT' }
}

function event(mag: number, place: string, lon: number, lat: number, depth: number, id: string): QuakeEvent {
  return { id, properties: { mag, place }, geometry: { coordinates: [lon, lat, depth] } }
}

function isQuakeEvent(value: unknown): value is QuakeEvent {
  if (!value || typeof value !== 'object') return false
  const quake = value as QuakeEvent
  return (
    typeof quake.id === 'string' &&
    typeof quake.properties === 'object' &&
    typeof quake.geometry === 'object' &&
    Array.isArray(quake.geometry.coordinates) &&
    quake.geometry.coordinates.length >= 3 &&
    quake.geometry.coordinates.every((coord) => typeof coord === 'number' && Number.isFinite(coord))
  )
}
