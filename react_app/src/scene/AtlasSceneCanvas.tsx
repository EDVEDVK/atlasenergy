import { useEffect, useRef } from 'react'
import { geoEquirectangular, geoPath, type GeoPermissibleObjects } from 'd3-geo'
import * as THREE from 'three'
import { feature } from 'topojson-client'
import land50m from 'world-atlas/land-50m.json'
import countries110m from 'world-atlas/countries-110m.json'
import { VIEW_TARGET, clamp, latLong, magColor, orbitPoint, R } from './coordinates'
import {
  ATLAS_ENERGY_VISUAL_POLICY,
  buildEnergyDealBeamRoute,
  buildRelayConstellationShell,
  buildStaticMirrorSatelliteFleet,
  energyDealDeliveredPower,
  energyDealVisualState,
  energyGroundVisualScale,
  relayConstellationHighlightIndices,
  selectRenderableActiveEnergyDeals,
  type ActiveEnergyDeal,
  type EnergyDealBeamRoutePoint,
  type ActiveEnergyDealVisualInput,
  type EnergyGroundVisualScale,
  type EnergyDealVisualState,
  type RelayConstellationShell,
} from './energyVisuals'
import type { QuakeEvent } from '../services/usgs'

export type ProviderKey = 'cerebras' | 'lmstudio'
export type ProviderMode = 'backend' | 'cerebras' | 'lmstudio' | 'parallel'

export interface ProviderStatus {
  provider: ProviderKey
  model?: string
  configured?: boolean
  selected?: boolean
  primary?: boolean
  calls?: number
  errors?: number
  avg_ms?: number
  last_ms?: number
  last_tps?: number
  last_tokens?: number
}

export interface EnergyReceiverStatus {
  name: string
  continent?: string
  consumer_signal?: string
  lat: number
  lon: number
  target_load_mw?: number
  battery_gwh?: number
}

export interface EnergyContinentStatus {
  id: string
  continent: string
  source_name?: string
  producer_signal?: string
  destination_continent?: string
  lat: number
  lon: number
  year?: number
  generation_twh?: number
  demand_twh?: number
  net_generation_balance_twh?: number
  renewable_share_pct?: number
  data_center_share_pct?: number
  simulation_transferable_gw?: number
  receiver?: EnergyReceiverStatus
}

export type {
  ActiveEnergyDeal,
  ActiveEnergyDealVisualInput,
  EnergyDealCloudCover,
} from './energyVisuals'

const EMPTY_ACTIVE_ENERGY_DEALS: ActiveEnergyDealVisualInput[] = []
const EMPTY_HIGHLIGHT_SET: Set<number> = new Set()
const CONSTELLATION_DIM_OPACITY = 0.22
const CONSTELLATION_HOT_OPACITY = 0.95
const CONSTELLATION_MESH_OPACITY = 0.05
const CONSTELLATION_MESH_HOT_OPACITY = 0.14

interface Props {
  events: QuakeEvent[]
  launchIds: string[]
  spin: number
  providerMode: ProviderMode
  primaryProvider: ProviderKey
  backendOnline: boolean
  providers: ProviderStatus[]
  energyContinents: EnergyContinentStatus[]
  activeEnergyDeals?: ActiveEnergyDealVisualInput[]
  onDroneArrived: (event: QuakeEvent) => void
}

interface ProviderRuntimeStatus {
  mode: ProviderMode
  primary: ProviderKey
  online: boolean
  providers: ProviderStatus[]
}

interface Marker {
  group: THREE.Group
  dot: THREE.Mesh
  ring: THREE.Mesh
  glow: THREE.Mesh
  phase: number
  baseScale: number
}

interface Drone {
  id: string
  quake: QuakeEvent
  drone: THREE.Mesh
  trail: THREE.Line
  start: THREE.Vector3
  mid: THREE.Vector3
  target: THREE.Vector3
  t: number
  done: boolean
}

interface Scan {
  ring: THREE.Mesh
  t: number
  life: number
}

interface ProviderVisual {
  key: ProviderKey
  group: THREE.Group
  core: THREE.Mesh
  ring: THREE.Mesh
  link: THREE.Line
  lat: number
  lon: number
  alt: number
  orbitSpeed: number
}

interface ProviderMesh {
  group: THREE.Group
  nodes: Record<ProviderKey, ProviderVisual>
}

interface EnergyBeam {
  id: string
  group: THREE.Group
  emitter: THREE.Group
  receiver: THREE.Group
  relayMirrors: THREE.Group[]
  beamSegments: THREE.Mesh[]
  pulse: THREE.Mesh
  pulsePath: THREE.Vector3[]
  deliveredMw: number
  visualState: EnergyDealVisualState
  phase: number
}

interface ConstellationNode {
  index: number
  group: THREE.Group
  position: THREE.Vector3
  baseScale: number
  highlighted: boolean
  phase: number
}

interface ConstellationShellRuntime {
  group: THREE.Group
  nodes: ConstellationNode[]
  mesh: THREE.LineSegments
  model: RelayConstellationShell
}

export function AtlasSceneCanvas({
  events,
  launchIds,
  spin,
  providerMode,
  primaryProvider,
  backendOnline,
  providers,
  energyContinents,
  activeEnergyDeals = EMPTY_ACTIVE_ENERGY_DEALS,
  onDroneArrived,
}: Props) {
  const mountRef = useRef<HTMLDivElement | null>(null)
  const sceneRef = useRef<SceneRuntime | null>(null)
  const onDroneArrivedRef = useRef(onDroneArrived)

  useEffect(() => {
    onDroneArrivedRef.current = onDroneArrived
  }, [onDroneArrived])

  useEffect(() => {
    const mount = mountRef.current
    if (!mount) return

    const runtime = createScene(mount, (quake) => onDroneArrivedRef.current(quake))
    sceneRef.current = runtime

    return () => {
      runtime.dispose()
      sceneRef.current = null
    }
  }, [])

  useEffect(() => {
    sceneRef.current?.setSpin(spin)
  }, [spin])

  useEffect(() => {
    sceneRef.current?.setProviderStatus({
      mode: providerMode,
      primary: primaryProvider,
      online: backendOnline,
      providers,
    })
  }, [providerMode, primaryProvider, backendOnline, providers])

  useEffect(() => {
    sceneRef.current?.setEnergyContinents(energyContinents)
  }, [energyContinents])

  useEffect(() => {
    sceneRef.current?.setActiveEnergyDeals(activeEnergyDeals)
  }, [activeEnergyDeals])

  useEffect(() => {
    sceneRef.current?.syncEvents(events)
  }, [events])

  useEffect(() => {
    for (const id of launchIds) sceneRef.current?.launchDrone(id)
  }, [launchIds])

  return <div className="scene-mount" ref={mountRef} aria-label="ATLAS globe scene" />
}

class SceneRuntime {
  private readonly scene = new THREE.Scene()
  private readonly camera = new THREE.PerspectiveCamera(45, 1, 1, 4000)
  private readonly renderer = new THREE.WebGLRenderer({
    antialias: true,
    alpha: true,
    preserveDrawingBuffer: true,
  })
  private readonly root = new THREE.Group()
  private readonly markers = new Map<string, Marker>()
  private readonly events = new Map<string, QuakeEvent>()
  private readonly launched = new Set<string>()
  private readonly drones: Drone[] = []
  private readonly scans: Scan[] = []
  private readonly hub: THREE.Mesh
  private readonly providerMesh: ProviderMesh
  private readonly energyGroup = new THREE.Group()
  private readonly energyBeams: EnergyBeam[] = []
  private readonly constellationShell: ConstellationShellRuntime
  private readonly orbitPositions: Float32Array
  private readonly orbitVelocities: Float32Array
  private readonly orbitPoints: THREE.Points
  private readonly resizeObserver: ResizeObserver
  private frameId = 0
  private spin = 0.25
  private last = performance.now()
  private dragging = false
  private pointerX = 0
  private pointerY = 0
  private providerStatus: ProviderRuntimeStatus = {
    mode: 'backend',
    primary: 'cerebras',
    online: false,
    providers: [],
  }
  private activeEnergyDeals: ActiveEnergyDeal[] = []
  private readonly mount: HTMLDivElement
  private readonly onDroneArrived: (event: QuakeEvent) => void

  constructor(
    mount: HTMLDivElement,
    onDroneArrived: (event: QuakeEvent) => void,
  ) {
    this.mount = mount
    this.onDroneArrived = onDroneArrived
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2))
    this.renderer.setClearColor(0x020611, 1)
    this.renderer.domElement.dataset.testid = 'atlas-canvas'
    this.mount.appendChild(this.renderer.domElement)

    this.scene.add(this.root)
    this.root.rotation.set(-0.08, -0.62, 0)
    this.camera.position.set(0, 42, 340)
    this.hub = this.buildGlobe()
    this.providerMesh = this.buildProviderMesh()
    this.root.add(this.energyGroup)
    const orbit = this.buildOrbitCloud()
    this.orbitPositions = orbit.positions
    this.orbitVelocities = orbit.velocities
    this.orbitPoints = orbit.points
    this.root.add(this.orbitPoints)
    this.buildSatelliteFleet()
    this.constellationShell = this.buildConstellationShell()

    this.resizeObserver = new ResizeObserver(() => this.resize())
    this.resizeObserver.observe(this.mount)
    this.resize()

    this.mount.addEventListener('pointerdown', this.handlePointerDown)
    window.addEventListener('pointerup', this.handlePointerUp)
    window.addEventListener('pointermove', this.handlePointerMove)
    this.mount.addEventListener('wheel', this.handleWheel, { passive: true })

    this.frameId = requestAnimationFrame(this.frame)
  }

  setSpin(spin: number) {
    this.spin = spin
  }

  setProviderStatus(status: ProviderRuntimeStatus) {
    this.providerStatus = status
  }

  setEnergyContinents(_continents: EnergyContinentStatus[]) {
  }

  setActiveEnergyDeals(deals: ActiveEnergyDealVisualInput[]) {
    this.activeEnergyDeals = selectRenderableActiveEnergyDeals(deals)
    this.rebuildEnergyMesh()
  }

  syncEvents(events: QuakeEvent[]) {
    if (!ATLAS_ENERGY_VISUAL_POLICY.renderSeismicEvents) {
      this.clearSeismicVisuals()
      return
    }

    const visibleIds = new Set(events.map((event) => event.id))
    for (const [id, marker] of this.markers) {
      if (visibleIds.has(id)) continue
      this.root.remove(marker.group)
      disposeObject(marker.group)
      this.markers.delete(id)
      this.events.delete(id)
      this.launched.delete(id)
    }
    for (const event of events) {
      this.events.set(event.id, event)
      if (!this.markers.has(event.id)) this.addMarker(event)
    }
  }

  launchDrone(id: string) {
    if (!ATLAS_ENERGY_VISUAL_POLICY.renderSeismicEvents) return
    if (this.launched.has(id)) return
    const quake = this.events.get(id)
    if (!quake) return
    this.launched.add(id)
    this.dispatchDrone(quake)
  }

  dispose() {
    cancelAnimationFrame(this.frameId)
    this.resizeObserver.disconnect()
    this.mount.removeEventListener('pointerdown', this.handlePointerDown)
    window.removeEventListener('pointerup', this.handlePointerUp)
    window.removeEventListener('pointermove', this.handlePointerMove)
    this.mount.removeEventListener('wheel', this.handleWheel)
    this.renderer.domElement.remove()
    disposeObject(this.scene)
    this.renderer.dispose()
  }

  private buildGlobe() {
    this.addStars()
    const core = new THREE.Mesh(
      new THREE.SphereGeometry(R, 128, 128),
      new THREE.MeshBasicMaterial({ map: buildGlobalMapTexture(), color: 0xffffff }),
    )
    this.root.add(core)

    const wire = new THREE.Mesh(
      new THREE.SphereGeometry(R * 1.002, 40, 28),
      new THREE.MeshBasicMaterial({ color: 0x1f6f8f, wireframe: true, transparent: true, opacity: 0.18 }),
    )
    this.root.add(wire)

    const halo = new THREE.Mesh(
      new THREE.SphereGeometry(R * 1.08, 48, 48),
      new THREE.MeshBasicMaterial({
        color: 0x2bd6ff,
        transparent: true,
        opacity: 0.1,
        side: THREE.BackSide,
        blending: THREE.AdditiveBlending,
      }),
    )
    this.root.add(halo)
    this.addGraticule()

    const hub = new THREE.Mesh(
      new THREE.SphereGeometry(0.1, 8, 8),
      new THREE.MeshBasicMaterial({ color: 0x35e0d8, transparent: true, opacity: 0 }),
    )
    hub.position.copy(latLong(38, -97, R * 1.04))
    return hub
  }

  private addStars() {
    const count = 1800
    const positions = new Float32Array(count * 3)
    for (let i = 0; i < count; i += 1) {
      const radius = 1500 + Math.random() * 1500
      const theta = Math.random() * Math.PI * 2
      const phi = Math.acos(2 * Math.random() - 1)
      positions[i * 3] = radius * Math.sin(phi) * Math.cos(theta)
      positions[i * 3 + 1] = radius * Math.cos(phi)
      positions[i * 3 + 2] = radius * Math.sin(phi) * Math.sin(theta)
    }
    const geometry = new THREE.BufferGeometry()
    geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3))
    this.scene.add(new THREE.Points(
      geometry,
      new THREE.PointsMaterial({
        color: 0x6fd3ff,
        size: 1.4,
        map: buildPointTexture('#b9efff'),
        transparent: true,
        opacity: 0.7,
        alphaTest: 0.15,
        depthWrite: false,
      }),
    ))
  }

  private addGraticule() {
    const points: number[] = []
    for (let lat = -60; lat <= 60; lat += 30) {
      for (let lon = -180; lon < 180; lon += 6) pushLine(points, latLong(lat, lon, R * 1.006), latLong(lat, lon + 6, R * 1.006))
    }
    for (let lon = -180; lon < 180; lon += 30) {
      for (let lat = -84; lat < 84; lat += 6) pushLine(points, latLong(lat, lon, R * 1.006), latLong(lat + 6, lon, R * 1.006))
    }
    const geometry = new THREE.BufferGeometry()
    geometry.setAttribute('position', new THREE.Float32BufferAttribute(points, 3))
    this.root.add(new THREE.LineSegments(
      geometry,
      new THREE.LineBasicMaterial({ color: 0x4fd6e0, transparent: true, opacity: 0.32 }),
    ))
  }

  private addMarker(quake: QuakeEvent) {
    const [lon, lat] = quake.geometry.coordinates
    const magnitude = quake.properties.mag ?? 0
    const base = latLong(lat, lon, R * 1.018)
    const direction = base.clone().normalize()
    const color = magColor(magnitude)
    const group = new THREE.Group()
    group.position.copy(base)
    group.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), direction)

    const radius = 1.7 + Math.max(0, magnitude) * 0.34
    const glow = new THREE.Mesh(
      new THREE.CircleGeometry(radius + 1.25, 48),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.14,
        side: THREE.DoubleSide,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )

    const ring = new THREE.Mesh(
      new THREE.RingGeometry(radius, radius + 0.42, 54),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.78,
        side: THREE.DoubleSide,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )

    const dot = new THREE.Mesh(
      new THREE.SphereGeometry(0.78 + magnitude * 0.11, 12, 12),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.96,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    dot.position.set(0, 0, 0.9)

    group.add(glow, ring, dot)
    this.root.add(group)
    this.markers.set(quake.id, {
      group,
      dot,
      ring,
      glow,
      phase: Math.random() * Math.PI * 2,
      baseScale: 0.85 + Math.min(1.25, magnitude * 0.08),
    })
  }

  private dispatchDrone(quake: QuakeEvent) {
    const [lon, lat] = quake.geometry.coordinates
    const target = latLong(lat, lon, R * 1.02)
    const start = latLong(38, -97, R * 1.04)
    const mid = start.clone().add(target).multiplyScalar(0.5).normalize().multiplyScalar(R * 1.55)
    const drone = new THREE.Mesh(
      new THREE.SphereGeometry(1.6, 8, 8),
      new THREE.MeshBasicMaterial({ color: 0xffffff, blending: THREE.AdditiveBlending }),
    )
    const trailGeometry = new THREE.BufferGeometry().setFromPoints([start.clone(), start.clone()])
    const trail = new THREE.Line(
      trailGeometry,
      new THREE.LineBasicMaterial({ color: 0x35e0d8, transparent: true, opacity: 0.6 }),
    )
    this.root.add(drone)
    this.root.add(trail)
    this.drones.push({ id: quake.id, quake, drone, trail, start, mid, target, t: 0, done: false })
  }

  private spawnScan(lat: number, lon: number) {
    const base = latLong(lat, lon, R * 1.012)
    const direction = base.clone().normalize()
    for (let i = 0; i < 3; i += 1) {
      const ring = new THREE.Mesh(
        new THREE.RingGeometry(1.6, 2.3, 44),
        new THREE.MeshBasicMaterial({
          color: 0x35e0d8,
          transparent: true,
          opacity: 0.85,
          side: THREE.DoubleSide,
          blending: THREE.AdditiveBlending,
          depthWrite: false,
        }),
      )
      ring.position.copy(base)
      ring.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), direction)
      this.root.add(ring)
      this.scans.push({ ring, t: -i * 0.45, life: 1.7 })
    }
  }

  private clearSeismicVisuals() {
    for (const marker of this.markers.values()) {
      this.root.remove(marker.group)
      disposeObject(marker.group)
    }
    this.markers.clear()
    this.events.clear()
    this.launched.clear()

    for (const scan of this.scans) {
      this.root.remove(scan.ring)
      disposeObject(scan.ring)
    }
    this.scans.length = 0

    for (const drone of this.drones) {
      this.root.remove(drone.drone)
      this.root.remove(drone.trail)
      disposeObject(drone.drone)
      disposeObject(drone.trail)
    }
    this.drones.length = 0
  }

  private buildOrbitCloud() {
    const count = 900
    const positions = new Float32Array(count * 3)
    const colors = new Float32Array(count * 3)
    const velocities = new Float32Array(count * 4)
    for (let i = 0; i < count; i += 1) {
      const lat = -65 + Math.random() * 130
      const lon = -180 + Math.random() * 360
      const alt = 300 + Math.random() * 1300
      const p = orbitPoint(lat, lon, alt)
      positions.set([p.x, p.y, p.z], i * 3)
      const debris = Math.random() < 0.72
      colors.set(debris ? [1, 0.36, 0.42] : [0.55, 0.85, 1], i * 3)
      velocities.set([lat, lon, alt, 0.03 + Math.random() * 0.08], i * 4)
    }
    const geometry = new THREE.BufferGeometry()
    geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3))
    geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3))
    const points = new THREE.Points(geometry, new THREE.PointsMaterial({
      size: 1.45,
      map: buildPointTexture('#ffffff'),
      vertexColors: true,
      transparent: true,
      opacity: 0.72,
      alphaTest: 0.12,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }))
    return { positions, velocities, points }
  }

  private buildProviderMesh(): ProviderMesh {
    const group = new THREE.Group()
    const cerebras = this.createProviderNode('cerebras', 0x35e0d8, 26, -132, 1420, 0.135)
    const lmstudio = this.createProviderNode('lmstudio', 0xffb454, -18, 92, 760, 0.038)
    group.add(cerebras.group, lmstudio.group)

    this.root.add(group)
    return { group, nodes: { cerebras, lmstudio } }
  }

  private buildSatelliteFleet() {
    for (const satellite of buildStaticMirrorSatelliteFleet()) {
      const group = createSatelliteMesh(satellite.color, satellite.scale)
      const position = orbitPoint(satellite.lat, satellite.lon, satellite.alt)
      group.position.copy(position)
      orientToOrbitFrame(group, position)
      this.root.add(group)
    }
  }

  // Permanent mirror-relay constellation shell: a dim standing layer of ~36
  // relay nodes with faint mesh arcs between neighbours. Route-driven
  // highlighting brightens nodes near active beams in updateConstellationShell.
  private buildConstellationShell(): ConstellationShellRuntime {
    const shell: RelayConstellationShell = buildRelayConstellationShell()
    const group = new THREE.Group()
    group.name = 'relay-constellation-shell'

    const nodes: ConstellationNode[] = shell.nodes.map((node) => {
      const mesh = createConstellationRelayMesh(node.color, node.scale)
      const position = orbitPoint(node.lat, node.lon, node.alt)
      mesh.position.copy(position)
      orientToOrbitFrame(mesh, position)
      setObjectOpacity(mesh, CONSTELLATION_DIM_OPACITY)
      group.add(mesh)
      return {
        index: node.index,
        group: mesh,
        position,
        baseScale: node.scale,
        highlighted: false,
        phase: Math.random() * Math.PI * 2,
      }
    })

    const meshPoints: number[] = []
    for (const link of shell.links) {
      const from = nodes[link.from]
      const to = nodes[link.to]
      if (!from || !to) continue
      pushLine(meshPoints, from.position, to.position)
    }
    const meshGeometry = new THREE.BufferGeometry()
    meshGeometry.setAttribute('position', new THREE.Float32BufferAttribute(meshPoints, 3))
    const mesh = new THREE.LineSegments(
      meshGeometry,
      new THREE.LineBasicMaterial({
        color: 0x6fd3ff,
        transparent: true,
        opacity: CONSTELLATION_MESH_OPACITY,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    mesh.name = 'relay-constellation-mesh'
    group.add(mesh)

    this.root.add(group)
    return { group, nodes, mesh, model: shell }
  }

  private updateConstellationShell(now: number) {
    const highlighted = this.activeRouteHighlightIndices()
    const seconds = now * 0.001
    let anyHighlighted = false
    for (const node of this.constellationShell.nodes) {
      const isHot = highlighted.has(node.index)
      node.highlighted = isHot
      if (isHot) anyHighlighted = true
      const pulse = isHot ? 0.5 + Math.sin(seconds * 2.6 + node.phase) * 0.5 : 0
      const opacity = isHot
        ? CONSTELLATION_HOT_OPACITY * (0.78 + pulse * 0.22)
        : CONSTELLATION_DIM_OPACITY
      setObjectOpacity(node.group, opacity)
      node.group.scale.setScalar(node.baseScale * (isHot ? 1.18 + pulse * 0.12 : 1))
    }
    ;(this.constellationShell.mesh.material as THREE.LineBasicMaterial).opacity = anyHighlighted
      ? CONSTELLATION_MESH_HOT_OPACITY
      : CONSTELLATION_MESH_OPACITY
  }

  private activeRouteHighlightIndices(): Set<number> {
    if (!this.activeEnergyDeals.length) return EMPTY_HIGHLIGHT_SET
    const routePoints: Array<{ lat: number; lon: number }> = []
    for (const deal of this.activeEnergyDeals) {
      const power = energyDealDeliveredPower(deal.delivered_mw)
      const route = buildEnergyDealBeamRoute(deal.source, deal.receiver, power)
      for (const point of route.points) routePoints.push({ lat: point.lat, lon: point.lon })
    }
    return relayConstellationHighlightIndices(this.constellationShell.model, routePoints)
  }

  private createProviderNode(
    key: ProviderKey,
    color: number,
    lat: number,
    lon: number,
    alt: number,
    orbitSpeed: number,
  ): ProviderVisual {
    const group = new THREE.Group()
    const core = new THREE.Mesh(
      new THREE.BoxGeometry(1.5, 0.85, 1.1),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.62,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    const ring = new THREE.Mesh(
      new THREE.TorusGeometry(2.2, 0.08, 8, 36),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.18,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    group.add(core, ring)
    group.add(createSolarPanel(color, -2.05), createSolarPanel(color, 2.05), createDish(color, 0.62))
    const link = new THREE.Line(
      new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(), new THREE.Vector3()]),
      new THREE.LineBasicMaterial({
        color,
        transparent: true,
        opacity: 0,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    return { key, group, core, ring, link, lat, lon, alt, orbitSpeed }
  }

  private rebuildEnergyMesh() {
    for (const child of [...this.energyGroup.children]) {
      this.energyGroup.remove(child)
      disposeObject(child)
    }
    this.energyBeams.length = 0

    for (const item of this.activeEnergyDeals) {
      const power = energyDealDeliveredPower(item.delivered_mw)
      const visualState = energyDealVisualState(item)
      const visualScale = energyGroundVisualScale(power)
      const color = new THREE.Color(visualState.color)
      const sourceName = item.source.name ?? item.route_id
      const receiverName = item.receiver.name ?? item.route_id
      const source = latLong(item.source.lat, item.source.lon, R * 1.016)
      const receiverPoint = latLong(item.receiver.lat, item.receiver.lon, R * 1.018)
      const beamRoute = buildEnergyDealBeamRoute(item.source, item.receiver, power)
      const chain = beamRoute.points.map(beamRoutePointToVector)
      const relayPoints = chain.slice(1, -1)

      const group = new THREE.Group()
      group.name = `energy-deal:${item.route_id}`
      group.userData = {
        routeId: item.route_id,
        status: item.status,
        deliveredMw: item.delivered_mw,
        cloudCover: item.cloud_cover,
        sourceHub: sourceName,
        receiverHub: receiverName,
        sourceLat: item.source.lat,
        sourceLon: item.source.lon,
        receiverLat: item.receiver.lat,
        receiverLon: item.receiver.lon,
      }

      const emitter = createSourceFarm(color, power, visualScale)
      emitter.name = `energy-source:${item.route_id}`
      emitter.userData = {
        role: 'energy-source',
        routeId: item.route_id,
        hub: sourceName,
        lat: item.source.lat,
        lon: item.source.lon,
      }
      emitter.position.copy(source)
      emitter.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), source.clone().normalize())
      scaleMaterialOpacity(emitter, visualState.endpointOpacity)

      const relayMirrors = relayPoints.map((point, index) => {
        const mirror = createMirrorArray(color.getHex(), visualScale.mirrorScale)
        const previous = chain[index]
        const next = chain[index + 2]
        mirror.name = `energy-relay-mirror:${item.route_id}:${index + 1}`
        mirror.userData = {
          role: 'energy-relay-mirror',
          routeId: item.route_id,
          sourceHub: sourceName,
          receiverHub: receiverName,
          relayIndex: index + 1,
        }
        mirror.position.copy(point)
        orientRelayMirror(mirror, point, previous, next)
        scaleMaterialOpacity(mirror, visualState.mirrorOpacity)
        return mirror
      })

      const receiverGroup = this.createReceiverStack(item.receiver, color, power, visualScale)
      receiverGroup.name = `energy-receiver:${item.route_id}`
      receiverGroup.userData = {
        role: 'energy-receiver',
        routeId: item.route_id,
        hub: receiverName,
        lat: item.receiver.lat,
        lon: item.receiver.lon,
      }
      receiverGroup.position.copy(receiverPoint)
      receiverGroup.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), receiverPoint.clone().normalize())
      scaleMaterialOpacity(receiverGroup, visualState.endpointOpacity)

      const beamSegments = chain.slice(0, -1).map((point, index) => {
        const segment = createBeamTube(point, chain[index + 1], color, visualScale.beamRadius)
        segment.name = `energy-beam-leg:${item.route_id}:${index + 1}`
        ;(segment.material as THREE.MeshBasicMaterial).opacity = visualState.beamOpacity
        return segment
      })

      const pulse = createEnergyPulse(color, power, visualState)
      pulse.name = `energy-pulse:${item.route_id}`
      pulse.position.copy(chain[0])

      group.add(...beamSegments, pulse, emitter, ...relayMirrors, receiverGroup)
      this.energyGroup.add(group)
      this.energyBeams.push({
        id: item.route_id,
        group,
        emitter,
        receiver: receiverGroup,
        relayMirrors,
        beamSegments,
        pulse,
        pulsePath: chain,
        deliveredMw: item.delivered_mw,
        visualState,
        phase: Math.random(),
      })
    }
  }

  private createReceiverStack(
    receiver: { name?: string; lat: number; lon: number; battery_gwh?: number },
    color: THREE.Color,
    power: number,
    visualScale: EnergyGroundVisualScale,
  ) {
    const group = new THREE.Group()
    const pad = new THREE.Mesh(
      new THREE.CircleGeometry(visualScale.receiverPadRadius, 32),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.1 + power * 0.04,
        side: THREE.DoubleSide,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    group.add(pad)

    const outline = new THREE.Mesh(
      new THREE.RingGeometry(visualScale.receiverRingInnerRadius, visualScale.receiverRingOuterRadius, 36),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.24 + power * 0.12,
        side: THREE.DoubleSide,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    group.add(outline)

    const batteryCount = Math.max(3, Math.min(6, Math.round((receiver.battery_gwh ?? 10) / 6)))
    for (let i = 0; i < batteryCount; i += 1) {
      const block = new THREE.Mesh(
        new THREE.BoxGeometry(0.16, visualScale.receiverBlockDepth, visualScale.receiverBlockHeight),
        new THREE.MeshBasicMaterial({
          color,
          transparent: true,
          opacity: 0.46 + power * 0.22,
          blending: THREE.AdditiveBlending,
          depthWrite: false,
        }),
      )
      block.position.set((i - (batteryCount - 1) / 2) * 0.21, 0.08, visualScale.receiverBlockHeight * 0.5)
      group.add(block)
    }

    const receiverCore = new THREE.Mesh(
      new THREE.BoxGeometry(visualScale.receiverCoreWidth, 0.08, 0.12),
      new THREE.MeshBasicMaterial({
        color,
        transparent: true,
        opacity: 0.38,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    )
    receiverCore.position.y = -0.38
    receiverCore.position.z = 0.12
    group.add(receiverCore)
    return group
  }

  private resize() {
    const rect = this.mount.getBoundingClientRect()
    const width = Math.max(1, rect.width)
    const height = Math.max(1, rect.height)
    this.camera.aspect = width / height
    this.camera.updateProjectionMatrix()
    this.renderer.setSize(width, height, false)
  }

  private readonly handlePointerDown = (event: PointerEvent) => {
    if ((event.target as HTMLElement).closest('.hud')) return
    this.dragging = true
    this.pointerX = event.clientX
    this.pointerY = event.clientY
  }

  private readonly handlePointerUp = () => {
    this.dragging = false
  }

  private readonly handlePointerMove = (event: PointerEvent) => {
    if (!this.dragging) return
    this.root.rotation.y += (event.clientX - this.pointerX) * 0.0048
    this.root.rotation.x += (event.clientY - this.pointerY) * 0.0048
    this.pointerX = event.clientX
    this.pointerY = event.clientY
  }

  private readonly handleWheel = (event: WheelEvent) => {
    const factor = 1 + Math.sign(event.deltaY) * 0.06
    const next = this.camera.position.length() * factor
    if (next < 180 || next > 620) return
    this.camera.position.multiplyScalar(factor)
  }

  private readonly frame = (now: number) => {
    const dt = now - this.last
    this.last = now
    this.hub.rotation.z += 0.002 * dt
    if (!this.dragging) this.root.rotation.y += (2 * Math.PI / 60000) * this.spin * dt
    this.updateOrbitCloud(now)
    this.updateProviderMesh(now)
    this.updateConstellationShell(now)
    this.updateEnergyMesh(now, dt)
    this.updateMarkers(dt)
    this.updateScans(dt)
    this.updateDrones(dt)
    this.camera.lookAt(VIEW_TARGET)
    this.renderer.render(this.scene, this.camera)
    this.frameId = requestAnimationFrame(this.frame)
  }

  private updateOrbitCloud(now: number) {
    const t = now * 0.001
    for (let i = 0; i < this.orbitVelocities.length / 4; i += 1) {
      const lat = this.orbitVelocities[i * 4]
      const lon = this.orbitVelocities[i * 4 + 1] + t * this.orbitVelocities[i * 4 + 3]
      const alt = this.orbitVelocities[i * 4 + 2]
      const p = orbitPoint(lat, ((lon + 540) % 360) - 180, alt)
      this.orbitPositions.set([p.x, p.y, p.z], i * 3)
    }
    this.orbitPoints.geometry.attributes.position.needsUpdate = true
  }

  private updateProviderMesh(now: number) {
    const seconds = now * 0.001
    for (const node of Object.values(this.providerMesh.nodes)) {
      const status = this.providerStats(node.key)
      const active = this.providerActive(node.key)
      const primary = this.providerStatus.primary === node.key
      const lon = ((node.lon + seconds * node.orbitSpeed * 36 + 540) % 360) - 180
      const pos = orbitPoint(node.lat, lon, node.alt)
      node.group.position.copy(pos)
      orientToSurface(node.group, pos)
      const energy = providerEnergy(status, node.key)
      const opacity = active ? (primary ? 0.92 : 0.68) : 0.16
      ;(node.core.material as THREE.MeshBasicMaterial).opacity = opacity
      ;(node.ring.material as THREE.MeshBasicMaterial).opacity = active ? 0.42 + energy * 0.35 : 0.09
      node.group.scale.setScalar((primary ? 1.14 : 1) * (0.92 + energy * 0.18))
      ;(node.link.material as THREE.LineBasicMaterial).opacity = active ? 0.18 + energy * 0.34 : 0.04
      node.link.geometry.setFromPoints([pos, this.hub.position])
    }
  }

  private providerStats(provider: ProviderKey) {
    return this.providerStatus.providers.find((item) => item.provider === provider)
  }

  private providerActive(provider: ProviderKey) {
    if (!this.providerStatus.online) return false
    if (this.providerStatus.mode === 'parallel') return this.providerStats(provider)?.selected !== false
    return this.providerStatus.mode === provider
  }

  private updateEnergyMesh(now: number, dt: number) {
    const seconds = now * 0.001
    for (const beam of this.energyBeams) {
      const power = energyDealDeliveredPower(beam.deliveredMw)
      beam.phase = (beam.phase + dt * (0.00016 + power * 0.00032)) % 1
      const pulseBeat = 0.5 + Math.sin(seconds * (2.2 + power * 2.8) + beam.phase * Math.PI * 2) * 0.5
      const segmentOpacity = beam.visualState.beamOpacity * (0.86 + pulseBeat * 0.16)
      for (const segment of beam.beamSegments) {
        ;(segment.material as THREE.MeshBasicMaterial).opacity = segmentOpacity
      }
      beam.pulse.position.copy(pointAlongPath(beam.pulsePath, beam.phase))
      beam.pulse.scale.setScalar(beam.visualState.pulseScale * (0.82 + pulseBeat * 0.36))
      ;(beam.pulse.material as THREE.MeshBasicMaterial).opacity = beam.visualState.pulseOpacity * (0.78 + pulseBeat * 0.2)
    }
  }

  private updateMarkers(dt: number) {
    for (const marker of this.markers.values()) {
      marker.phase += dt * 0.004
      const pulse = Math.abs(Math.sin(marker.phase))
      marker.group.scale.setScalar(marker.baseScale * (0.92 + pulse * 0.16))
      ;(marker.dot.material as THREE.MeshBasicMaterial).opacity = 0.64 + 0.32 * pulse
      ;(marker.ring.material as THREE.MeshBasicMaterial).opacity = 0.42 + 0.34 * pulse
      ;(marker.glow.material as THREE.MeshBasicMaterial).opacity = 0.08 + 0.12 * pulse
    }
  }

  private updateScans(dt: number) {
    for (let i = this.scans.length - 1; i >= 0; i -= 1) {
      const scan = this.scans[i]
      scan.t += dt * 0.001
      if (scan.t < 0) {
        ;(scan.ring.material as THREE.MeshBasicMaterial).opacity = 0
        continue
      }
      const scale = 1 + scan.t * 16
      scan.ring.scale.set(scale, scale, scale)
      ;(scan.ring.material as THREE.MeshBasicMaterial).opacity = Math.max(0, 0.85 * (1 - scan.t / scan.life))
      if (scan.t > scan.life) {
        this.root.remove(scan.ring)
        disposeObject(scan.ring)
        this.scans.splice(i, 1)
      }
    }
  }

  private updateDrones(dt: number) {
    for (const drone of this.drones) {
      if (drone.done) continue
      drone.t += dt * 0.0007
      const p = bezier(drone.start, drone.mid, drone.target, Math.min(drone.t, 1))
      drone.drone.position.copy(p)
      drone.trail.geometry.setFromPoints([drone.start, p])
      if (drone.t >= 1) {
        drone.done = true
        ;(drone.drone.material as THREE.MeshBasicMaterial).color.setHex(magColor(drone.quake.properties.mag ?? 0))
        const [lon, lat] = drone.quake.geometry.coordinates
        this.spawnScan(lat, lon)
        this.onDroneArrived(drone.quake)
      }
    }
  }
}

function createScene(mount: HTMLDivElement, onDroneArrived: (event: QuakeEvent) => void) {
  return new SceneRuntime(mount, onDroneArrived)
}

function bezier(a: THREE.Vector3, b: THREE.Vector3, c: THREE.Vector3, t: number) {
  const u = 1 - t
  return a.clone().multiplyScalar(u * u)
    .add(b.clone().multiplyScalar(2 * u * t))
    .add(c.clone().multiplyScalar(t * t))
}

function createBeamTube(a: THREE.Vector3, b: THREE.Vector3, color: THREE.Color, radius: number) {
  const direction = b.clone().sub(a)
  const length = direction.length()
  const segment = new THREE.Mesh(
    new THREE.CylinderGeometry(radius, radius, length, 14, 1, true),
    new THREE.MeshBasicMaterial({
      color,
      transparent: true,
      opacity: 0.54,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  )
  segment.position.copy(a).add(b).multiplyScalar(0.5)
  segment.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), direction.normalize())
  return segment
}

function createEnergyPulse(
  color: THREE.Color,
  power: number,
  visualState: EnergyDealVisualState,
) {
  return new THREE.Mesh(
    new THREE.SphereGeometry(1.2 + power * 1.2, 18, 18),
    new THREE.MeshBasicMaterial({
      color,
      transparent: true,
      opacity: visualState.pulseOpacity,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  )
}

function beamRoutePointToVector(point: EnergyDealBeamRoutePoint) {
  return latLong(point.lat, point.lon, R * point.radiusScale)
}

function pointAlongPath(points: THREE.Vector3[], t: number) {
  if (points.length === 0) return new THREE.Vector3()
  if (points.length === 1) return points[0].clone()

  let total = 0
  const lengths: number[] = []
  for (let i = 0; i < points.length - 1; i += 1) {
    const length = points[i].distanceTo(points[i + 1])
    lengths.push(length)
    total += length
  }
  if (total <= 0) return points[0].clone()

  let remaining = ((t % 1) + 1) % 1 * total
  for (let i = 0; i < lengths.length; i += 1) {
    const length = lengths[i]
    if (remaining <= length) {
      return points[i].clone().lerp(points[i + 1], length === 0 ? 0 : remaining / length)
    }
    remaining -= length
  }

  return points[points.length - 1].clone()
}

function scaleMaterialOpacity(object: THREE.Object3D, scale: number) {
  object.traverse((child) => {
    const mesh = child as THREE.Mesh
    const material = mesh.material
    if (Array.isArray(material)) {
      for (const item of material) scaleSingleMaterialOpacity(item, scale)
    } else if (material) {
      scaleSingleMaterialOpacity(material, scale)
    }
  })
}

function scaleSingleMaterialOpacity(material: THREE.Material, scale: number) {
  const transparentMaterial = material as THREE.Material & { opacity?: number }
  if (typeof transparentMaterial.opacity === 'number') {
    transparentMaterial.opacity *= scale
  }
}

function orientToSurface(group: THREE.Object3D, position: THREE.Vector3) {
  group.quaternion.setFromUnitVectors(
    new THREE.Vector3(0, 0, 1),
    position.clone().normalize(),
  )
}

function orientToOrbitFrame(group: THREE.Object3D, position: THREE.Vector3) {
  const radial = position.clone().normalize()
  let tangent = new THREE.Vector3(0, 1, 0).cross(radial)
  if (tangent.lengthSq() < 0.01) tangent = stableOrthogonal(radial)
  tangent.normalize()
  const crossTrack = radial.clone().cross(tangent).normalize()
  const matrix = new THREE.Matrix4().makeBasis(tangent, crossTrack, radial)
  group.quaternion.setFromRotationMatrix(matrix)
}

function orientRelayMirror(
  mirror: THREE.Object3D,
  position: THREE.Vector3,
  previous: THREE.Vector3,
  next: THREE.Vector3,
) {
  const toPrevious = previous.clone().sub(position).normalize()
  const toNext = next.clone().sub(position).normalize()
  const normal = toPrevious.add(toNext).normalize()
  if (normal.lengthSq() < 0.01) normal.copy(position).normalize()

  const radial = position.clone().normalize()
  let xAxis = radial.clone().cross(normal)
  if (xAxis.lengthSq() < 0.01) xAxis = stableOrthogonal(normal)
  xAxis.normalize()
  const yAxis = normal.clone().cross(xAxis).normalize()
  const matrix = new THREE.Matrix4().makeBasis(xAxis, yAxis, normal)
  mirror.quaternion.setFromRotationMatrix(matrix)
}

function stableOrthogonal(vector: THREE.Vector3) {
  const reference = Math.abs(vector.y) > 0.86
    ? new THREE.Vector3(1, 0, 0)
    : new THREE.Vector3(0, 1, 0)
  return reference.cross(vector).normalize()
}

function createSatelliteMesh(color: number, scale: number) {
  const accent = new THREE.Color(color)
  const group = new THREE.Group()
  const bodyMat = new THREE.MeshBasicMaterial({
    color: accent,
    transparent: true,
    opacity: 0.62,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })
  const panelMat = new THREE.MeshBasicMaterial({
    color: 0x8ac8ff,
    transparent: true,
    opacity: 0.46,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })
  const body = new THREE.Mesh(new THREE.BoxGeometry(1.8, 1.05, 1.25), bodyMat)
  const panelLeft = new THREE.Mesh(new THREE.BoxGeometry(3.0, 0.08, 1.22), panelMat)
  panelLeft.position.x = -2.45
  const panelRight = new THREE.Mesh(new THREE.BoxGeometry(3.0, 0.08, 1.22), panelMat)
  panelRight.position.x = 2.45
  const boom = new THREE.Mesh(new THREE.CylinderGeometry(0.04, 0.04, 4.7, 8), bodyMat)
  boom.rotation.z = Math.PI / 2
  const dish = createDish(color, 0.72)
  dish.position.z = 0.88
  const antenna = new THREE.Mesh(new THREE.CylinderGeometry(0.025, 0.025, 2.1, 6), bodyMat)
  antenna.position.z = -1.35
  antenna.rotation.x = Math.PI / 2
  group.add(boom, panelLeft, panelRight, body, dish, antenna)
  group.scale.setScalar(scale)
  return group
}

function createMirrorArray(color: number, scale: number) {
  const group = new THREE.Group()
  const accent = new THREE.Color(color)
  const mirrorMat = new THREE.MeshBasicMaterial({
    color: 0xe8ffff,
    transparent: true,
    opacity: 0.72,
    side: THREE.DoubleSide,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })
  const edgeMat = new THREE.MeshBasicMaterial({
    color: accent,
    transparent: true,
    opacity: 0.48,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })

  const spine = new THREE.Mesh(new THREE.BoxGeometry(0.28, 0.18, 3.4), edgeMat)
  group.add(spine)

  for (let row = 0; row < 2; row += 1) {
    for (let col = 0; col < 3; col += 1) {
      const panel = new THREE.Mesh(new THREE.PlaneGeometry(1.05, 0.78), mirrorMat)
      panel.position.set((col - 1) * 1.18, (row - 0.5) * 0.96, 0)
      group.add(panel)
    }
  }

  const bus = new THREE.Mesh(
    new THREE.BoxGeometry(0.62, 0.42, 0.5),
    new THREE.MeshBasicMaterial({
      color: accent,
      transparent: true,
      opacity: 0.6,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  )
  bus.position.z = -0.48
  group.add(bus)
  group.scale.setScalar(scale)
  return group
}

// Compact mirror-relay node for the standing constellation shell: a small
// reflective panel pair on a bus, kept low-poly because ~36 of these render
// permanently. Opacity is driven per-frame so the same mesh reads as either
// a dim standing node or a bright highlighted relay.
function createConstellationRelayMesh(color: number, scale: number) {
  const group = new THREE.Group()
  const accent = new THREE.Color(color)
  const panelMat = new THREE.MeshBasicMaterial({
    color: 0xe8ffff,
    transparent: true,
    opacity: 1,
    side: THREE.DoubleSide,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })
  const busMat = new THREE.MeshBasicMaterial({
    color: accent,
    transparent: true,
    opacity: 1,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })

  const bus = new THREE.Mesh(new THREE.BoxGeometry(0.5, 0.34, 0.4), busMat)
  group.add(bus)

  const panelLeft = new THREE.Mesh(new THREE.PlaneGeometry(0.92, 0.62), panelMat)
  panelLeft.position.x = -0.78
  const panelRight = new THREE.Mesh(new THREE.PlaneGeometry(0.92, 0.62), panelMat)
  panelRight.position.x = 0.78
  group.add(panelLeft, panelRight)

  group.scale.setScalar(scale)
  return group
}

// Sets an absolute opacity across an object's materials (unlike
// scaleMaterialOpacity, which multiplies). Used to drive the standing-vs-hot
// state of constellation relays each frame.
function setObjectOpacity(object: THREE.Object3D, opacity: number) {
  object.traverse((child) => {
    const mesh = child as THREE.Mesh
    const material = mesh.material
    if (Array.isArray(material)) {
      for (const item of material) setSingleMaterialOpacity(item, opacity)
    } else if (material) {
      setSingleMaterialOpacity(material, opacity)
    }
  })
}

function setSingleMaterialOpacity(material: THREE.Material, opacity: number) {
  const transparentMaterial = material as THREE.Material & { opacity?: number }
  if (typeof transparentMaterial.opacity === 'number') {
    transparentMaterial.opacity = opacity
  }
}

function createSourceFarm(color: THREE.Color, power: number, visualScale: EnergyGroundVisualScale) {
  const group = new THREE.Group()
  const panelMat = new THREE.MeshBasicMaterial({
    color,
    transparent: true,
    opacity: 0.34 + power * 0.22,
    side: THREE.DoubleSide,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })
  const baseMat = new THREE.MeshBasicMaterial({
    color,
    transparent: true,
    opacity: 0.18 + power * 0.12,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
  })

  const base = new THREE.Mesh(new THREE.CircleGeometry(visualScale.sourcePadRadius, 32), baseMat)
  group.add(base)

  for (let i = 0; i < 4; i += 1) {
    const panel = new THREE.Mesh(
      new THREE.PlaneGeometry(visualScale.sourcePanelWidth, visualScale.sourcePanelHeight),
      panelMat,
    )
    panel.position.set((i - 1.5) * 0.22, 0.08 * (i % 2 === 0 ? -1 : 1), 0.08)
    panel.rotation.x = -0.45
    panel.rotation.z = 0.08
    group.add(panel)
  }

  const beamBase = new THREE.Mesh(
    new THREE.RingGeometry(visualScale.sourceRingInnerRadius, visualScale.sourceRingOuterRadius, 32),
    new THREE.MeshBasicMaterial({
      color,
      transparent: true,
      opacity: 0.28 + power * 0.18,
      side: THREE.DoubleSide,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  )
  beamBase.position.z = 0.12
  group.add(beamBase)
  return group
}

function createSolarPanel(color: number, x: number) {
  const panel = new THREE.Mesh(
    new THREE.BoxGeometry(2.3, 0.06, 1.0),
    new THREE.MeshBasicMaterial({
      color,
      transparent: true,
      opacity: 0.34,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  )
  panel.position.x = x
  return panel
}

function createDish(color: number, scale: number) {
  const dish = new THREE.Mesh(
    new THREE.ConeGeometry(0.65 * scale, 0.42 * scale, 24, 1, true),
    new THREE.MeshBasicMaterial({
      color,
      transparent: true,
      opacity: 0.58,
      side: THREE.DoubleSide,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  )
  dish.rotation.x = Math.PI / 2
  return dish
}

function buildPointTexture(color: string) {
  const canvas = document.createElement('canvas')
  canvas.width = 64
  canvas.height = 64
  const ctx = canvas.getContext('2d')
  if (!ctx) return null
  const gradient = ctx.createRadialGradient(32, 32, 0, 32, 32, 30)
  gradient.addColorStop(0, color)
  gradient.addColorStop(0.35, color)
  gradient.addColorStop(1, 'rgba(255,255,255,0)')
  ctx.fillStyle = gradient
  ctx.fillRect(0, 0, 64, 64)
  const texture = new THREE.CanvasTexture(canvas)
  texture.needsUpdate = true
  return texture
}

function providerEnergy(status: ProviderStatus | undefined, provider: ProviderKey) {
  const tps = status?.last_tps ?? 0
  const calls = status?.calls ?? 0
  if (tps > 0) {
    const scale = provider === 'cerebras' ? 9_000 : 90
    return clamp(tps / scale, 0.12, 1)
  }
  if (calls > 0) return provider === 'cerebras' ? 0.55 : 0.32
  return provider === 'cerebras' ? 0.42 : 0.16
}

function pushLine(points: number[], a: THREE.Vector3, b: THREE.Vector3) {
  points.push(a.x, a.y, a.z, b.x, b.y, b.z)
}

type LonLat = [lon: number, lat: number]

type GeoPolygon = {
  type: 'Polygon'
  coordinates: LonLat[][]
}

type GeoMultiPolygon = {
  type: 'MultiPolygon'
  coordinates: LonLat[][][]
}

type LandGeometry = GeoPolygon | GeoMultiPolygon

type LandFeatureCollection = {
  type: 'FeatureCollection'
  features: Array<{
    type: 'Feature'
    geometry: LandGeometry | null
  }>
}

type LandTopology = {
  objects: {
    land: Parameters<typeof feature>[1]
    countries: Parameters<typeof feature>[1]
  }
}

function landFeature() {
  const topology = land50m as unknown as LandTopology
  return feature(
    topology as unknown as Parameters<typeof feature>[0],
    topology.objects.land,
  ) as unknown as LandFeatureCollection
}

function countriesFeature() {
  const topology = countries110m as unknown as LandTopology
  return feature(
    topology as unknown as Parameters<typeof feature>[0],
    topology.objects.countries,
  ) as unknown as LandFeatureCollection
}

function buildGlobalMapTexture() {
  const width = 4096
  const height = 2048
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const ctx = canvas.getContext('2d')
  if (!ctx) return null

  ctx.imageSmoothingEnabled = true
  ctx.imageSmoothingQuality = 'high'

  const ocean = ctx.createLinearGradient(0, 0, 0, height)
  ocean.addColorStop(0, '#061b2c')
  ocean.addColorStop(0.5, '#020a14')
  ocean.addColorStop(1, '#061827')
  ctx.fillStyle = ocean
  ctx.fillRect(0, 0, width, height)

  drawTextureGraticule(ctx, width, height)

  const projection = geoEquirectangular()
    .translate([width / 2, height / 2])
    .scale(width / (2 * Math.PI))
    .precision(0.1)
  const path = geoPath(projection, ctx)

  const land = landFeature() as unknown as GeoPermissibleObjects
  const countries = countriesFeature() as unknown as GeoPermissibleObjects

  // Draw landmass base fill
  ctx.beginPath()
  path(land)
  ctx.fillStyle = 'rgba(30, 90, 102, 0.92)'
  ctx.fill()

  // Draw country borders - outer glow
  ctx.beginPath()
  path(countries)
  ctx.strokeStyle = 'rgba(120, 248, 255, 0.35)'
  ctx.lineWidth = 1.8
  ctx.lineJoin = 'round'
  ctx.lineCap = 'round'
  ctx.stroke()

  // Draw country borders - bright inner line
  ctx.beginPath()
  path(countries)
  ctx.strokeStyle = 'rgba(180, 255, 255, 0.55)'
  ctx.lineWidth = 0.6
  ctx.lineJoin = 'round'
  ctx.lineCap = 'round'
  ctx.stroke()

  const texture = new THREE.CanvasTexture(canvas)
  texture.colorSpace = THREE.SRGBColorSpace
  texture.anisotropy = 16
  texture.minFilter = THREE.LinearFilter
  texture.magFilter = THREE.LinearFilter
  texture.needsUpdate = true
  return texture
}

function drawTextureGraticule(ctx: CanvasRenderingContext2D, width: number, height: number) {
  ctx.strokeStyle = 'rgba(95, 220, 238, 0.18)'
  ctx.lineWidth = 1
  for (let lon = -180; lon <= 180; lon += 30) {
    const x = projectMap(lon, 0, width, height).x
    ctx.beginPath()
    ctx.moveTo(x, 0)
    ctx.lineTo(x, height)
    ctx.stroke()
  }
  for (let lat = -60; lat <= 60; lat += 30) {
    const y = projectMap(0, lat, width, height).y
    ctx.beginPath()
    ctx.moveTo(0, y)
    ctx.lineTo(width, y)
    ctx.stroke()
  }
}

function projectMap(lon: number, lat: number, width: number, height: number) {
  return {
    x: ((lon + 180) / 360) * width,
    y: ((90 - lat) / 180) * height,
  }
}

function disposeObject(object: THREE.Object3D) {
  object.traverse((child) => {
    const mesh = child as THREE.Mesh
    mesh.geometry?.dispose()
    const material = mesh.material
    if (Array.isArray(material)) {
      for (const item of material) disposeMaterial(item)
    } else {
      if (material) disposeMaterial(material)
    }
  })
}

function disposeMaterial(material: THREE.Material) {
  const textured = material as THREE.Material & { map?: THREE.Texture | null }
  textured.map?.dispose()
  material.dispose()
}
