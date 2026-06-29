import { clamp } from './coordinates'

export const ATLAS_ENERGY_VISUAL_POLICY = {
  renderSeismicEvents: false,
  renderProviderPackets: false,
} as const

const DEG_TO_RAD = Math.PI / 180
const MIN_RELAY_MIRRORS = 6
const MAX_RELAY_MIRRORS = 28
const RADIANS_PER_RELAY_MIRROR = 0.105
const BEAM_ENDPOINT_RADIUS_SCALE = 1.062
const RELAY_BASE_RADIUS_SCALE = 1.52
const RELAY_POWER_RADIUS_SCALE = 0.14
const RELAY_MIDDLE_LIFT_SCALE = 0.14
const RELAY_MIDDLE_POWER_LIFT_SCALE = 0.08
const STATIC_MIRROR_SATELLITE_COUNT = 34
const RELAY_CONSTELLATION_SHELL_COUNT = 36
const RELAY_CONSTELLATION_SHELL_ALT_KM = 720
const RELAY_CONSTELLATION_NEIGHBOUR_LINKS = 2
const RELAY_HIGHLIGHT_RADIANS = 0.42
const BLOCKED_CLOUD_COVER_PCT = 80
const DEGRADED_CLOUD_COVER_PCT = 30
const ENERGY_DEAL_INACTIVE_STATUSES = new Set([
  'cancelled',
  'canceled',
  'closed',
  'complete',
  'completed',
  'expired',
  'idle',
  'inactive',
  'offline',
  'stopped',
])

export interface EnergyRouteVisualInput {
  source_name?: string
  lat?: number
  lon?: number
  simulation_transferable_gw?: number
  receiver?: {
    name?: string
    lat?: number
    lon?: number
  }
}

export interface EnergyDealEndpoint {
  name?: string
  lat: number
  lon: number
}

export interface EnergyDealCloudCoverTelemetry {
  source_pct?: number
  receiver_pct?: number
  tx_pct?: number
  rx_pct?: number
  cloud_tx_pct?: number
  cloud_rx_pct?: number
  max_pct?: number
  clear?: boolean
  blocked?: boolean
}

export type EnergyDealCloudCover = number | EnergyDealCloudCoverTelemetry

export interface ActiveEnergyDealVisualInput {
  route_id?: string
  source?: Partial<EnergyDealEndpoint>
  receiver?: Partial<EnergyDealEndpoint>
  delivered_mw?: number
  status?: string
  cloud_cover?: EnergyDealCloudCover
}

export interface ActiveEnergyDeal extends ActiveEnergyDealVisualInput {
  route_id: string
  source: EnergyDealEndpoint
  receiver: EnergyDealEndpoint
  delivered_mw: number
  status: string
  cloud_cover: EnergyDealCloudCover
}

export type EnergyDealBeamRoutePointRole = 'source' | 'relay' | 'receiver'

export interface EnergyDealBeamRoutePoint {
  role: EnergyDealBeamRoutePointRole
  lat: number
  lon: number
  radiusScale: number
  relayIndex?: number
}

export interface EnergyDealBeamRouteLeg {
  from: EnergyDealBeamRoutePoint
  to: EnergyDealBeamRoutePoint
}

export interface EnergyDealBeamRoute {
  points: EnergyDealBeamRoutePoint[]
  legs: EnergyDealBeamRouteLeg[]
}

export interface StaticMirrorSatelliteVisual {
  lat: number
  lon: number
  alt: number
  color: number
  scale: number
}

export interface RelayConstellationNode {
  index: number
  lat: number
  lon: number
  alt: number
  color: number
  scale: number
}

export interface RelayConstellationLink {
  from: number
  to: number
}

export interface RelayConstellationShell {
  nodes: RelayConstellationNode[]
  links: RelayConstellationLink[]
}

export type EnergyDealVisualTone = 'clear' | 'degraded' | 'blocked'

export interface EnergyDealVisualState {
  tone: EnergyDealVisualTone
  color: number
  beamOpacity: number
  pulseOpacity: number
  endpointOpacity: number
  mirrorOpacity: number
  pulseScale: number
}

export function selectRenderableEnergyRoutes<T extends EnergyRouteVisualInput>(routes: readonly T[]) {
  const renderable: T[] = []
  for (const route of routes) {
    if (isRenderableEnergyRoute(route)) renderable.push(route)
  }

  return renderable.sort((a, b) => (b.simulation_transferable_gw ?? 0) - (a.simulation_transferable_gw ?? 0))
}

export function selectRenderableActiveEnergyDeals(deals: readonly ActiveEnergyDealVisualInput[]) {
  const renderable: ActiveEnergyDeal[] = []
  for (const deal of deals) {
    if (isRenderableActiveEnergyDeal(deal)) renderable.push(deal)
  }

  return renderable.sort((a, b) => (b.delivered_mw ?? 0) - (a.delivered_mw ?? 0))
}

export interface EnergyGroundVisualScale {
  sourcePadRadius: number
  sourceRingInnerRadius: number
  sourceRingOuterRadius: number
  sourcePanelWidth: number
  sourcePanelHeight: number
  receiverPadRadius: number
  receiverRingInnerRadius: number
  receiverRingOuterRadius: number
  receiverBlockDepth: number
  receiverBlockHeight: number
  receiverCoreWidth: number
  beamRadius: number
  mirrorScale: number
}

export function isRenderableEnergyRoute(route: EnergyRouteVisualInput) {
  return hasText(route.source_name)
    && Number.isFinite(route.lat)
    && Number.isFinite(route.lon)
    && hasText(route.receiver?.name)
    && Number.isFinite(route.receiver?.lat)
    && Number.isFinite(route.receiver?.lon)
}

export function isRenderableActiveEnergyDeal(deal: ActiveEnergyDealVisualInput): deal is ActiveEnergyDeal {
  return hasText(deal.route_id)
    && Number.isFinite(deal.source?.lat)
    && Number.isFinite(deal.source?.lon)
    && Number.isFinite(deal.receiver?.lat)
    && Number.isFinite(deal.receiver?.lon)
    && Number.isFinite(deal.delivered_mw)
    && (deal.delivered_mw ?? -1) >= 0
    && isActiveEnergyDealStatus(deal.status)
    && hasEnergyDealCloudCover(deal.cloud_cover)
}

export function energyDealDeliveredPower(deliveredMw: number) {
  const normalized = Number.isFinite(deliveredMw) ? deliveredMw / 800 : 0
  return clamp(normalized, 0.08, 1)
}

export function energyDealCloudCoverPercent(cloudCover: EnergyDealCloudCover | undefined) {
  if (Number.isFinite(cloudCover)) return clamp(cloudCover as number, 0, 100)
  if (!cloudCover || typeof cloudCover !== 'object') return null

  const values = [
    cloudCover.max_pct,
    cloudCover.source_pct,
    cloudCover.receiver_pct,
    cloudCover.tx_pct,
    cloudCover.rx_pct,
    cloudCover.cloud_tx_pct,
    cloudCover.cloud_rx_pct,
  ].filter(Number.isFinite) as number[]
  if (!values.length) return null
  return clamp(Math.max(...values), 0, 100)
}

export function energyDealVisualState(deal: ActiveEnergyDealVisualInput): EnergyDealVisualState {
  const status = normalizeEnergyDealStatus(deal.status)
  const cloudCover = energyDealCloudCoverPercent(deal.cloud_cover)
  const deliveredMw = Number.isFinite(deal.delivered_mw) ? Math.max(0, deal.delivered_mw ?? 0) : 0
  const blocked = status.includes('blocked')
    || status.includes('blocked_by_cloud')
    || energyDealCloudCoverBlocked(deal.cloud_cover)
    || (cloudCover ?? 0) >= BLOCKED_CLOUD_COVER_PCT
  const degraded = !blocked && (
    status.includes('degraded')
    || status.includes('cloud')
    || (cloudCover ?? 0) >= DEGRADED_CLOUD_COVER_PCT
  )
  const power = energyDealDeliveredPower(deliveredMw)

  if (blocked) {
    return {
      tone: 'blocked',
      color: 0xff4d5e,
      beamOpacity: 0.12 + power * 0.08,
      pulseOpacity: 0.36 + power * 0.14,
      endpointOpacity: 0.34,
      mirrorOpacity: 0.28,
      pulseScale: 0.92,
    }
  }

  if (degraded) {
    return {
      tone: 'degraded',
      color: 0xffb454,
      beamOpacity: 0.26 + power * 0.14,
      pulseOpacity: 0.56 + power * 0.24,
      endpointOpacity: 0.58,
      mirrorOpacity: 0.46,
      pulseScale: 1,
    }
  }

  return {
    tone: 'clear',
    color: deliveredMw >= 500 ? 0x4ce08a : 0x35e0d8,
    beamOpacity: 0.44 + power * 0.24,
    pulseOpacity: 0.78 + power * 0.22,
    endpointOpacity: 0.78,
    mirrorOpacity: 0.62,
    pulseScale: 1.18,
  }
}

export function buildEnergyDealBeamRoute(
  source: EnergyDealEndpoint,
  receiver: EnergyDealEndpoint,
  power: number,
): EnergyDealBeamRoute {
  const normalizedPower = clamp(Number.isFinite(power) ? power : 0, 0, 1)
  const points: EnergyDealBeamRoutePoint[] = [
    {
      role: 'source',
      lat: source.lat,
      lon: source.lon,
      radiusScale: BEAM_ENDPOINT_RADIUS_SCALE,
    },
  ]

  if (
    Number.isFinite(source.lat)
    && Number.isFinite(source.lon)
    && Number.isFinite(receiver.lat)
    && Number.isFinite(receiver.lon)
  ) {
    const sourceDirection = unitVectorFromLatLon(source.lat, source.lon)
    const receiverDirection = unitVectorFromLatLon(receiver.lat, receiver.lon)
    const relayCount = energyRelayMirrorCount(source.lat, source.lon, receiver.lat, receiver.lon)
    const baseRadiusScale = RELAY_BASE_RADIUS_SCALE + normalizedPower * RELAY_POWER_RADIUS_SCALE
    const middleLiftScale = RELAY_MIDDLE_LIFT_SCALE + normalizedPower * RELAY_MIDDLE_POWER_LIFT_SCALE

    for (let i = 1; i <= relayCount; i += 1) {
      const t = i / (relayCount + 1)
      const coords = latLonFromUnitVector(slerpUnitVectors(sourceDirection, receiverDirection, t))
      points.push({
        role: 'relay',
        lat: coords.lat,
        lon: coords.lon,
        radiusScale: baseRadiusScale + Math.sin(Math.PI * t) * middleLiftScale,
        relayIndex: i,
      })
    }
  }

  points.push({
    role: 'receiver',
    lat: receiver.lat,
    lon: receiver.lon,
    radiusScale: BEAM_ENDPOINT_RADIUS_SCALE,
  })

  return {
    points,
    legs: points.slice(0, -1).map((point, index) => ({
      from: point,
      to: points[index + 1],
    })),
  }
}

export function buildStaticMirrorSatelliteFleet(count = STATIC_MIRROR_SATELLITE_COUNT) {
  const fleetSize = Math.max(0, Math.floor(count))
  const goldenAngle = 137.508
  const fleet: StaticMirrorSatelliteVisual[] = []

  for (let i = 0; i < fleetSize; i += 1) {
    const normalized = (i + 0.5) / fleetSize
    fleet.push({
      lat: Math.sin((normalized - 0.5) * Math.PI) * 58,
      lon: ((i * goldenAngle + 24 + 540) % 360) - 180,
      alt: 680 + (i % 9) * 48,
      color: i % 3 === 0 ? 0xcffefa : 0xb6d7ff,
      scale: 0.58 + (i % 5) * 0.04,
    })
  }

  return fleet
}

/**
 * Standing infrastructure: a permanent shell of mirror-relay satellites
 * distributed across the globe via a Fibonacci sphere, plus a faint
 * nearest-neighbour mesh so the constellation reads as connected
 * infrastructure even when no beam route is active. Deterministic so the
 * shell never flickers between renders. Distinct from the route-driven
 * `buildStaticMirrorSatelliteFleet`.
 */
export function buildRelayConstellationShell(
  count = RELAY_CONSTELLATION_SHELL_COUNT,
  neighbourLinks = RELAY_CONSTELLATION_NEIGHBOUR_LINKS,
): RelayConstellationShell {
  const shellSize = Math.max(0, Math.floor(count))
  const goldenAngle = 137.508
  const nodes: RelayConstellationNode[] = []

  for (let i = 0; i < shellSize; i += 1) {
    // Fibonacci sphere: even latitude bands, golden-angle longitude spread.
    const normalized = (i + 0.5) / shellSize
    const lat = Math.asin(clamp(2 * normalized - 1, -1, 1)) / DEG_TO_RAD
    const lon = ((i * goldenAngle + 540) % 360) - 180
    nodes.push({
      index: i,
      lat,
      lon,
      alt: RELAY_CONSTELLATION_SHELL_ALT_KM + (i % 6) * 26,
      color: i % 4 === 0 ? 0xcffefa : 0x9fc4ff,
      scale: 0.46 + (i % 5) * 0.03,
    })
  }

  const links = buildRelayConstellationLinks(nodes, neighbourLinks)
  return { nodes, links }
}

function buildRelayConstellationLinks(
  nodes: readonly RelayConstellationNode[],
  neighbourLinks: number,
): RelayConstellationLink[] {
  const linkCount = Math.max(0, Math.floor(neighbourLinks))
  if (linkCount === 0 || nodes.length < 2) return []

  const vectors = nodes.map((node) => unitVectorFromLatLon(node.lat, node.lon))
  const seen = new Set<string>()
  const links: RelayConstellationLink[] = []

  for (let i = 0; i < nodes.length; i += 1) {
    const neighbours = nodes
      .map((_, j) => ({ index: j, dot: j === i ? -2 : dotVector(vectors[i], vectors[j]) }))
      .filter((entry) => entry.index !== i)
      .sort((a, b) => b.dot - a.dot)
      .slice(0, linkCount)

    for (const neighbour of neighbours) {
      const from = Math.min(i, neighbour.index)
      const to = Math.max(i, neighbour.index)
      const key = `${from}-${to}`
      if (seen.has(key)) continue
      seen.add(key)
      links.push({ from, to })
    }
  }

  return links
}

/**
 * Returns the set of shell node indices that sit close to an active beam
 * route (its source, receiver, or any relay waypoint) so the scene can
 * brighten them over the dim standing shell.
 */
export function relayConstellationHighlightIndices(
  shell: RelayConstellationShell,
  routePoints: ReadonlyArray<{ lat: number; lon: number }>,
): Set<number> {
  const highlighted = new Set<number>()
  if (!routePoints.length || !shell.nodes.length) return highlighted

  const routeVectors = routePoints
    .filter((point) => Number.isFinite(point.lat) && Number.isFinite(point.lon))
    .map((point) => unitVectorFromLatLon(point.lat, point.lon))
  if (!routeVectors.length) return highlighted

  const cosThreshold = Math.cos(RELAY_HIGHLIGHT_RADIANS)
  for (const node of shell.nodes) {
    const nodeVector = unitVectorFromLatLon(node.lat, node.lon)
    for (const routeVector of routeVectors) {
      if (dotVector(nodeVector, routeVector) >= cosThreshold) {
        highlighted.add(node.index)
        break
      }
    }
  }

  return highlighted
}

export function energyGroundVisualScale(power: number): EnergyGroundVisualScale {
  const normalized = clamp(Number.isFinite(power) ? power : 0, 0, 1)
  return {
    sourcePadRadius: 0.34 + normalized * 0.12,
    sourceRingInnerRadius: 0.17 + normalized * 0.04,
    sourceRingOuterRadius: 0.42 + normalized * 0.1,
    sourcePanelWidth: 0.2 + normalized * 0.08,
    sourcePanelHeight: 0.12 + normalized * 0.04,
    receiverPadRadius: 0.36 + normalized * 0.14,
    receiverRingInnerRadius: 0.42 + normalized * 0.08,
    receiverRingOuterRadius: 0.5 + normalized * 0.1,
    receiverBlockDepth: 0.12 + normalized * 0.05,
    receiverBlockHeight: 0.14 + normalized * 0.06,
    receiverCoreWidth: 0.42 + normalized * 0.14,
    beamRadius: 0.3 + normalized * 0.22,
    mirrorScale: 0.48 + normalized * 0.16,
  }
}

export function energyRelayMirrorCount(
  sourceLat: number,
  sourceLon: number,
  receiverLat: number,
  receiverLon: number,
) {
  const angle = energyRouteCentralAngleRadians(sourceLat, sourceLon, receiverLat, receiverLon)
  if (!Number.isFinite(angle)) return MIN_RELAY_MIRRORS
  return clamp(Math.ceil(angle / RADIANS_PER_RELAY_MIRROR), MIN_RELAY_MIRRORS, MAX_RELAY_MIRRORS)
}

function energyRouteCentralAngleRadians(
  sourceLat: number,
  sourceLon: number,
  receiverLat: number,
  receiverLon: number,
) {
  if (
    !Number.isFinite(sourceLat)
    || !Number.isFinite(sourceLon)
    || !Number.isFinite(receiverLat)
    || !Number.isFinite(receiverLon)
  ) {
    return Number.NaN
  }

  const sourcePhi = sourceLat * DEG_TO_RAD
  const receiverPhi = receiverLat * DEG_TO_RAD
  const deltaLambda = (receiverLon - sourceLon) * DEG_TO_RAD
  const cosine = Math.sin(sourcePhi) * Math.sin(receiverPhi)
    + Math.cos(sourcePhi) * Math.cos(receiverPhi) * Math.cos(deltaLambda)

  return Math.acos(clamp(cosine, -1, 1))
}

interface UnitVector {
  x: number
  y: number
  z: number
}

function unitVectorFromLatLon(lat: number, lon: number): UnitVector {
  const latRad = lat * DEG_TO_RAD
  const lonRad = lon * DEG_TO_RAD
  const cosLat = Math.cos(latRad)
  return {
    x: cosLat * Math.cos(lonRad),
    y: Math.sin(latRad),
    z: -cosLat * Math.sin(lonRad),
  }
}

function latLonFromUnitVector(vector: UnitVector) {
  const normalized = normalizeVector(vector)
  return {
    lat: Math.asin(clamp(normalized.y, -1, 1)) / DEG_TO_RAD,
    lon: normalizeLongitude(Math.atan2(-normalized.z, normalized.x) / DEG_TO_RAD),
  }
}

function slerpUnitVectors(a: UnitVector, b: UnitVector, t: number): UnitVector {
  const dot = clamp(dotVector(a, b), -1, 1)
  if (dot < -0.98) {
    const axis = stableOrthogonalVector(a)
    return normalizeVector({
      x: a.x * Math.cos(Math.PI * t) + axis.x * Math.sin(Math.PI * t),
      y: a.y * Math.cos(Math.PI * t) + axis.y * Math.sin(Math.PI * t),
      z: a.z * Math.cos(Math.PI * t) + axis.z * Math.sin(Math.PI * t),
    })
  }

  const theta = Math.acos(dot)
  const sinTheta = Math.sin(theta)
  if (sinTheta < 0.001) {
    return normalizeVector({
      x: a.x + (b.x - a.x) * t,
      y: a.y + (b.y - a.y) * t,
      z: a.z + (b.z - a.z) * t,
    })
  }

  const sourceScale = Math.sin((1 - t) * theta) / sinTheta
  const receiverScale = Math.sin(t * theta) / sinTheta
  return normalizeVector({
    x: a.x * sourceScale + b.x * receiverScale,
    y: a.y * sourceScale + b.y * receiverScale,
    z: a.z * sourceScale + b.z * receiverScale,
  })
}

function stableOrthogonalVector(vector: UnitVector) {
  const reference = Math.abs(vector.y) > 0.86
    ? { x: 1, y: 0, z: 0 }
    : { x: 0, y: 1, z: 0 }
  return normalizeVector(crossVector(reference, vector))
}

function normalizeVector(vector: UnitVector): UnitVector {
  const length = Math.hypot(vector.x, vector.y, vector.z)
  if (length === 0) return { x: 1, y: 0, z: 0 }
  return {
    x: vector.x / length,
    y: vector.y / length,
    z: vector.z / length,
  }
}

function dotVector(a: UnitVector, b: UnitVector) {
  return a.x * b.x + a.y * b.y + a.z * b.z
}

function crossVector(a: UnitVector, b: UnitVector): UnitVector {
  return {
    x: a.y * b.z - a.z * b.y,
    y: a.z * b.x - a.x * b.z,
    z: a.x * b.y - a.y * b.x,
  }
}

function normalizeLongitude(lon: number) {
  return ((lon + 540) % 360) - 180
}

function hasText(value: string | undefined) {
  return typeof value === 'string' && value.trim().length > 0
}

function isActiveEnergyDealStatus(status: string | undefined) {
  const normalized = normalizeEnergyDealStatus(status)
  return normalized.length > 0 && !ENERGY_DEAL_INACTIVE_STATUSES.has(normalized)
}

function normalizeEnergyDealStatus(status: string | undefined) {
  return typeof status === 'string'
    ? status.trim().toLowerCase().replace(/\s+/g, '_').replace(/-/g, '_')
    : ''
}

function hasEnergyDealCloudCover(cloudCover: EnergyDealCloudCover | undefined) {
  if (energyDealCloudCoverPercent(cloudCover) !== null) return true
  return !!cloudCover
    && typeof cloudCover === 'object'
    && (typeof cloudCover.clear === 'boolean' || typeof cloudCover.blocked === 'boolean')
}

function energyDealCloudCoverBlocked(cloudCover: EnergyDealCloudCover | undefined) {
  return !!cloudCover && typeof cloudCover === 'object' && cloudCover.blocked === true
}
