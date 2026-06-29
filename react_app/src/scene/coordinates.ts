import * as THREE from 'three'

export const R = 100
export const ALT_EXAG = 2.6
export const VIEW_TARGET = new THREE.Vector3(0, -34, 0)

export function clamp(value: number, min: number, max: number) {
  return Math.min(Math.max(value, min), max)
}

export function latLong(lat: number, lon: number, radius = R) {
  const phi = ((90 - lat) * Math.PI) / 180
  const theta = ((lon + 180) * Math.PI) / 180

  return new THREE.Vector3(
    -radius * Math.sin(phi) * Math.cos(theta),
    radius * Math.cos(phi),
    radius * Math.sin(phi) * Math.sin(theta),
  )
}

export function orbitPoint(latDeg: number, lonDeg: number, altKm: number) {
  const radius = R * (1 + (clamp(altKm, 0, 3000) / 6371) * ALT_EXAG)
  return latLong(latDeg, lonDeg, radius)
}

export function magColor(magnitude: number) {
  if (magnitude >= 5) return 0xff5c6c
  if (magnitude >= 3) return 0xffb454
  return 0x35e0d8
}

export function severityColor(severity: number) {
  if (severity >= 4) return 0xff5c6c
  if (severity >= 3) return 0xffb454
  return 0x35e0d8
}
