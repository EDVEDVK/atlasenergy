export interface QuakeAnalysisInput {
  id?: string
  mag: number
  place: string
  lat: number
  lon: number
  depth_km: number
  image_data_uri?: string
}

export interface AgentMetric {
  role: string
  ms?: number
  tokens?: number
  tps?: number
}

export interface QuakePlan {
  severity: number
  priority: number
  tsunami_alert: 'watch' | 'advisory' | 'none'
  headline: string
  recommended_action: string
  resources: string
}

export interface QuakeAnalysis {
  id?: string
  perception?: {
    terrain?: string
    coastline_proximity?: string
    built_up_density?: string
    cloud_cover?: boolean
    tsunami_exposure?: string
    observation?: string
  } | null
  plan: QuakePlan
  metrics: AgentMetric[]
}

interface AnalyzeOptions {
  fetcher?: typeof fetch
}

export async function analyzeQuake(input: QuakeAnalysisInput, options: AnalyzeOptions = {}) {
  const fetcher = options.fetcher ?? fetch
  const response = await fetcher('/api/swarm/analyze-quake', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(input),
  })

  if (!response.ok) {
    throw new Error(`swarm backend ${response.status}`)
  }

  return (await response.json()) as QuakeAnalysis
}
