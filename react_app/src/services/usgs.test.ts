import { describe, expect, it } from 'vitest'
import { normalizeUSGSFeed, sourceBadge } from './usgs'

describe('usgs service', () => {
  it('filters seen events, sorts by magnitude, and caps results', () => {
    const feed = {
      metadata: { generated: 1 },
      features: [
        quake('a', 4.5),
        quake('b', 6.2),
        quake('c', 5.1),
      ],
    }

    const events = normalizeUSGSFeed(feed, new Set(['b']), 1)

    expect(events).toHaveLength(1)
    expect(events[0].id).toBe('c')
  })

  it('formats source badge states', () => {
    expect(sourceBadge('LIVE').label).toContain('USGS LIVE')
    expect(sourceBadge('PROXY').label).toContain('PROXY')
    expect(sourceBadge('SNAPSHOT').tone).toBe('warning')
  })
})

function quake(id: string, mag: number) {
  return {
    id,
    properties: { mag, place: `${id} place` },
    geometry: { coordinates: [10, 20, 30] },
  }
}
