import { Component, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { AtlasSceneCanvas } from './scene/AtlasSceneCanvas'
import type {
  ActiveEnergyDealVisualInput,
  EnergyContinentStatus,
  ProviderKey,
  ProviderMode,
  ProviderStatus,
} from './scene/AtlasSceneCanvas'
import { energyDealCloudCoverPercent } from './scene/energyVisuals'
import type { QuakeAnalysis } from './services/swarmApi'
import type { QuakeEvent } from './services/usgs'
import './App.css'

type TopicKey = 'seismic' | 'orbital' | 'energy'
type AgentTopic = TopicKey | 'coordinator'

const TOPIC_META: Record<TopicKey, { name: string; color: string; desc: string }> = {
  seismic: { name: 'SEISMIC', color: '#ffb454', desc: 'USGS quakes -> vision Perceiver + Planner findings' },
  orbital: { name: 'ORBITAL', color: '#ff5c6c', desc: 'ISS/debris conjunction findings from live stream' },
  energy: { name: 'ENERGY', color: '#4ce08a', desc: 'Grid dispatch and relay planning findings' },
}

const VISIBLE_TOPICS: TopicKey[] = ['energy', 'orbital']
const GLOBE_EVENTS: QuakeEvent[] = []
const GLOBE_LAUNCHES: string[] = []

interface RosterAgent {
  id: string
  role: string
  agentName: string
  topic: AgentTopic
  toolChain: string[]
}

interface Report {
  id: string
  mag: number
  place: string
  tile?: { dataUri: string; date: string } | null
  perception?: QuakeAnalysis['perception']
  plan: QuakeAnalysis['plan']
  metrics: QuakeAnalysis['metrics']
  offline?: boolean
}

interface NeoData {
  count?: number
  hazardous?: number
  closest_km?: number
}

interface MeterData {
  calls?: number
  rpm?: number
  tokens?: number
  providers?: ProviderStatus[]
}

interface EnergyData {
  ts?: string
  continents?: EnergyContinentStatus[]
  total_simulation_transferable_gw?: number
  scenario_label?: string
}

type EnergyLoadState = 'loading' | 'ready' | 'empty' | 'offline'
type StreamTransport = 'connecting' | 'websocket' | 'sse' | 'offline'

interface EnergyActivity {
  id?: string
  name: string
  route?: string
  status?: string
  mw?: number
  price?: string
  detail?: string
  updatedAt: number
  sceneDeal?: ActiveEnergyDealVisualInput
}

interface WeatherGateState {
  transmitter?: string
  receiver?: string
  cloudCoverPct?: number
  clear?: boolean
  beamActive?: boolean
  deliveredMw?: number
  lossPct?: number
  updatedAt: number
}

type WeatherCondition = 'clear' | 'partial' | 'blocked' | 'unknown'

interface WeatherSite {
  key: string
  role: 'transmitter' | 'receiver'
  name: string
  route?: string
  link?: string
  cloudCoverPct?: number
  condition: WeatherCondition
}

interface ReceiverBattery {
  name: string
  lat?: number
  lon?: number
  battery_soc?: number
  stored_mwh?: number
  dispatched_to_grid_mw?: number
  demand_mw?: number
}

interface ReceiverFleetState {
  summary?: string
  fleet: ReceiverBattery[]
  updatedAt: number
}

interface PersistedLiveMessage {
  id: string
  topic?: AgentTopic
  headline: string
  detail?: string
  source?: string
  updatedAt: number
}

interface LiveStateUpdate {
  messages: PersistedLiveMessage[]
  deals: EnergyActivity[]
  trades: EnergyActivity[]
  weather?: WeatherGateState
}

interface MailboxItem {
  id?: string
  agent_name?: string
  role?: string
  tool_chain: string[]
  details?: string
  headline: string
  detail?: string
  risk_level?: string
  urgency?: string
  recommended_action?: string
  ms?: number
  tps?: number
  deal?: EnergyActivity
  trade?: EnergyActivity
  weather?: WeatherGateState
  beam_active?: boolean
  clear_sky?: boolean
  chosen_transmitter?: string
  chosen_receiver?: string
  delivered_mw?: number
  loss_pct?: number
  estimated_mw?: number
}

interface AgentEvidence {
  key: string
  agentName?: string
  role?: string
  topic?: AgentTopic
  status?: 'running' | 'stopped'
  toolChain: string[]
  details?: string
  updatedAt: number
}

interface RosterRow {
  id: string
  role: string
  agentName: string
  topic: AgentTopic
  active: boolean
  status: 'running' | 'stopped'
  toolChain: string[]
  details?: string
  findingCount: number
  updatedAt?: number
}

const DEFAULT_PROVIDERS: ProviderStatus[] = [
  { provider: 'cerebras', model: 'gemma-4-31b', selected: true, configured: false, primary: true, calls: 0 },
  { provider: 'lmstudio', model: 'gemma-4-31b-it-mlx', selected: false, configured: true, primary: false, calls: 0 },
]

const AGENT_ROSTER: RosterAgent[] = [
  {
    id: 'orbit-monitor',
    role: 'Orbit Monitor',
    agentName: 'ATLAS Orbit Monitor',
    topic: 'orbital',
    toolChain: ['get_orbit_status', 'monitor_orbits'],
  },
  {
    id: 'mirror-relay-planner',
    role: 'Mirror Relay Planner',
    agentName: 'ATLAS Mirror Relay Planner',
    topic: 'energy',
    toolChain: ['plan_mirror_relay', 'plan_mirror_relays'],
  },
  {
    id: 'energy-market-researcher',
    role: 'Energy Market Researcher',
    agentName: 'ATLAS Energy Market Researcher',
    topic: 'energy',
    toolChain: ['get_energy_market', 'research_energy_markets'],
  },
  {
    id: 'hub-planner',
    role: 'Hub Planner',
    agentName: 'ATLAS Hub Planner',
    topic: 'energy',
    toolChain: ['get_energy_hubs', 'plan_energy_hubs'],
  },
  {
    id: 'beam-router',
    role: 'Beam Router',
    agentName: 'ATLAS Beam Router',
    topic: 'energy',
    toolChain: ['get_continental_energy', 'get_grid_state', 'get_weather_conditions', 'plan_constellation', 'compute_link_budget', 'get_receivers', 'dispatch_grid'],
  },
  {
    id: 'coordinator',
    role: 'Coordinator',
    agentName: 'ATLAS Coordinator',
    topic: 'coordinator',
    toolChain: ['get_neo_today', 'coordinate'],
  },
]

export default function App() {
  const [reports] = useState<Report[]>([])
  const [backendOnline, setBackendOnline] = useState(false)
  const [backendLabel, setBackendLabel] = useState('backend harness')
  const [providerMode, setProviderMode] = useState<ProviderMode>('backend')
  const [primaryProvider, setPrimaryProvider] = useState<ProviderKey>('cerebras')
  const [providers, setProviders] = useState<ProviderStatus[]>(DEFAULT_PROVIDERS)
  const [spin, setSpin] = useState(0.25)
  const [globalStatus, setGlobalStatus] = useState<'NOMINAL' | 'ELEVATED' | 'CRITICAL'>('NOMINAL')
  const [headline, setHeadline] = useState('ATLAS ready')
  const [feedOpen, setFeedOpen] = useState(false)
  const [activeTab, setActiveTab] = useState<TopicKey>('energy')
  const [topicState, setTopicState] = useState<Record<TopicKey, boolean>>({ seismic: false, orbital: false, energy: false })
  const [neo, setNeo] = useState<NeoData | null>(null)
  const [energy, setEnergy] = useState<EnergyData | null>(null)
  const [energyStatus, setEnergyStatus] = useState<EnergyLoadState>('loading')
  const [meter, setMeter] = useState<MeterData>({})
  const [mailbox, setMailbox] = useState<Record<TopicKey, MailboxItem[]>>({ seismic: [], orbital: [], energy: [] })
  const [agentEvidence, setAgentEvidence] = useState<Record<string, AgentEvidence>>({})
  const [streamTransport, setStreamTransport] = useState<StreamTransport>('connecting')
  const [persistedMessages, setPersistedMessages] = useState<PersistedLiveMessage[]>([])
  const [energyDeals, setEnergyDeals] = useState<EnergyActivity[]>([])
  const [energyTrades, setEnergyTrades] = useState<EnergyActivity[]>([])
  const [weatherGate, setWeatherGate] = useState<WeatherGateState | null>(null)
  const [receiverFleet, setReceiverFleet] = useState<ReceiverFleetState | null>(null)
  const wsRef = useRef<WebSocket | null>(null)
  const esRef = useRef<EventSource | null>(null)

  // Backend health
  useEffect(() => {
    let cancelled = false
    async function checkBackend() {
      try {
        const response = await fetch('/healthz', { cache: 'no-store' })
        const body = response.ok ? await response.json() : null
        if (!cancelled) {
          setBackendOnline(!!(body?.llm_configured ?? body?.cerebras_key_present))
          const provider = typeof body?.llm_provider === 'string' ? body.llm_provider : 'backend'
          const primary = typeof body?.llm_primary === 'string' ? body.llm_primary : ''
          setProviderMode(normalizeProviderMode(provider))
          setPrimaryProvider(normalizeProviderKey(primary))
          if (Array.isArray(body?.llm_targets)) setProviders(normalizeProviders(body.llm_targets))
          setBackendLabel(provider === 'parallel' && primary ? `parallel LLM · ${primary} primary` : `${provider} LLM`)
        }
      } catch {
        if (!cancelled) {
          setBackendOnline(false)
          setBackendLabel('backend harness')
          setProviderMode('backend')
          setProviders(DEFAULT_PROVIDERS)
        }
      }
    }
    void checkBackend()
    const interval = window.setInterval(checkBackend, 15_000)
    return () => { cancelled = true; window.clearInterval(interval) }
  }, [])

  // NASA NEO
  useEffect(() => {
    let cancelled = false
    async function loadNeo() {
      try {
        const response = await fetch('/api/neo', { cache: 'no-store' })
        if (!response.ok) throw new Error()
        const data = (await response.json()) as NeoData
        if (!cancelled) setNeo(data)
      } catch { if (!cancelled) setNeo(null) }
    }
    void loadNeo()
    const interval = window.setInterval(loadNeo, 3_600_000)
    return () => { cancelled = true; window.clearInterval(interval) }
  }, [])

  // Continental energy baselines + fictional receiver/battery scenario assets
  useEffect(() => {
    let cancelled = false
    async function loadEnergy() {
      try {
        const response = await fetch('/api/energy/continents', { cache: 'no-store' })
        if (!response.ok) throw new Error()
        const data = (await response.json()) as EnergyData
        const normalized = normalizeEnergyData(data)
        if (!cancelled) {
          setEnergy(normalized)
          setEnergyStatus(normalized.continents?.length ? 'ready' : 'empty')
        }
      } catch {
        if (!cancelled) {
          setEnergy(null)
          setEnergyStatus('offline')
        }
      }
    }
    void loadEnergy()
    const interval = window.setInterval(loadEnergy, 15 * 60_000)
    return () => { cancelled = true; window.clearInterval(interval) }
  }, [])

  const handleStreamMessage = useCallback((msg: Record<string, unknown>) => {
    const rawItem = msg.item
    const item = rawItem && typeof rawItem === 'object'
      ? rawItem as Record<string, unknown>
      : msg
    const now = Date.now()
    const liveState = normalizeLiveStateUpdate(msg, item, normalizeAgentTopic(msg.topic))
    if (Array.isArray(msg.messages)) {
      setPersistedMessages((prev) => mergeLiveMessages(prev, normalizePersistedHistoryMessages(msg.messages, now)))
    }
    if (Array.isArray(msg.energy_deals)) {
      setEnergyDeals((prev) => mergeEnergyActivities(prev, normalizePersistedEnergyDeals(msg.energy_deals, now)))
    }
    if (Array.isArray(msg.active_deals)) {
      setEnergyDeals((prev) => mergeEnergyActivities(prev, normalizeActivityList(msg.active_deals, 'deal', now)))
      const gate = normalizeWeatherGateFromList(msg.active_deals, now)
      if (gate) setWeatherGate(gate)
    }
    if (liveState.messages.length) {
      setPersistedMessages((prev) => mergeLiveMessages(prev, liveState.messages))
    }
    if (liveState.deals.length) {
      setEnergyDeals((prev) => mergeEnergyActivities(prev, liveState.deals))
    }
    if (liveState.trades.length) {
      setEnergyTrades((prev) => mergeEnergyActivities(prev, liveState.trades))
    }
    if (liveState.weather) {
      setWeatherGate(liveState.weather)
    }

    const type = typeof msg.type === 'string' ? msg.type : ''
    switch (type) {
      case 'hello': {
        const topics = msg.topics as Record<string, boolean> | undefined
        if (topics) setTopicState((s) => ({ ...s, ...topics }))
        const updates = normalizeAgentEvidenceFromMessage(msg)
        if (updates.length) setAgentEvidence((prev) => mergeAgentEvidence(prev, updates))
        break
      }
      case 'coordinator': {
        const status = msg.status as string
        const h = msg.headline as string
        if (status === 'NOMINAL' || status === 'ELEVATED' || status === 'CRITICAL') {
          setGlobalStatus(status)
        }
        if (h) setHeadline(h)
        const updates = normalizeAgentEvidenceFromMessage(msg, 'coordinator')
        if (updates.length) setAgentEvidence((prev) => mergeAgentEvidence(prev, updates))
        break
      }
      case 'meter': {
        const md = msg as unknown as MeterData
        setMeter(md)
        if (Array.isArray(md.providers)) setProviders(normalizeProviders(md.providers))
        break
      }
      case 'energy': {
        const normalized = normalizeEnergyData(msg as EnergyData)
        setEnergy(normalized)
        setEnergyStatus(normalized.continents?.length ? 'ready' : 'empty')
        break
      }
      case 'finding': {
        const topic = normalizeTopicKey(msg.topic) ?? 'seismic'
        const mbItem = normalizeMailboxItem(msg, item, topic)
        const updates = normalizeAgentEvidenceFromMessage(msg, topic)
        if (updates.length) setAgentEvidence((prev) => mergeAgentEvidence(prev, updates))
        setMailbox((prev) => {
          const next = { ...prev, [topic]: [mbItem, ...prev[topic]] }
          if (next[topic].length > 40) next[topic] = next[topic].slice(0, 40)
          return next
        })
        break
      }
      case 'receivers': {
        const normalized = normalizeReceiverFleet(msg, item, now)
        if (normalized) setReceiverFleet(normalized)
        break
      }
      case 'grid':
      case 'message':
      case 'persisted_message':
      case 'deal':
      case 'deals':
      case 'trade':
      case 'trades':
      case 'weather':
      case 'cloud_gate':
        break
      case 'agent':
      case 'agent_status':
      case 'agent_roster':
      case 'roster':
      case 'tool_chain': {
        const updates = normalizeAgentEvidenceFromMessage(msg)
        if (updates.length) setAgentEvidence((prev) => mergeAgentEvidence(prev, updates))
        break
      }
    }
  }, [])

  // WebSocket primary live feed; existing SSE endpoint is the fallback.
  useEffect(() => {
    let closed = false
    let wsOpened = false
    let sseStarted = false
    let fallbackTimer = 0

    const handleStreamData = (data: unknown) => {
      let m: unknown
      try { m = JSON.parse(String(data)) } catch { return }
      if (!m || typeof m !== 'object') return
      handleStreamMessage(m as Record<string, unknown>)
    }

    const startSse = () => {
      if (closed || sseStarted) return
      sseStarted = true
      setStreamTransport('sse')
      const es = new EventSource('/api/stream')
      esRef.current = es
      es.onmessage = (ev) => handleStreamData(ev.data)
      es.onerror = () => {
        if (!closed) setStreamTransport('offline')
      }
    }

    setStreamTransport('connecting')
    if (typeof WebSocket === 'undefined') {
      startSse()
      return () => {
        closed = true
        esRef.current?.close()
        esRef.current = null
      }
    }

    const ws = new WebSocket(liveWebSocketUrl())
    wsRef.current = ws
    fallbackTimer = window.setTimeout(() => {
      if (!closed && !wsOpened) {
        ws.close()
        startSse()
      }
    }, 1200)

    ws.onopen = () => {
      wsOpened = true
      window.clearTimeout(fallbackTimer)
      setStreamTransport('websocket')
    }
    ws.onmessage = (ev) => handleStreamData(ev.data)
    ws.onerror = () => {
      if (!wsOpened) startSse()
    }
    ws.onclose = () => {
      if (!closed && !sseStarted) startSse()
    }

    return () => {
      closed = true
      window.clearTimeout(fallbackTimer)
      ws.close()
      wsRef.current = null
      esRef.current?.close()
      esRef.current = null
    }
  }, [handleStreamMessage])

  // A topic reads as live when the backend flagged it OR when live evidence is
  // already flowing (running agents or findings landed in its mailbox). The
  // harness does not always echo topic flags back, so deriving activity from
  // observed signals keeps the roster, deck, and rate line from looking stalled
  // while real findings stream in.
  const effectiveTopicState = useMemo(
    () => deriveEffectiveTopicState(topicState, mailbox, agentEvidence),
    [topicState, mailbox, agentEvidence]
  )
  const anyTopicActive = useMemo(
    () => VISIBLE_TOPICS.some((topic) => effectiveTopicState[topic]),
    [effectiveTopicState]
  )
  const roster = useMemo(
    () => buildRosterRows(effectiveTopicState, mailbox, agentEvidence),
    [effectiveTopicState, mailbox, agentEvidence]
  )
  const activeFeed = mailbox[activeTab]
  const mailboxReports = useMemo(
    () => [...mailbox.energy, ...mailbox.orbital],
    [mailbox.energy, mailbox.orbital]
  )
  const activeEnergyDeals = useMemo(
    () => dedupeEnergyActivities(energyDeals.filter(isActiveEnergyActivity)).slice(0, 4),
    [energyDeals],
  )
  const activeSceneDeals = useMemo(
    () => activeEnergyDeals.flatMap((deal) => deal.sceneDeal ? [deal.sceneDeal] : []),
    [activeEnergyDeals],
  )
  const weatherSites = useMemo(
    () => buildWeatherSites(activeSceneDeals, weatherGate),
    [activeSceneDeals, weatherGate],
  )
  const activeEnergyTrades = useMemo(
    () => dedupeEnergyActivities(energyTrades.filter(isActiveEnergyActivity)).slice(0, 4),
    [energyTrades],
  )

  const postSwarm = useCallback(async (topic: TopicKey, action: 'deploy' | 'stop') => {
    try {
      await fetch('/api/swarm', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ topic, action }),
      })
    } catch { /* ignore */ }
  }, [])

  const toggleTopic = useCallback((topic: TopicKey) => {
    const next = !topicState[topic]
    // Optimistically reflect the command so the button + card respond
    // immediately; the live stream reconciles the real state.
    setTopicState((s) => ({ ...s, [topic]: next }))
    postSwarm(topic, next ? 'deploy' : 'stop')
  }, [topicState, postSwarm])

  useEffect(() => {
    postSwarm('seismic', 'stop')
  }, [postSwarm])

  const toggleAllSwarms = useCallback(() => {
    const on = !anyTopicActive
    setTopicState((s) => ({ ...s, ...Object.fromEntries(VISIBLE_TOPICS.map((k) => [k, on])) }))
    postSwarm('seismic', 'stop')
    for (const k of VISIBLE_TOPICS) postSwarm(k, on ? 'deploy' : 'stop')
  }, [anyTopicActive, postSwarm])

  const handleDroneArrived = useCallback(async (_quake: QuakeEvent) => {}, [])

  const topReports = useMemo(() => reports.slice(0, 4), [reports])
  const reportMetrics = reports.flatMap((r) => r.metrics)
  const tps = [
    ...mailboxReports.map((item) => item.tps ?? 0),
    ...reportMetrics.map((m) => m.tps ?? 0),
  ].filter(Boolean)
  const latestTps = tps.length ? Math.round(tps[0]) : null
  const latestMs = mailboxReports[0]?.ms
    ? Math.round(mailboxReports[0].ms ?? 0)
    : reportMetrics[0]?.ms
      ? Math.round(reportMetrics[0].ms ?? 0)
      : null

  const neoText = neo
    ? `NASA NeoWs · ${neo.count ?? '—'} near-Earth · ${neo.hazardous ?? 0} hazardous · closest ${neo.closest_km ? Math.round(neo.closest_km).toLocaleString() : '—'} km`
    : 'NASA NeoWs · —'

  return (
    <main className="atlas-shell">
      <AtlasSceneCanvas
        events={GLOBE_EVENTS}
        launchIds={GLOBE_LAUNCHES}
        spin={spin}
        providerMode={providerMode}
        primaryProvider={primaryProvider}
        backendOnline={backendOnline}
        providers={providers}
        energyContinents={energy?.continents ?? []}
        activeEnergyDeals={activeSceneDeals}
        onDroneArrived={handleDroneArrived}
      />

      <section className="hud title" aria-label="ATLAS title">
        <h1>ATLAS ENERGY</h1>
        <p className="tagline">atlasenergy.com · Gemma 4 × Cerebras + LM Studio · server-driven</p>
      </section>

      <section className="hud live" aria-label="Live data status">
        <span className="badge">
          <span className="dot" />
          REAL DATA · ENERGY + SPACE
        </span>
        <span>last sync <b>{formatSync(energy?.ts)}</b></span>
        <span className={backendOnline ? 'backend online' : 'backend offline'}>
          <span className="dot" />
          {backendOnline ? `${backendLabel} online` : 'backend offline'}
        </span>
        <span className={`stream-state ${streamTransport}`}>
          <span className="dot" />
          live feed {streamTransportLabel(streamTransport)}
        </span>
        <span className="neo">{neoText}</span>
      </section>

      <section className="hud board" aria-label="Coordinator board">
        <div className="board-inner">
          <div className="eyebrow">Coordinator · Situation Synthesis</div>
          <div className="status-row">
            <span className={`status-pill ${globalStatus.toLowerCase()}`}>
              <span className="dot" />
              {globalStatus}
            </span>
            <span className="headline">{headline}</span>
          </div>
          <div className="ranked">
            {topReports.map((report) => (
              <div className="rank-row" key={report.id}>
                <b>SEV{report.plan.severity}</b>
                <span>{report.place}</span>
                <em>{report.plan.headline}</em>
              </div>
            ))}
          </div>
          <div className="rate-line">
            <span className={`indicator ${anyTopicActive ? '' : 'stopped'}`} />
            {anyTopicActive ? 'RUNNING' : 'STOPPED'} · <b>{meter.calls ?? 0}</b> calls · <b>{meter.rpm ?? 0}</b>/100 RPM · <b>{((meter.tokens ?? 0) / 1000).toFixed(1)}</b>k tok
          </div>
        </div>
      </section>

      <section className="hud deck" aria-label="Operations deck">
        <div className="deck-inner">
          <div className="eyebrow">Operations · Deploy by Topic</div>
          <div className="deck-list">
            {VISIBLE_TOPICS.map((id) => {
              const t = TOPIC_META[id]
              const commanded = topicState[id]
              const live = effectiveTopicState[id]
              const findingCount = mailbox[id].length
              return (
                <div className={`deck-card ${live ? 'active' : ''}`} key={id}>
                  <div className="deck-top">
                    <span className="deck-name" style={{ color: t.color }}>{t.name}</span>
                    <button
                      type="button"
                      className={`deck-btn ${commanded ? 'on' : ''}`}
                      onClick={() => toggleTopic(id)}
                      onPointerDown={(e) => e.stopPropagation()}
                    >
                      {commanded ? 'stop ◼' : 'deploy ▸'}
                    </button>
                  </div>
                  <div className="deck-desc">{t.desc}</div>
                  <div className="deck-stat">
                    {live && findingCount > 0 ? (
                      <span><span className="live-dot" /> live · {findingCount} {findingCount === 1 ? 'finding' : 'findings'}</span>
                    ) : live ? (
                      <span><span className="live-dot" /> running · waiting for first finding</span>
                    ) : (
                      <span>{findingCount} {findingCount === 1 ? 'finding' : 'findings'} · stopped</span>
                    )}
                  </div>
                  <div className="agent-roster" aria-label={`${t.name} agent roster`}>
                    {roster.filter((agent) => agent.topic === id).map((agent) => (
                      <div className={`agent-row ${agent.active ? 'active' : ''}`} key={agent.id}>
                        <span className="agent-status" />
                        <span className="agent-copy">
                          <b>{agent.role}</b>
                          <em>{agent.toolChain.join(' -> ')}</em>
                        </span>
                        <span className="agent-count">{agent.findingCount}</span>
                      </div>
                    ))}
                  </div>
                </div>
              )
            })}
          </div>
          {roster.filter((agent) => agent.topic === 'coordinator').map((agent) => (
            <div className={`agent-row coordinator-row ${agent.active ? 'active' : ''}`} key={agent.id}>
              <span className="agent-status" />
              <span className="agent-copy">
                <b>{agent.role}</b>
                <em>{agent.toolChain.join(' -> ')}</em>
              </span>
            </div>
          ))}
        </div>
      </section>

      <section className="hud stats" aria-label="Globe stats">
            <Metric label="objects in orbit" value="900" />
        <Metric label="energy corridors" value={(energy?.continents?.length ?? 0).toString()} id="nEvents" />
        <Metric label="findings" value={(mailbox.energy.length + mailbox.orbital.length).toString()} id="nAgents" />
        <Metric label="gemma throughput" value={latestTps ? latestTps.toLocaleString() : '—'} suffix="tok/s" hot />
        <Metric label="last call" value={latestMs ? latestMs.toLocaleString() : '—'} suffix="ms" />
      </section>

      <aside className="hud right-rail" aria-label="Live operations rail">
        <ProviderRace providers={providers} primaryProvider={primaryProvider} backendOnline={backendOnline} />
        <EnergyActivityPanel
          deals={activeEnergyDeals}
          trades={activeEnergyTrades}
          weatherGate={weatherGate}
          messages={persistedMessages}
        />
        <WeatherStripPanel sites={weatherSites} weatherGate={weatherGate} />
        <EnergyRelayPanel energy={energy} status={energyStatus} receiverFleet={receiverFleet} />

        <section className={`feed ${feedOpen ? 'open' : ''}`} aria-label="Agent reports">
          <div className="feed-inner">
            <div className="feed-tabs">
              {VISIBLE_TOPICS.map((id) => (
                <button
                  key={id}
                  type="button"
                  className={`feed-tab ${activeTab === id ? 'active' : ''} ${effectiveTopicState[id] ? 'live' : ''}`}
                  onClick={() => setActiveTab(id)}
                  onPointerDown={(e) => e.stopPropagation()}
                >
                  {TOPIC_META[id].name}
                  {effectiveTopicState[id] ? ' ●' : ''}
                </button>
              ))}
            </div>
            {activeFeed.length > 0 ? (
              <div className="feed-list">
                {activeFeed.map((item, index) => (
                  <AgentReportCard item={item} topic={activeTab} key={item.id ?? `${activeTab}-${index}`} />
                ))}
              </div>
            ) : (
              <div className="empty-state">
                <div className="icon">◈</div>
                <p>
                  {effectiveTopicState[activeTab]
                    ? `${TOPIC_META[activeTab].name} agents are running. Waiting for the first live finding.`
                    : `${TOPIC_META[activeTab].name} agents are ready. Deploy the topic to receive live findings.`}
                </p>
              </div>
            )}
          </div>
        </section>
      </aside>

      <MobileFeedToggle count={mailbox.orbital.length + mailbox.energy.length} open={feedOpen} onToggle={() => setFeedOpen((v) => !v)} />

      <nav className="hud controls" aria-label="ATLAS controls" onPointerDown={(event) => event.stopPropagation()}>
        <button
          type="button"
          className={anyTopicActive ? 'danger' : 'go'}
          aria-pressed={anyTopicActive}
          onClick={toggleAllSwarms}
        >
          {anyTopicActive ? (
            <>
              <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                <rect x="2" y="2" width="3" height="8" rx="0.5" fill="currentColor" />
                <rect x="7" y="2" width="3" height="8" rx="0.5" fill="currentColor" />
              </svg>
              STOP ALL
            </>
          ) : (
            <>
              <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                <path d="M9.5 6L4.5 9.5V2.5L9.5 6Z" fill="currentColor" />
              </svg>
              DEPLOY ALL
            </>
          )}
        </button>
        <span className="sep" />
        <button type="button" onClick={() => setSpin((value) => Math.max(0, value / 2))} disabled={spin === 0}>
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <path d="M7 2L3 6L7 10" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          slower
        </button>
        <span className="spin-label">×{spin}</span>
        <button type="button" onClick={() => setSpin((value) => Math.min(8, value * 2 || 0.25))} disabled={spin >= 8}>
          faster
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <path d="M5 2L9 6L5 10" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
        <button type="button" className={spin === 0 ? 'selected' : ''} onClick={() => setSpin(0)}>
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <rect x="3" y="3" width="6" height="6" rx="1" fill="currentColor" />
          </svg>
          pause
        </button>
        <span className="sep" />
      </nav>
    </main>
  )
}

function Metric({ label, value, suffix, id, hot }: { label: string; value: string; suffix?: string; id?: string; hot?: boolean }) {
  return (
    <div className="metric">
      <span>{label}</span>
      <b id={id} className={hot ? 'hot' : undefined}>{value}</b>
      {suffix ? <small>{suffix}</small> : null}
    </div>
  )
}

function ProviderRace({
  providers,
  primaryProvider,
  backendOnline,
}: {
  providers: ProviderStatus[]
  primaryProvider: ProviderKey
  backendOnline: boolean
}) {
  const ordered = sortProviders(providers)
  return (
    <section className="provider-race" aria-label="LLM provider mesh">
      <div className="provider-race-inner">
        <div className="eyebrow">Provider Mesh · Live LLM Race</div>
        <div className="provider-lanes">
          {ordered.map((provider) => {
            const active = backendOnline && provider.selected && provider.configured !== false
            const ms = provider.last_ms ?? provider.avg_ms
            const tps = provider.last_tps
            return (
              <div className={`provider-lane ${provider.provider} ${active ? 'active' : ''}`} key={provider.provider}>
                <div className="provider-orb" />
                <div className="provider-copy">
                  <div className="provider-name">
                    <b>{provider.provider === 'cerebras' ? 'Cerebras' : 'LM Studio'}</b>
                    {provider.provider === primaryProvider ? <span>primary</span> : null}
                  </div>
                  <p>{provider.model ?? 'model pending'}</p>
                </div>
                <div className="provider-numbers">
                  <strong>{tps ? Math.round(tps).toLocaleString() : provider.provider === 'cerebras' ? 'fast' : 'local'}</strong>
                  <small>{tps ? 'tok/s' : provider.configured === false ? 'not configured' : 'waiting'}</small>
                  <em>{ms ? `${Math.round(ms).toLocaleString()} ms` : '—'}</em>
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </section>
  )
}

function EnergyActivityPanel({
  deals,
  trades,
  weatherGate,
  messages,
}: {
  deals: EnergyActivity[]
  trades: EnergyActivity[]
  weatherGate: WeatherGateState | null
  messages: PersistedLiveMessage[]
}) {
  const latestMessage = messages[0]
  const gateClear = weatherGate?.clear ?? weatherGate?.beamActive ?? false
  return (
    <section className="energy-activity" aria-label="Energy deals and cloud gate">
      <div className="energy-activity-inner">
        <div className="eyebrow">Energy Ops · Deals + Cloud Gate</div>
        <div className={`cloud-gate ${gateClear ? 'clear' : 'blocked'}`}>
          <span className="cloud-gate-dot" />
          <span>
            <b>{weatherGate ? `Cloud gate ${gateClear ? 'clear' : 'blocked'}` : 'Cloud gate waiting'}</b>
            <em>{cloudGateDetail(weatherGate)}</em>
          </span>
        </div>
        <PanelBoundary label="activity">
          <div className="activity-columns">
            <ActivityStack title="Active deals" items={deals} empty="No active deal events yet" />
            <ActivityStack title="Active trades" items={trades} empty="No active trade events yet" />
          </div>
        </PanelBoundary>
        {latestMessage ? (
          <p className="activity-message">
            <b>{latestMessage.source ?? latestMessage.topic ?? 'live'}</b>
            {latestMessage.headline}
          </p>
        ) : null}
      </div>
    </section>
  )
}

function WeatherStripPanel({ sites, weatherGate }: { sites: WeatherSite[]; weatherGate: WeatherGateState | null }) {
  const clearCount = sites.filter((site) => site.condition === 'clear').length
  const partialCount = sites.filter((site) => site.condition === 'partial').length
  const blockedCount = sites.filter((site) => site.condition === 'blocked').length
  const pendingCount = sites.filter((site) => site.condition === 'unknown').length
  return (
    <section className="weather-strip" aria-label="Live site weather and cloud cover">
      <div className="weather-strip-inner">
        <div className="eyebrow">Live Weather · Site Cloud Cover</div>
        {sites.length ? (
          <>
            <div className="weather-strip-summary">
              <span><b>{sites.length}</b> sites</span>
              <span className="ok"><span className="weather-dot clear" />{clearCount} clear</span>
              {partialCount > 0 ? (
                <span className="warn"><span className="weather-dot partial" />{partialCount} partial</span>
              ) : null}
              <span className="bad"><span className="weather-dot blocked" />{blockedCount} blocked</span>
              {pendingCount > 0 && clearCount === 0 && partialCount === 0 && blockedCount === 0 ? (
                <span><span className="weather-dot" />{pendingCount} awaiting</span>
              ) : null}
            </div>
            <div className="weather-list" aria-live="polite">
              {sites.map((site) => (
                <div className={`weather-row ${site.condition}`} key={site.key}>
                  <span className={`weather-dot ${site.condition}`} />
                  <span className="weather-copy">
                    <b>{site.name}</b>
                    <em>
                      <small>{site.role === 'transmitter' ? 'Transmitter' : 'Receiver'}</small>
                      {site.link ?? weatherConditionLabel(site.condition)}
                    </em>
                  </span>
                  <strong className="weather-cloud">
                    {site.cloudCoverPct === undefined ? '—' : `${Math.round(site.cloudCoverPct)}%`}
                    <small>cloud</small>
                  </strong>
                </div>
              ))}
            </div>
          </>
        ) : (
          <div className="weather-empty">
            {weatherGate
              ? 'Beam Router online · waiting for per-site cloud cover readings'
              : 'Waiting for live weather and Beam Router payloads'}
          </div>
        )}
      </div>
    </section>
  )
}

// Contains a render error so one bad panel can't blank + infinite-loop the whole
// app (React rethrows the entire tree on every stream tick otherwise).
class PanelBoundary extends Component<{ children: ReactNode; label?: string }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() { return { failed: true } }
  componentDidCatch() { /* swallow — boundary already shows a fallback */ }
  render() {
    if (this.state.failed) return <div className="activity-empty">⚠ {this.props.label ?? 'panel'} unavailable</div>
    return this.props.children
  }
}

function ActivityStack({ title, items, empty }: { title: string; items: EnergyActivity[]; empty: string }) {
  const list = (Array.isArray(items) ? items : []).filter((it): it is EnergyActivity => !!it && typeof it === 'object')
  return (
    <div className="activity-stack">
      <h2>{title}</h2>
      {list.length ? list.map((item, i) => {
        let subtitle = ''
        let mw = '—'
        try { subtitle = activitySubtitle(item) } catch { subtitle = '' }
        try { mw = formatMwShort(item.mw) } catch { mw = '—' }
        return (
          <div className="activity-item" key={item.id ?? `${item.name ?? 'item'}-${item.route ?? i}`}>
            <span>
              <b>{item.name ?? '—'}</b>
              <em>{subtitle}</em>
            </span>
            <strong>{mw}</strong>
          </div>
        )
      }) : (
        <div className="activity-empty">{empty}</div>
      )}
    </div>
  )
}

function EnergyRelayPanel({ energy, status, receiverFleet }: { energy: EnergyData | null; status: EnergyLoadState; receiverFleet: ReceiverFleetState | null }) {
  const continents = [...(energy?.continents ?? [])]
    .sort((a, b) => (b.simulation_transferable_gw ?? 0) - (a.simulation_transferable_gw ?? 0))
  const routeCount = continents.length
  const routeLabel = routeCount === 1 ? '1 corridor' : `${routeCount} corridors`
  const emptyLabel = energyEmptyLabel(status)
  return (
    <section className="energy-relay" aria-label="Continental energy receivers">
      <div className="energy-relay-inner">
        <div className="eyebrow">atlasenergy.com · Energy Relay Route Book</div>
        <div className="energy-total">
          <b>{formatGw(energy?.total_simulation_transferable_gw)}</b>
          <span>simulation GW</span>
        </div>
        <p className="energy-source">{routeLabel} · Real OWID/Ember/IEA demand + generation baselines · fictional ATLAS transfer corridors</p>
        <div className="energy-list" aria-live="polite">
          {continents.length === 0 ? (
            <div className={`energy-row dim ${status === 'offline' ? 'offline' : ''}`}>
              <span>
                <b>{emptyLabel.title}</b>
                <em>{emptyLabel.detail}</em>
              </span>
              <strong>{emptyLabel.status}</strong>
            </div>
          ) : continents.map((item) => (
            <div className="energy-row" key={item.id}>
              <span className="energy-route-copy">
                <b>{item.continent} → {item.destination_continent ?? item.receiver?.continent ?? 'receiver'}</b>
                <em>
                  <small>Producer site</small>
                  {item.source_name ?? item.continent}
                </em>
                <em>
                  <small>Receiver site</small>
                  {item.receiver?.name ?? 'receiver pending'}
                </em>
                <em>
                  <small>Producer signal</small>
                  {item.producer_signal ?? 'producer signal pending'}
                </em>
                <em>
                  <small>Consumer signal</small>
                  {item.receiver?.consumer_signal ?? 'market signal pending'}
                </em>
                <span className="energy-facts">
                  <small>gen {formatTwh(item.generation_twh)}</small>
                  <small>demand {formatTwh(item.demand_twh)}</small>
                  <small>balance {formatSignedTwh(item.net_generation_balance_twh)}</small>
                  <small>data center {formatDataCenterDemand(item)}</small>
                  <small>load {formatMw(item.receiver?.target_load_mw)}</small>
                  <small>battery {formatGwh(item.receiver?.battery_gwh)}</small>
                </span>
              </span>
              <strong>{formatGw(item.simulation_transferable_gw)} GW</strong>
            </div>
          ))}
        </div>
        {receiverFleet && receiverFleet.fleet.length > 0 ? (
          <div className="energy-list battery-fleet" aria-live="polite" aria-label="Battery receiver fleet">
            <div className="energy-subhead">Receiver Battery Fleet · Live Dispatch</div>
            {receiverFleet.summary ? <p className="energy-source">{receiverFleet.summary}</p> : null}
            {receiverFleet.fleet.map((battery) => (
              <div className="energy-row" key={battery.name}>
                <span className="energy-route-copy">
                  <b>{battery.name}</b>
                  <span className="energy-facts">
                    <small>soc {formatPct(battery.battery_soc)}</small>
                    <small>stored {formatMwh(battery.stored_mwh)}</small>
                    <small>dispatch {formatMw(battery.dispatched_to_grid_mw)}</small>
                    <small>demand {formatMw(battery.demand_mw)}</small>
                  </span>
                </span>
                <strong>{formatMw(battery.dispatched_to_grid_mw)}</strong>
              </div>
            ))}
          </div>
        ) : continents.length > 0 ? (
          <div className="energy-list battery-fleet" aria-label="Battery receiver fleet">
            <div className="energy-subhead">Receiver Battery Fleet · Live Dispatch</div>
            <p className="energy-source battery-fleet-empty">
              {receiverFleet?.summary ?? 'Receiver batteries online · awaiting live SOC + grid-dispatch telemetry from the Beam Router.'}
            </p>
          </div>
        ) : null}
      </div>
    </section>
  )
}

function MobileFeedToggle({ count, open, onToggle }: { count: number; open: boolean; onToggle: () => void }) {
  return (
    <button
      type="button"
      className="feed-toggle"
      aria-pressed={open}
      onClick={onToggle}
      onPointerDown={(e) => e.stopPropagation()}
    >
      <svg width="14" height="14" viewBox="0 0 14 14" fill="none" aria-hidden="true">
        <path d={open ? 'M10 4L7 7L10 10' : 'M4 4L7 7L4 10'} stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
      {count > 0 ? `${count} reports` : 'Reports'}
    </button>
  )
}

function AgentReportCard({ item, topic }: { item: MailboxItem; topic: TopicKey }) {
  const tone = item.urgency ?? item.risk_level ?? 'nominal'
  const detail = item.details ?? item.detail ?? item.recommended_action
  return (
    <article className="agent-report">
      <header>
        <span className="agent-report-topic" style={{ color: TOPIC_META[topic].color }}>{TOPIC_META[topic].name}</span>
        <strong>{item.role ?? item.agent_name ?? 'ATLAS Agent'}</strong>
        <em>{tone}</em>
      </header>
      <p>{item.headline}</p>
      {detail ? <small>{detail}</small> : null}
      {(item.deal || item.trade || item.weather) ? (
        <div className="report-live-state">
          {item.deal ? <span>Deal: <b>{item.deal.name}</b></span> : null}
          {item.trade ? <span>Trade: <b>{item.trade.route ?? item.trade.name}</b></span> : null}
          {item.weather ? <span>{cloudGateDetail(item.weather)}</span> : null}
        </div>
      ) : null}
      <div className="agent-report-tools">
        {item.tool_chain.map((tool) => (
          <span key={tool}>{tool}</span>
        ))}
      </div>
      {(item.ms || item.tps) ? (
        <footer>
          {item.ms ? <span>{Math.round(item.ms).toLocaleString()} ms</span> : null}
          {item.tps ? <span>{Math.round(item.tps).toLocaleString()} tok/s</span> : null}
        </footer>
      ) : null}
    </article>
  )
}

function liveWebSocketUrl() {
  const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
  return `${protocol}//${window.location.host}/api/stream/ws`
}

function streamTransportLabel(value: StreamTransport) {
  switch (value) {
    case 'websocket': return 'WS'
    case 'sse': return 'SSE fallback'
    case 'offline': return 'offline'
    default: return 'connecting'
  }
}

function normalizeLiveStateUpdate(
  msg: Record<string, unknown>,
  item: Record<string, unknown>,
  topic?: AgentTopic,
): LiveStateUpdate {
  const now = Date.now()
  const inferred = inferEnergyActivities(msg, item, topic, now)
  return {
    messages: [
      ...normalizePersistedMessages(msg, item, topic, now),
      ...normalizePersistedHistoryMessages(msg.messages, now),
    ],
    deals: [
      ...normalizeActivityList(msg.active_deals, 'deal', now),
      ...normalizeActivityList(item.active_deals, 'deal', now),
      ...normalizeActivityList(msg.deals, 'deal', now),
      ...normalizeActivityList(item.deals, 'deal', now),
      ...normalizeActivityList(msg.deal, 'deal', now),
      ...normalizeActivityList(item.deal, 'deal', now),
      ...normalizePersistedEnergyDeals(msg.energy_deals, now),
      ...inferred.deals,
    ],
    trades: [
      ...normalizeActivityList(msg.trades, 'trade', now),
      ...normalizeActivityList(item.trades, 'trade', now),
      ...normalizeActivityList(msg.trade, 'trade', now),
      ...normalizeActivityList(item.trade, 'trade', now),
      ...inferred.trades,
    ],
    weather: normalizeWeatherGateState(msg, item, now),
  }
}

function normalizePersistedMessages(
  msg: Record<string, unknown>,
  item: Record<string, unknown>,
  topic: AgentTopic | undefined,
  now: number,
): PersistedLiveMessage[] {
  const type = stringOrUndefined(msg.type)
  const headline = stringOrUndefined(item.headline)
    ?? stringOrUndefined(item.title)
    ?? stringOrUndefined(msg.headline)
    ?? stringOrUndefined(msg.message)
  if (!headline || (type !== 'message' && type !== 'persisted_message' && type !== 'finding')) return []
  return [{
    id: stringOrUndefined(item.id) ?? stringOrUndefined(msg.id) ?? `${topic ?? 'live'}-${now}`,
    topic,
    headline,
    detail: detailString(item.details) ?? detailString(item.detail) ?? detailString(msg.details),
    source: stringOrUndefined(item.role) ?? stringOrUndefined(item.agent_name) ?? stringOrUndefined(msg.source),
    updatedAt: now,
  }]
}

function normalizePersistedHistoryMessages(value: unknown, now: number): PersistedLiveMessage[] {
  if (!Array.isArray(value)) return []
  return value.flatMap((entry, index) => {
    const record = objectOrUndefined(entry)
    if (!record) return []
    const payload = objectOrUndefined(record.payload) ?? record
    const payloadItem = objectOrUndefined(payload.item) ?? payload
    const topic = normalizeAgentTopic(payload.topic ?? record.topic)
    const headline = stringOrUndefined(payloadItem.headline)
      ?? stringOrUndefined(payloadItem.title)
      ?? stringOrUndefined(record.title)
      ?? stringOrUndefined(payload.headline)
      ?? stringOrUndefined(payload.message)
    if (!headline) return []
    return [{
      id: idString(record.id) ?? idString(payload.id) ?? `history-${now}-${index}`,
      topic,
      headline,
      detail: detailString(payloadItem.details) ?? detailString(payloadItem.detail) ?? detailString(payload.details),
      source: stringOrUndefined(payloadItem.role)
        ?? stringOrUndefined(payloadItem.agent_name)
        ?? stringOrUndefined(payload.source),
      updatedAt: parseTimestamp(record.ts) ?? now,
    }]
  })
}

function normalizePersistedEnergyDeals(value: unknown, now: number): EnergyActivity[] {
  if (!Array.isArray(value)) return []
  return value.flatMap((entry) => normalizePersistedEnergyDeal(entry, now))
}

function normalizePersistedEnergyDeal(value: unknown, now: number): EnergyActivity[] {
  const item = objectOrUndefined(value)
  if (!item) return []

  const payload = objectOrUndefined(item.payload)
  const payloadActivity = payload ? normalizeActivityObject(payload, 'deal', now)[0] : undefined
  const sourceName = stringOrUndefined(item.source_name)
    ?? endpointName(payload?.source)
    ?? stringOrUndefined(payload?.source_name)
    ?? stringOrUndefined(payload?.chosen_transmitter)
    ?? stringOrUndefined(payload?.source_hub)
  const receiverName = stringOrUndefined(item.receiver_name)
    ?? endpointName(payload?.receiver)
    ?? stringOrUndefined(payload?.receiver_name)
    ?? stringOrUndefined(payload?.chosen_receiver)
    ?? stringOrUndefined(payload?.receiver_hub)
  const routeParts = [sourceName, receiverName].filter(Boolean)
  const route = payloadActivity?.route
    ?? (routeParts.length ? routeParts.join(' -> ') : undefined)
    ?? continentRoute(item)
    ?? continentRoute(payload)
  const name = payloadActivity?.name
    ?? (sourceName && receiverName ? `${sourceName} -> ${receiverName}` : undefined)
    ?? stringOrUndefined(item.deal_type)
    ?? 'Energy deal'
  const sceneDeal = payload
    ? normalizeSceneEnergyDeal(payload) ?? normalizeSceneEnergyDeal(item)
    : normalizeSceneEnergyDeal(item)

  return [{
    id: idString(item.id) ?? payloadActivity?.id,
    name,
    route: route || undefined,
    status: payloadActivity?.status ?? stringOrUndefined(item.status) ?? 'active',
    mw: numberOrUndefined(item.delivered_mw)
      ?? numberOrUndefined(item.estimated_mw)
      ?? gwToMw(item.transferable_gw)
      ?? payloadActivity?.mw,
    detail: [
      stringOrUndefined(item.deal_type),
      stringOrUndefined(item.continent),
      stringOrUndefined(item.receiver_continent),
    ].filter(Boolean).join(' · ') || payloadActivity?.detail,
    updatedAt: parseTimestamp(item.ts) ?? now,
    sceneDeal,
  }]
}

function normalizeActivityList(value: unknown, kind: 'deal' | 'trade', now: number): EnergyActivity[] {
  if (Array.isArray(value)) return value.flatMap((entry) => normalizeActivityObject(entry, kind, now))
  return normalizeActivityObject(value, kind, now)
}

function normalizeActivityObject(value: unknown, kind: 'deal' | 'trade', now: number): EnergyActivity[] {
  if (typeof value === 'string' && value.trim()) {
    return [{ name: value.trim(), status: 'active', updatedAt: now }]
  }
  if (!value || typeof value !== 'object') return []
  const item = value as Record<string, unknown>
  const activity = objectOrUndefined(kind === 'deal' ? item.deal : item.trade)
  const source = endpointName(item.source)
    ?? stringOrUndefined(item.source)
    ?? stringOrUndefined(item.source_name)
    ?? stringOrUndefined(item.from)
    ?? stringOrUndefined(item.chosen_transmitter)
  const target = endpointName(item.receiver)
    ?? stringOrUndefined(item.receiver)
    ?? stringOrUndefined(item.receiver_name)
    ?? stringOrUndefined(item.target)
    ?? stringOrUndefined(item.to)
    ?? stringOrUndefined(item.chosen_receiver)
  const route = stringOrUndefined(activity?.route)
    ?? stringOrUndefined(item.route)
    ?? stringOrUndefined(item.path)
    ?? (source && target ? `${source} -> ${target}` : undefined)
  const name = stringOrUndefined(activity?.name)
    ?? stringOrUndefined(item.name)
    ?? stringOrUndefined(item.title)
    ?? idString(item.id)
    ?? route
    ?? (kind === 'deal' ? 'Energy deal' : 'Energy trade')
  const sceneDeal = normalizeSceneEnergyDeal(item)
  return [{
    id: idString(activity?.id) ?? idString(item.id) ?? sceneDeal?.route_id,
    name,
    route,
    status: stringOrUndefined(activity?.status) ?? stringOrUndefined(item.status) ?? 'active',
    mw: numberOrUndefined(activity?.mw)
      ?? numberOrUndefined(activity?.delivered_mw)
      ?? numberOrUndefined(item.mw)
      ?? numberOrUndefined(item.delivered_mw)
      ?? numberOrUndefined(item.estimated_mw)
      ?? numberOrUndefined(item.recommended_transfer_mw)
      ?? gwToMw(item.transferable_gw)
      ?? gwToMw(item.simulation_transferable_gw),
    price: stringOrUndefined(activity?.price) ?? stringOrUndefined(item.price) ?? stringOrUndefined(item.price_mwh),
    detail: detailString(activity?.detail)
      ?? detailString(item.detail)
      ?? detailString(item.details)
      ?? detailString(item.market_signal),
    updatedAt: now,
    sceneDeal,
  }]
}

function normalizeSceneEnergyDeal(value: unknown): ActiveEnergyDealVisualInput | undefined {
  const item = objectOrUndefined(value)
  if (!item) return undefined

  const source = normalizeSceneEndpoint(item.source, item, 'source')
  const receiver = normalizeSceneEndpoint(item.receiver, item, 'receiver')
  const routeId = idString(item.route_id) ?? idString(item.id) ?? routeIdFromEndpoints(source, receiver)
  const deliveredMw = numberOrUndefined(item.delivered_mw)
    ?? numberOrUndefined(item.estimated_mw)
    ?? numberOrUndefined(item.recommended_transfer_mw)
    ?? gwToMw(item.transferable_gw)
    ?? gwToMw(item.simulation_transferable_gw)
  const status = stringOrUndefined(item.status)
    ?? (booleanOrUndefined(item.clear_sky) === false ? 'cloud_blocked' : undefined)
    ?? (booleanOrUndefined(item.beam_active) === false ? 'waiting' : undefined)
    ?? (deliveredMw !== undefined ? 'active' : undefined)
  const cloudCover = normalizeSceneCloudCover(item.cloud_cover)
    ?? normalizeSceneCloudCover(item.cloud_cover_pct)
    ?? normalizeSceneCloudCover({
      source_pct: item.cloud_tx_pct,
      receiver_pct: item.cloud_rx_pct,
      max_pct: item.cloud_cover_pct,
      clear: item.clear_sky,
    })
    ?? normalizeSceneCloudCover(objectOrUndefined(item.weather)?.cloud_cover_pct)

  if (!routeId && !source && !receiver && deliveredMw === undefined && !status && cloudCover === undefined) {
    return undefined
  }

  return {
    route_id: routeId,
    source,
    receiver,
    delivered_mw: deliveredMw,
    status,
    cloud_cover: cloudCover,
  }
}

function normalizeSceneEndpoint(
  value: unknown,
  fallback: Record<string, unknown>,
  side: 'source' | 'receiver',
): ActiveEnergyDealVisualInput['source'] | undefined {
  const item = objectOrUndefined(value)
  const name = endpointName(item)
    ?? stringOrUndefined(fallback[`${side}_name`])
    ?? (side === 'source' ? stringOrUndefined(fallback.chosen_transmitter) : stringOrUndefined(fallback.chosen_receiver))
    ?? (side === 'source' ? stringOrUndefined(fallback.source_hub) : stringOrUndefined(fallback.receiver_hub))
  const lat = numberOrUndefined(item?.lat)
    ?? numberOrUndefined(fallback[`${side}_lat`])
    ?? (side === 'source' ? numberOrUndefined(fallback.lat) : numberOrUndefined(fallback.receiver_lat))
  const lon = numberOrUndefined(item?.lon)
    ?? numberOrUndefined(fallback[`${side}_lon`])
    ?? (side === 'source' ? numberOrUndefined(fallback.lon) : numberOrUndefined(fallback.receiver_lon))

  if (!name && lat === undefined && lon === undefined) return undefined
  return { name, lat, lon }
}

function normalizeSceneCloudCover(value: unknown): ActiveEnergyDealVisualInput['cloud_cover'] | undefined {
  const asNumber = numberOrUndefined(value)
  if (asNumber !== undefined) return asNumber

  const item = objectOrUndefined(value)
  if (!item) return undefined
  const cloudCover = {
    source_pct: numberOrUndefined(item.source_pct),
    receiver_pct: numberOrUndefined(item.receiver_pct),
    tx_pct: numberOrUndefined(item.tx_pct),
    rx_pct: numberOrUndefined(item.rx_pct),
    cloud_tx_pct: numberOrUndefined(item.cloud_tx_pct),
    cloud_rx_pct: numberOrUndefined(item.cloud_rx_pct),
    max_pct: numberOrUndefined(item.max_pct),
    clear: booleanOrUndefined(item.clear),
    blocked: booleanOrUndefined(item.blocked),
  }
  const hasSignal = Object.values(cloudCover).some((entry) => entry !== undefined)
  return hasSignal ? cloudCover : undefined
}

function normalizeWeatherGateFromList(value: unknown, now: number): WeatherGateState | undefined {
  if (!Array.isArray(value)) return undefined
  for (const entry of value) {
    const item = objectOrUndefined(entry)
    if (!item) continue
    const gate = normalizeWeatherGateState(item, item, now)
    if (gate) return gate
  }
  return undefined
}

function inferEnergyActivities(
  msg: Record<string, unknown>,
  item: Record<string, unknown>,
  topic: AgentTopic | undefined,
  now: number,
): { deals: EnergyActivity[]; trades: EnergyActivity[] } {
  if (topic !== 'energy' && msg.type !== 'grid' && msg.type !== 'receivers') return { deals: [], trades: [] }
  const deals: EnergyActivity[] = []
  const trades: EnergyActivity[] = []
  const topMarket = stringOrUndefined(item.top_market) ?? detailString(item.top_market)
  const marketSignal = stringOrUndefined(item.market_signal) ?? detailString(item.market_signal)
  if (topMarket || marketSignal) {
    deals.push({
      name: topMarket ?? 'Energy market signal',
      route: marketSignal,
      status: 'active',
      mw: numberOrUndefined(item.estimated_mw),
      detail: detailString(item.recommended_action) ?? detailString(item.details),
      updatedAt: now,
    })
  }

  const sourceHub = stringOrUndefined(item.source_hub)
  const receiverHub = stringOrUndefined(item.receiver_hub)
  if (sourceHub || receiverHub) {
    trades.push({
      name: 'Hub relay trade',
      route: [sourceHub, receiverHub].filter(Boolean).join(' -> '),
      status: 'active',
      mw: numberOrUndefined(item.transferable_gw) === undefined
        ? undefined
        : numberOrUndefined(item.transferable_gw)! * 1000,
      detail: detailString(item.battery_plan) ?? detailString(item.details),
      updatedAt: now,
    })
  }

  const tx = stringOrUndefined(item.chosen_transmitter)
  const rx = stringOrUndefined(item.chosen_receiver)
  const beamActive = booleanOrUndefined(item.beam_active)
  const deliveredMw = numberOrUndefined(item.delivered_mw) ?? numberOrUndefined(item.estimated_mw)
  if (tx || rx || deliveredMw !== undefined || beamActive !== undefined) {
    trades.push({
      name: 'Orbital beam trade',
      route: [tx, rx].filter(Boolean).join(' -> ') || undefined,
      status: beamActive === false ? 'waiting' : 'active',
      mw: deliveredMw,
      detail: detailString(item.rationale) ?? detailString(item.details),
      updatedAt: now,
    })
  }

  return { deals, trades }
}

function normalizeWeatherGateState(
  msg: Record<string, unknown>,
  item: Record<string, unknown>,
  now: number,
): WeatherGateState | undefined {
  const raw = objectOrUndefined(item.weather)
    ?? objectOrUndefined(msg.weather)
    ?? objectOrUndefined(item.cloud_gate)
    ?? objectOrUndefined(msg.cloud_gate)
    ?? {}
  const transmitter = stringOrUndefined(raw.transmitter)
    ?? stringOrUndefined(raw.chosen_transmitter)
    ?? stringOrUndefined(item.chosen_transmitter)
  const receiver = stringOrUndefined(raw.receiver)
    ?? stringOrUndefined(raw.chosen_receiver)
    ?? stringOrUndefined(item.chosen_receiver)
  const cloudCoverPct = numberOrUndefined(raw.cloud_cover_pct)
    ?? numberOrUndefined(raw.cloud)
    ?? numberOrUndefined(item.cloud_cover_pct)
    ?? numberOrUndefined(item.cloud_tx_pct)
  const clear = booleanOrUndefined(raw.clear)
    ?? booleanOrUndefined(raw.clear_sky)
    ?? booleanOrUndefined(item.clear_sky)
  const beamActive = booleanOrUndefined(raw.beam_active)
    ?? booleanOrUndefined(item.beam_active)
    ?? booleanOrUndefined(msg.beam_active)
  const deliveredMw = numberOrUndefined(raw.delivered_mw)
    ?? numberOrUndefined(item.delivered_mw)
    ?? numberOrUndefined(msg.delivered_mw)
    ?? numberOrUndefined(item.estimated_mw)
  const lossPct = numberOrUndefined(raw.loss_pct)
    ?? numberOrUndefined(item.loss_pct)
    ?? numberOrUndefined(msg.loss_pct)
  const hasGateSignal = transmitter
    || receiver
    || cloudCoverPct !== undefined
    || clear !== undefined
    || beamActive !== undefined
    || deliveredMw !== undefined
    || lossPct !== undefined
  if (!hasGateSignal) return undefined
  return { transmitter, receiver, cloudCoverPct, clear, beamActive, deliveredMw, lossPct, updatedAt: now }
}

function normalizeReceiverFleet(
  msg: Record<string, unknown>,
  item: Record<string, unknown>,
  now: number,
): ReceiverFleetState | undefined {
  const rawFleet = Array.isArray(item.fleet)
    ? item.fleet
    : Array.isArray(msg.fleet)
      ? msg.fleet
      : undefined
  if (!rawFleet) return undefined
  const fleet = rawFleet.flatMap((entry) => {
    const battery = objectOrUndefined(entry)
    const name = battery ? stringOrUndefined(battery.name) : undefined
    if (!battery || !name) return []
    return [{
      name,
      lat: numberOrUndefined(battery.lat),
      lon: numberOrUndefined(battery.lon),
      battery_soc: numberOrUndefined(battery.battery_soc),
      stored_mwh: numberOrUndefined(battery.stored_mwh) ?? numberOrUndefined(battery.battery_capacity_mwh),
      dispatched_to_grid_mw: numberOrUndefined(battery.dispatched_to_grid_mw),
      demand_mw: numberOrUndefined(battery.demand_mw),
    }]
  })
  const summary = stringOrUndefined(item.dispatch)
    ?? detailString(item.dispatch)
    ?? stringOrUndefined(item.summary)
    ?? detailString(item.summary)
    ?? stringOrUndefined(msg.dispatch)
    ?? detailString(msg.dispatch)
  if (!fleet.length && !summary) return undefined
  return { summary, fleet, updatedAt: now }
}

function mergeLiveMessages(prev: PersistedLiveMessage[], updates: PersistedLiveMessage[]) {
  const byId = new Map(prev.map((item) => [item.id, item]))
  for (const update of updates) byId.set(update.id, { ...byId.get(update.id), ...update })
  return [...byId.values()].sort((a, b) => b.updatedAt - a.updatedAt).slice(0, 12)
}

function mergeEnergyActivities(prev: EnergyActivity[], updates: EnergyActivity[]) {
  const byId = new Map(prev.map((item) => [energyActivityKey(item), item]))
  for (const update of updates) {
    const key = energyActivityKey(update)
    byId.set(key, { ...byId.get(key), ...update })
  }
  return [...byId.values()].sort((a, b) => b.updatedAt - a.updatedAt).slice(0, 10)
}

function energyActivityKey(item: EnergyActivity) {
  return item.id ?? `${item.name}|${item.route ?? ''}`
}

function isActiveEnergyActivity(item: EnergyActivity) {
  const status = item.status?.toLowerCase()
  return !status || !['stopped', 'closed', 'cancelled', 'canceled', 'inactive', 'expired'].includes(status)
}

// Collapses the partial-route duplicates that the same beam/hub event can spawn
// (e.g. three "Orbital beam trade" rows where one has a full "A -> B" route and
// the others only carry a single endpoint or none). Within each name group the
// richest, most informative entry wins so the activity stacks stay readable.
function dedupeEnergyActivities(items: EnergyActivity[]): EnergyActivity[] {
  const byName = new Map<string, EnergyActivity>()
  const order: string[] = []
  for (const item of items) {
    const key = item.id ?? item.name
    const existing = byName.get(key)
    if (!existing) {
      byName.set(key, item)
      order.push(key)
    } else if (activityRichness(item) > activityRichness(existing)) {
      byName.set(key, { ...existing, ...item })
    }
  }
  return order.map((key) => byName.get(key)!)
}

function activityRichness(item: EnergyActivity): number {
  let score = 0
  const route = item.route?.trim()
  if (route && !isStatusWord(route)) {
    score += route.includes('->') ? 3 : 1
  }
  if (item.mw !== undefined) score += 1
  if (item.detail?.trim()) score += 1
  return score
}

// Surfaces the per-site weather already arriving on the active scene deals
// (source/receiver + cloud_cover telemetry) and the gate-level WeatherGateState.
// Wires existing state only — no synthetic data.
function buildWeatherSites(
  deals: ActiveEnergyDealVisualInput[],
  gate: WeatherGateState | null,
): WeatherSite[] {
  const sites: WeatherSite[] = []
  const seen = new Set<string>()

  const push = (
    role: WeatherSite['role'],
    name: string | undefined,
    route: string | undefined,
    counterpart: string | undefined,
    cloudCoverPct: number | undefined,
    condition: WeatherCondition,
  ) => {
    const trimmed = name?.trim()
    if (!trimmed) return
    const key = `${role}:${trimmed.toLowerCase()}`
    if (seen.has(key)) return
    seen.add(key)
    // Show the counterpart endpoint per row (→ receiver / ← transmitter)
    // rather than echoing the full route, which already repeats this site's
    // own name and overflows the row.
    const peer = counterpart?.trim()
    const link = peer
      ? role === 'transmitter' ? `→ ${peer}` : `← ${peer}`
      : undefined
    sites.push({ key, role, name: trimmed, route, link, cloudCoverPct, condition })
  }

  for (const deal of deals) {
    const cloudPct = energyDealCloudCoverPercent(deal.cloud_cover) ?? undefined
    const status = deal.status?.toLowerCase() ?? ''
    const blocked = status.includes('block') || status.includes('cloud')
    const condition = weatherConditionFromPct(cloudPct, blocked)
    const route = [deal.source?.name, deal.receiver?.name].filter(Boolean).join(' -> ') || undefined
    push('transmitter', deal.source?.name, route, deal.receiver?.name, cloudPct, condition)
    push('receiver', deal.receiver?.name, route, deal.source?.name, cloudPct, condition)
  }

  if (gate) {
    const route = [gate.transmitter, gate.receiver].filter(Boolean).join(' -> ') || undefined
    const blocked = gate.clear === false || gate.beamActive === false
    const condition = weatherConditionFromPct(
      gate.cloudCoverPct,
      blocked,
      gate.clear === true || gate.beamActive === true,
    )
    push('transmitter', gate.transmitter, route, gate.receiver, gate.cloudCoverPct, condition)
    push('receiver', gate.receiver, route, gate.transmitter, gate.cloudCoverPct, condition)
  }

  return sites
}

function weatherConditionFromPct(
  cloudCoverPct: number | undefined,
  blocked = false,
  clear = false,
): WeatherCondition {
  if (blocked) return 'blocked'
  if (cloudCoverPct === undefined) return clear ? 'clear' : 'unknown'
  if (cloudCoverPct >= 70) return 'blocked'
  if (cloudCoverPct >= 30) return 'partial'
  return 'clear'
}

function weatherConditionLabel(condition: WeatherCondition) {
  switch (condition) {
    case 'clear': return 'Clear sky · beam available'
    case 'partial': return 'Partial cloud · degraded'
    case 'blocked': return 'Clouded · beam blocked'
    default: return 'Awaiting cloud reading'
  }
}

function cloudGateDetail(gate: WeatherGateState | null | undefined) {
  if (!gate) return 'Waiting for live weather and Beam Router payloads'
  const parts = [
    [gate.transmitter, gate.receiver].filter(Boolean).join(' -> '),
    gate.cloudCoverPct === undefined ? undefined : `${Math.round(gate.cloudCoverPct)}% cloud`,
    gate.deliveredMw === undefined ? undefined : `${formatMwShort(gate.deliveredMw)} delivered`,
    gate.lossPct === undefined ? undefined : `${Math.round(gate.lossPct)}% loss`,
  ].filter((part): part is string => !!part)
  if (parts.length) return parts.join(' · ')
  return gate.clear || gate.beamActive ? 'Clear-sky route available' : 'Beam route waiting on weather'
}

function formatMwShort(value?: number) {
  if (value === undefined) return '—'
  if (value >= 1000) return `${(value / 1000).toFixed(value >= 10_000 ? 0 : 1)} GW`
  return `${Math.round(value).toLocaleString()} MW`
}

// Secondary line for an energy deal/trade row. Avoids echoing the row name and
// never surfaces a bare status keyword (e.g. "active") as if it were a route.
function activitySubtitle(item: EnergyActivity): string {
  const route = item.route?.trim()
  if (route && route !== item.name && !isStatusWord(route)) return route
  const detail = item.detail?.trim()
  if (detail && detail !== item.name) return detail
  return humanizeStatus(item.status)
}

function isStatusWord(value: string): boolean {
  return ['active', 'waiting', 'stopped', 'closed', 'inactive', 'pending'].includes(value.toLowerCase())
}

function humanizeStatus(status?: string): string {
  switch (status?.toLowerCase()) {
    case 'waiting': return 'Waiting on weather'
    case 'stopped':
    case 'closed':
    case 'inactive': return 'Idle'
    default: return 'Live route'
  }
}

function normalizeTopicKey(value: unknown): TopicKey | null {
  if (value === 'seismic' || value === 'orbital' || value === 'energy') return value
  return null
}

function normalizeAgentTopic(value: unknown, fallback?: AgentTopic): AgentTopic | undefined {
  const topic = normalizeTopicKey(value)
  if (topic) return topic
  if (value === 'coordinator') return 'coordinator'
  return fallback
}

function normalizeMailboxItem(
  msg: Record<string, unknown>,
  item: Record<string, unknown>,
  topic: TopicKey,
): MailboxItem {
  const liveState = normalizeLiveStateUpdate(msg, item, topic)
  const id = stringOrUndefined(item.id) ?? stringOrUndefined(msg.id)
  const role = stringOrUndefined(item.role) ?? stringOrUndefined(msg.role)
  const agentName = stringOrUndefined(item.agent_name) ?? stringOrUndefined(msg.agent_name)
  const toolChain = normalizeStringArray(item.tool_chain)
    ?? normalizeStringArray(msg.tool_chain)
    ?? normalizeStringArray(item.tools_used)
    ?? normalizeStringArray(msg.tools_used)
    ?? ['backend_event']
  return {
    id,
    agent_name: agentName,
    role,
    tool_chain: toolChain,
    headline: stringOrUndefined(item.headline)
      ?? stringOrUndefined(item.title)
      ?? `${role ?? TOPIC_META[topic].name} finding`,
    details: detailString(item.details)
      ?? detailString(item.rationale)
      ?? detailString(item.recommended_action),
    detail: detailString(item.detail),
    risk_level: stringOrUndefined(item.risk_level),
    urgency: stringOrUndefined(item.urgency),
    recommended_action: detailString(item.recommended_action),
    ms: numberOrUndefined(item.ms),
    tps: numberOrUndefined(item.tps),
    deal: liveState.deals[0],
    trade: liveState.trades[0],
    weather: liveState.weather,
    beam_active: booleanOrUndefined(item.beam_active),
    clear_sky: booleanOrUndefined(item.clear_sky),
    chosen_transmitter: stringOrUndefined(item.chosen_transmitter),
    chosen_receiver: stringOrUndefined(item.chosen_receiver),
    delivered_mw: numberOrUndefined(item.delivered_mw),
    loss_pct: numberOrUndefined(item.loss_pct),
    estimated_mw: numberOrUndefined(item.estimated_mw),
  }
}

function normalizeAgentEvidenceFromMessage(
  msg: Record<string, unknown>,
  fallbackTopic?: AgentTopic,
): AgentEvidence[] {
  if (Array.isArray(msg.agents)) {
    return msg.agents.flatMap((agent) => {
      if (!agent || typeof agent !== 'object') return []
      return normalizeSingleAgentEvidence(agent as Record<string, unknown>, fallbackTopic)
    })
  }

  const item = msg.item
  if (item && typeof item === 'object') {
    return normalizeSingleAgentEvidence(
      { ...msg, ...(item as Record<string, unknown>) },
      fallbackTopic,
    )
  }

  return normalizeSingleAgentEvidence(msg, fallbackTopic)
}

function normalizeSingleAgentEvidence(
  raw: Record<string, unknown>,
  fallbackTopic?: AgentTopic,
): AgentEvidence[] {
  const role = stringOrUndefined(raw.role)
  const agentName = stringOrUndefined(raw.agent_name)
  const toolChain = normalizeStringArray(raw.tool_chain)
    ?? normalizeStringArray(raw.tools_used)
    ?? []
  const topic = normalizeAgentTopic(raw.topic, fallbackTopic)

  if (!role && !agentName && toolChain.length === 0) return []

  const key = stringOrUndefined(raw.id)
    ?? slugRole(role ?? agentName ?? toolChain.join('-') ?? 'agent')
  return [{
    key,
    agentName,
    role,
    topic,
    status: normalizeAgentStatus(raw.status),
    toolChain,
    details: detailString(raw.details) ?? detailString(raw.headline),
    updatedAt: Date.now(),
  }]
}

function mergeAgentEvidence(
  prev: Record<string, AgentEvidence>,
  updates: AgentEvidence[],
): Record<string, AgentEvidence> {
  const next = { ...prev }
  for (const update of updates) {
    const existing = next[update.key]
    next[update.key] = {
      ...existing,
      ...update,
      agentName: update.agentName ?? existing?.agentName,
      role: update.role ?? existing?.role,
      topic: update.topic ?? existing?.topic,
      status: update.status ?? existing?.status,
      toolChain: update.toolChain.length ? update.toolChain : existing?.toolChain ?? [],
      details: update.details ?? existing?.details,
    }
  }
  return next
}

// Resolves which topics are "live" for display. A topic counts as live when the
// backend explicitly flagged it, when any of its agents reported a running
// status, or when findings have already landed in its mailbox. This keeps the
// dashboard from reading as STOPPED while real findings are streaming in.
function deriveEffectiveTopicState(
  topicState: Record<TopicKey, boolean>,
  mailbox: Record<TopicKey, MailboxItem[]>,
  evidence: Record<string, AgentEvidence>,
): Record<TopicKey, boolean> {
  const runningTopics = new Set<AgentTopic>()
  for (const entry of Object.values(evidence)) {
    if (entry.status === 'running' && entry.topic) runningTopics.add(entry.topic)
  }
  const result = {} as Record<TopicKey, boolean>
  for (const topic of ['seismic', 'orbital', 'energy'] as TopicKey[]) {
    result[topic] = topicState[topic]
      || mailbox[topic].length > 0
      || runningTopics.has(topic)
  }
  return result
}

function buildRosterRows(
  topicState: Record<TopicKey, boolean>,
  mailbox: Record<TopicKey, MailboxItem[]>,
  evidence: Record<string, AgentEvidence>,
): RosterRow[] {
  return AGENT_ROSTER.map((agent) => {
    const byId = evidence[agent.id]
    const byRole = evidence[slugRole(agent.role)]
    const latest = byId ?? byRole
    const topicActive = agent.topic === 'coordinator'
      ? VISIBLE_TOPICS.some((topic) => topicState[topic])
      : topicState[agent.topic]
    const findingCount = agent.topic === 'coordinator'
      ? 0
      : mailbox[agent.topic].filter((item) => {
          const role = item.role ?? item.agent_name ?? ''
          return slugRole(role) === agent.id || role.includes(agent.role)
        }).length
    return {
      id: agent.id,
      role: latest?.role ?? agent.role,
      agentName: latest?.agentName ?? agent.agentName,
      topic: agent.topic,
      active: topicActive,
      status: latest?.status ?? (topicActive ? 'running' : 'stopped'),
      toolChain: latest?.toolChain.length ? latest.toolChain : agent.toolChain,
      details: latest?.details,
      findingCount,
      updatedAt: latest?.updatedAt,
    }
  })
}

function normalizeStringArray(value: unknown): string[] | null {
  if (!Array.isArray(value)) return null
  const strings = value.filter((item): item is string => typeof item === 'string' && item.length > 0)
  return strings.length ? strings : null
}

function normalizeAgentStatus(value: unknown): 'running' | 'stopped' | undefined {
  if (value === 'active' || value === 'running' || value === 'tool-ready' || value === 'complete') return 'running'
  if (value === 'stopped' || value === 'idle') return 'stopped'
  return undefined
}

function stringOrUndefined(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim().length > 0 ? value : undefined
}

function detailString(value: unknown): string | undefined {
  if (typeof value === 'string' && value.trim().length > 0) return value
  if (!value || typeof value !== 'object') return undefined
  try {
    return JSON.stringify(value)
  } catch {
    return undefined
  }
}

function idString(value: unknown): string | undefined {
  if (typeof value === 'string' && value.trim().length > 0) return value
  if (typeof value === 'number' && Number.isFinite(value)) return String(value)
  return undefined
}

function endpointName(value: unknown): string | undefined {
  const item = objectOrUndefined(value)
  return item ? stringOrUndefined(item.name) : undefined
}

function continentRoute(value: unknown): string | undefined {
  const item = objectOrUndefined(value)
  if (!item) return undefined
  const source = stringOrUndefined(item.continent)
  const receiver = stringOrUndefined(item.receiver_continent)
    ?? stringOrUndefined(item.destination_continent)
  return source && receiver ? `${source} -> ${receiver}` : undefined
}

function parseTimestamp(value: unknown): number | undefined {
  const raw = stringOrUndefined(value)
  if (!raw) return undefined
  const timestamp = Date.parse(raw)
  return Number.isFinite(timestamp) ? timestamp : undefined
}

function gwToMw(value: unknown): number | undefined {
  const gw = numberOrUndefined(value)
  return gw === undefined ? undefined : gw * 1000
}

function routeIdFromEndpoints(
  source: ActiveEnergyDealVisualInput['source'] | undefined,
  receiver: ActiveEnergyDealVisualInput['receiver'] | undefined,
): string | undefined {
  if (!source?.name || !receiver?.name) return undefined
  return `${slugRole(source.name)}-${slugRole(receiver.name)}`
}

function slugRole(value: string) {
  return value.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/(^-|-$)/g, '')
}

function normalizeProviderMode(value: string): ProviderMode {
  if (value === 'cerebras' || value === 'lmstudio' || value === 'parallel') return value
  return 'backend'
}

function normalizeProviderKey(value: string): ProviderKey {
  return value === 'lmstudio' ? 'lmstudio' : 'cerebras'
}

function normalizeProviders(value: unknown[]): ProviderStatus[] {
  const byProvider = new Map(DEFAULT_PROVIDERS.map((provider) => [provider.provider, provider]))
  for (const raw of value) {
    if (!raw || typeof raw !== 'object') continue
    const item = raw as Record<string, unknown>
    const provider = normalizeProviderKey(String(item.provider ?? ''))
    byProvider.set(provider, {
      ...byProvider.get(provider),
      provider,
      model: typeof item.model === 'string' ? item.model : byProvider.get(provider)?.model,
      configured: typeof item.configured === 'boolean' ? item.configured : byProvider.get(provider)?.configured,
      selected: typeof item.selected === 'boolean' ? item.selected : byProvider.get(provider)?.selected,
      primary: typeof item.primary === 'boolean' ? item.primary : byProvider.get(provider)?.primary,
      calls: numberOrUndefined(item.calls) ?? byProvider.get(provider)?.calls,
      errors: numberOrUndefined(item.errors) ?? byProvider.get(provider)?.errors,
      avg_ms: numberOrUndefined(item.avg_ms) ?? byProvider.get(provider)?.avg_ms,
      last_ms: numberOrUndefined(item.last_ms) ?? byProvider.get(provider)?.last_ms,
      last_tps: numberOrUndefined(item.last_tps) ?? byProvider.get(provider)?.last_tps,
      last_tokens: numberOrUndefined(item.last_tokens) ?? byProvider.get(provider)?.last_tokens,
    })
  }
  return sortProviders([...byProvider.values()])
}

function normalizeEnergyData(value: EnergyData): EnergyData {
  const continents = Array.isArray(value.continents)
    ? value.continents.map(normalizeEnergyContinent).filter(Boolean) as EnergyContinentStatus[]
    : []
  return {
    ts: typeof value.ts === 'string' ? value.ts : undefined,
    total_simulation_transferable_gw: numberOrUndefined(value.total_simulation_transferable_gw),
    scenario_label: typeof value.scenario_label === 'string' ? value.scenario_label : undefined,
    continents,
  }
}

function normalizeEnergyContinent(raw: unknown): EnergyContinentStatus | null {
  if (!raw || typeof raw !== 'object') return null
  const item = raw as Record<string, unknown>
  const id = typeof item.id === 'string' ? item.id : ''
  const continent = typeof item.continent === 'string' ? item.continent : ''
  const lat = numberOrUndefined(item.lat)
  const lon = numberOrUndefined(item.lon)
  if (!id || !continent || lat === undefined || lon === undefined) return null
  const receiver = normalizeEnergyReceiver(item.receiver, stringOrUndefined(item.consumer_signal))
  return {
    id,
    continent,
    source_name: typeof item.source_name === 'string' ? item.source_name : undefined,
    producer_signal: typeof item.producer_signal === 'string' ? item.producer_signal : undefined,
    destination_continent: typeof item.destination_continent === 'string' ? item.destination_continent : undefined,
    lat,
    lon,
    year: numberOrUndefined(item.year),
    generation_twh: numberOrUndefined(item.generation_twh),
    demand_twh: numberOrUndefined(item.demand_twh),
    net_generation_balance_twh: numberOrUndefined(item.net_generation_balance_twh),
    renewable_share_pct: numberOrUndefined(item.renewable_share_pct),
    data_center_share_pct: numberOrUndefined(item.data_center_share_pct),
    simulation_transferable_gw: numberOrUndefined(item.simulation_transferable_gw),
    receiver: receiver ?? undefined,
  }
}

function normalizeEnergyReceiver(raw: unknown, fallbackConsumerSignal?: string) {
  if (!raw || typeof raw !== 'object') return null
  const item = raw as Record<string, unknown>
  const name = typeof item.name === 'string' ? item.name : ''
  const lat = numberOrUndefined(item.lat)
  const lon = numberOrUndefined(item.lon)
  if (!name || lat === undefined || lon === undefined) return null
  return {
    name,
    continent: typeof item.continent === 'string' ? item.continent : undefined,
    consumer_signal: stringOrUndefined(item.consumer_signal) ?? fallbackConsumerSignal,
    lat,
    lon,
    target_load_mw: numberOrUndefined(item.target_load_mw),
    battery_gwh: numberOrUndefined(item.battery_gwh),
  }
}

function sortProviders(providers: ProviderStatus[]) {
  return [...providers].sort((a, b) => providerRank(a.provider) - providerRank(b.provider))
}

function providerRank(provider: ProviderKey) {
  return provider === 'cerebras' ? 0 : 1
}

function numberOrUndefined(value: unknown) {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

function booleanOrUndefined(value: unknown) {
  return typeof value === 'boolean' ? value : undefined
}

function objectOrUndefined(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined
}

function formatGw(value?: number) {
  if (value === undefined) return '—'
  return value >= 10 ? Math.round(value).toLocaleString() : value.toFixed(1)
}

function formatTwh(value?: number) {
  if (value === undefined) return '—'
  return `${Math.round(value).toLocaleString()} TWh`
}

function formatSignedTwh(value?: number) {
  if (value === undefined) return '—'
  const rounded = Math.round(value)
  return `${rounded > 0 ? '+' : ''}${rounded.toLocaleString()} TWh`
}

function formatPct(value?: number) {
  if (value === undefined) return '—'
  return `${value.toFixed(value >= 10 ? 0 : 1)}%`
}

function formatMw(value?: number) {
  if (value === undefined) return '—'
  return `${Math.round(value).toLocaleString()} MW`
}

function formatGwh(value?: number) {
  if (value === undefined) return '—'
  return `${value >= 10 ? Math.round(value).toLocaleString() : value.toFixed(1)} GWh`
}

function formatMwh(value?: number) {
  if (value === undefined) return '—'
  return `${Math.round(value).toLocaleString()} MWh`
}

function formatDataCenterDemand(item: EnergyContinentStatus) {
  const share = item.data_center_share_pct
  if (share === undefined) return '—'
  const demand = item.demand_twh === undefined ? undefined : item.demand_twh * (share / 100)
  if (demand === undefined) return formatPct(share)
  const demandLabel = demand >= 10 ? Math.round(demand).toLocaleString() : demand.toFixed(1)
  return `${demandLabel} TWh / ${formatPct(share)}`
}

function energyEmptyLabel(status: EnergyLoadState) {
  if (status === 'offline') {
    return {
      title: 'Backend unreachable',
      detail: '/api/energy/continents did not respond; route book is waiting for the harness.',
      status: 'OFFLINE',
    }
  }
  if (status === 'loading') {
    return {
      title: 'Loading energy route book',
      detail: 'Waiting for the first continental energy payload.',
      status: 'SYNC',
    }
  }
  return {
    title: 'No energy corridors returned',
    detail: 'Backend responded, but the continents array was empty.',
    status: 'EMPTY',
  }
}

function formatSync(timestamp?: number | string) {
  if (!timestamp) return '—'
  return new Date(timestamp).toUTCString().slice(17, 25) + ' UTC'
}
