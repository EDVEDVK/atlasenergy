import { describe, expect, it } from 'vitest'
import {
  ATLAS_ENERGY_VISUAL_POLICY,
  energyDealVisualState,
  energyGroundVisualScale,
  energyRelayMirrorCount,
  buildEnergyDealBeamRoute,
  buildStaticMirrorSatelliteFleet,
  selectRenderableActiveEnergyDeals,
} from './energyVisuals'

describe('energy globe visuals', () => {
  it('keeps source and receiver footprints smaller than regional map areas', () => {
    const highPower = energyGroundVisualScale(1)

    expect(highPower.sourcePadRadius).toBeLessThanOrEqual(0.48)
    expect(highPower.sourceRingOuterRadius).toBeLessThanOrEqual(0.56)
    expect(highPower.receiverPadRadius).toBeLessThanOrEqual(0.52)
    expect(highPower.receiverRingOuterRadius).toBeLessThanOrEqual(0.64)
    expect(highPower.beamRadius).toBeLessThanOrEqual(0.56)
  })

  it('keeps route endpoint markers compact when every backend corridor is visible', () => {
    const highPower = energyGroundVisualScale(1)

    expect(highPower.sourcePadRadius).toBeLessThanOrEqual(0.48)
    expect(highPower.sourceRingOuterRadius).toBeLessThanOrEqual(0.56)
    expect(highPower.sourcePanelWidth).toBeLessThanOrEqual(0.3)
    expect(highPower.receiverPadRadius).toBeLessThanOrEqual(0.52)
    expect(highPower.receiverRingOuterRadius).toBeLessThanOrEqual(0.64)
    expect(highPower.receiverCoreWidth).toBeLessThanOrEqual(0.58)
  })

  it('clamps visual scale so extreme transfers still render as compact footprints', () => {
    const overloaded = energyGroundVisualScale(12)

    expect(overloaded.sourcePadRadius).toBeLessThanOrEqual(0.48)
    expect(overloaded.receiverPadRadius).toBeLessThanOrEqual(0.52)
    expect(overloaded.beamRadius).toBeLessThanOrEqual(0.56)
  })

  it('uses thick enough beams to read as straight orbital energy corridors', () => {
    expect(energyGroundVisualScale(0).beamRadius).toBeGreaterThanOrEqual(0.3)
    expect(energyGroundVisualScale(0.5).beamRadius).toBeGreaterThanOrEqual(0.4)
    expect(energyGroundVisualScale(1).beamRadius).toBeGreaterThanOrEqual(0.5)
  })

  it('builds straight supplier to relay to receiver beam legs from active deal endpoints', () => {
    const route = buildEnergyDealBeamRoute(
      { name: 'Scotland wind laser', lat: 57.15, lon: -4.22 },
      { name: 'London battery receiver', lat: 51.5, lon: -0.12 },
      0.52,
    )

    expect(route.points[0]).toMatchObject({ role: 'source', lat: 57.15, lon: -4.22 })
    expect(route.points.at(-1)).toMatchObject({ role: 'receiver', lat: 51.5, lon: -0.12 })
    expect(route.points.filter((point) => point.role === 'relay')).toHaveLength(
      energyRelayMirrorCount(57.15, -4.22, 51.5, -0.12),
    )
    expect(route.legs).toHaveLength(route.points.length - 1)
    route.legs.forEach((leg, index) => {
      expect(leg.from).toBe(route.points[index])
      expect(leg.to).toBe(route.points[index + 1])
      expect(leg.from.role === 'relay' || leg.to.role === 'relay').toBe(true)
    })
  })

  it('creates a deterministic static mirror satellite fleet with no route animation speed', () => {
    const fleet = buildStaticMirrorSatelliteFleet()

    expect(fleet).toHaveLength(34)
    expect(fleet).toEqual(buildStaticMirrorSatelliteFleet())
    expect(fleet.every((satellite) => !('speed' in satellite))).toBe(true)
    expect(new Set(fleet.map((satellite) => satellite.lon.toFixed(1))).size).toBeGreaterThan(28)
  })

  it('uses dense relay mirrors for long intercontinental routes', () => {
    expect(energyRelayMirrorCount(37.56, 105.03, 39.0438, -77.4874)).toBeGreaterThanOrEqual(18)
  })

  it('densifies relay mirrors across short and long visible corridors', () => {
    expect(energyRelayMirrorCount(50.1109, 8.6821, 51.955384, 4.017122)).toBeGreaterThanOrEqual(6)
    expect(energyRelayMirrorCount(24.456, 54.366, 51.955384, 4.017122)).toBeGreaterThanOrEqual(8)
    expect(energyRelayMirrorCount(37.56, 105.03, 39.0438, -77.4874)).toBeGreaterThanOrEqual(18)
  })

  it('keeps legacy seismic and provider packet overlays disabled for ATLAS ENERGY', async () => {
    const visuals = await import('./energyVisuals') as Record<string, unknown>

    expect(visuals.ATLAS_ENERGY_VISUAL_POLICY).toMatchObject({
      renderSeismicEvents: false,
      renderProviderPackets: false,
    })
    expect('maxEnergyRoutes' in ATLAS_ENERGY_VISUAL_POLICY).toBe(false)
  })

  it('preserves every renderable backend route instead of capping to a shortlist', async () => {
    const visuals = await import('./energyVisuals') as Record<string, unknown>
    const selectRenderableEnergyRoutes = visuals.selectRenderableEnergyRoutes as
      | ((routes: unknown[]) => unknown[])
      | undefined
    const routes = Array.from({ length: 9 }, (_, index) => ({
      id: `route-${index}`,
      source_name: `source-${index}`,
      lat: 12 + index,
      lon: 18 + index,
      simulation_transferable_gw: index % 2 === 0 ? 20 - index : 2 + index,
      receiver: {
        name: `receiver-${index}`,
        lat: -4 - index,
        lon: 48 - index,
      },
    }))

    const selected = selectRenderableEnergyRoutes?.(routes) as Array<Record<string, unknown>> | undefined

    expect(selected).toHaveLength(routes.length)
    expect(selected?.map((route) => route.id)).toEqual([
      'route-0',
      'route-2',
      'route-4',
      'route-6',
      'route-8',
      'route-7',
      'route-5',
      'route-3',
      'route-1',
    ])
  })

  it('renders routes only when backend data provides named source and receiver hubs', async () => {
    const visuals = await import('./energyVisuals') as Record<string, unknown>
    const isRenderableEnergyRoute = visuals.isRenderableEnergyRoute as ((value: unknown) => boolean) | undefined
    const namedRoute = {
      id: 'asia',
      continent: 'Asia',
      source_name: 'Tengger Desert Solar Park export node',
      lat: 37.56,
      lon: 105.03,
      receiver: {
        name: 'Ashburn/Northern Virginia data center battery receiver',
        lat: 39.0438,
        lon: -77.4874,
      },
    }

    expect(isRenderableEnergyRoute?.(namedRoute)).toBe(true)
    expect(isRenderableEnergyRoute?.({ ...namedRoute, source_name: '' })).toBe(false)
    expect(isRenderableEnergyRoute?.({ ...namedRoute, receiver: { ...namedRoute.receiver, name: '' } })).toBe(false)
    expect(isRenderableEnergyRoute?.({ ...namedRoute, lat: Number.NaN })).toBe(false)
  })

  it('renders only active backend energy deals with complete endpoint, power, status, and cloud telemetry', () => {
    const clearDeal = {
      route_id: 'scotland-london',
      source: { name: 'Scotland wind laser', lat: 57.15, lon: -4.22 },
      receiver: { name: 'London battery receiver', lat: 51.5, lon: -0.12 },
      delivered_mw: 420,
      status: 'clear',
      cloud_cover: { source_pct: 12, receiver_pct: 18 },
    }
    const degradedDeal = {
      route_id: 'norway-frankfurt',
      source: { name: 'Norway hydro laser', lat: 60.39, lon: 5.32 },
      receiver: { name: 'Frankfurt receiver', lat: 50.11, lon: 8.68 },
      delivered_mw: 160,
      status: 'degraded',
      cloud_cover: { source_pct: 54, receiver_pct: 26 },
    }

    const selected = selectRenderableActiveEnergyDeals([
      degradedDeal,
      { ...clearDeal, status: 'idle' },
      { ...clearDeal, route_id: '' },
      { ...clearDeal, source: { ...clearDeal.source, lat: Number.NaN } },
      { ...clearDeal, delivered_mw: Number.NaN },
      { ...clearDeal, cloud_cover: undefined },
      clearDeal,
    ])

    expect(selected.map((deal) => deal.route_id)).toEqual(['scotland-london', 'norway-frankfurt'])
  })

  it('maps clear deals to cyan or green and cloud-degraded deals to dim amber or red', () => {
    const clear = energyDealVisualState({
      route_id: 'clear',
      source: { lat: 57.15, lon: -4.22 },
      receiver: { lat: 51.5, lon: -0.12 },
      delivered_mw: 420,
      status: 'clear',
      cloud_cover: { source_pct: 8, receiver_pct: 12 },
    })
    const degraded = energyDealVisualState({
      route_id: 'degraded',
      source: { lat: 57.15, lon: -4.22 },
      receiver: { lat: 51.5, lon: -0.12 },
      delivered_mw: 130,
      status: 'degraded',
      cloud_cover: { source_pct: 48, receiver_pct: 36 },
    })
    const blocked = energyDealVisualState({
      route_id: 'blocked',
      source: { lat: 57.15, lon: -4.22 },
      receiver: { lat: 51.5, lon: -0.12 },
      delivered_mw: 0,
      status: 'cloud_blocked',
      cloud_cover: { source_pct: 92, receiver_pct: 47 },
    })

    expect([0x35e0d8, 0x4ce08a]).toContain(clear.color)
    expect(clear.beamOpacity).toBeGreaterThan(degraded.beamOpacity)
    expect(clear.pulseOpacity).toBeGreaterThanOrEqual(0.86)
    expect(clear.pulseScale).toBeGreaterThanOrEqual(1.15)
    expect(degraded.color).toBe(0xffb454)
    expect(degraded.pulseOpacity).toBeGreaterThanOrEqual(0.58)
    expect(degraded.pulseScale).toBeGreaterThanOrEqual(1)
    expect(blocked.color).toBe(0xff4d5e)
    expect(blocked.beamOpacity).toBeLessThan(degraded.beamOpacity)
    expect(blocked.pulseScale).toBeGreaterThanOrEqual(0.9)
  })
})
