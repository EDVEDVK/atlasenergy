import { describe, expect, it, vi } from 'vitest'
import { analyzeQuake } from './swarmApi'

describe('swarm api client', () => {
  it('posts quake context to the server harness endpoint', async () => {
    const fetchMock = vi.fn(async () => new Response(JSON.stringify({
      perception: null,
      plan: { severity: 3, priority: 70, tsunami_alert: 'none', headline: 'Check structures', recommended_action: 'Inspect bridges.', resources: 'USAR' },
      metrics: [],
    })))

    await analyzeQuake({
      id: 'q1',
      mag: 6.4,
      place: 'demo',
      lat: 1,
      lon: 2,
      depth_km: 3,
    }, { fetcher: fetchMock })

    expect(fetchMock).toHaveBeenCalledWith('/api/swarm/analyze-quake', expect.objectContaining({
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
    }))
    const calls = fetchMock.mock.calls as unknown as [string, RequestInit][]
    const body = JSON.parse(String(calls[0][1].body))
    expect(body).not.toHaveProperty('messages')
    expect(body).not.toHaveProperty('response_format')
  })
})
