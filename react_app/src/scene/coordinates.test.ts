import { describe, expect, it } from 'vitest'
import { ALT_EXAG, R, clamp, latLong, orbitPoint } from './coordinates'

describe('coordinates', () => {
  it('latLong returns a point on the requested radius', () => {
    const point = latLong(37.8, -122.3, 150)

    expect(point.length()).toBeCloseTo(150, 6)
  })

  it('latLong preserves the legacy globe handedness', () => {
    expect(latLong(90, 0)).toMatchObject({ x: expect.closeTo(0), y: expect.closeTo(R), z: expect.closeTo(0) })
    expect(latLong(0, 0)).toMatchObject({ x: expect.closeTo(R), y: expect.closeTo(0), z: expect.closeTo(0) })
    expect(latLong(0, -90)).toMatchObject({ x: expect.closeTo(0), y: expect.closeTo(0), z: expect.closeTo(R) })
  })

  it('orbitPoint clamps altitude before applying exaggeration', () => {
    const low = orbitPoint(0, 0, -100)
    const high = orbitPoint(0, 0, 6000)

    expect(low.length()).toBeCloseTo(R)
    expect(high.length()).toBeCloseTo(R * (1 + (3000 / 6371) * ALT_EXAG), 5)
  })

  it('clamp bounds values', () => {
    expect(clamp(-1, 0, 2)).toBe(0)
    expect(clamp(3, 0, 2)).toBe(2)
    expect(clamp(1, 0, 2)).toBe(1)
  })
})
