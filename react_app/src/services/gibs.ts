import { clamp } from '../scene/coordinates'

const GIBS_LAYER = 'MODIS_Terra_CorrectedReflectance_TrueColor'
const TILE_HALF_DEG = 3
const TILE_PX = 384

export function gibsUrl(lat: number, lon: number, date: string) {
  const minLat = clamp(lat - TILE_HALF_DEG, -90, 90)
  const maxLat = clamp(lat + TILE_HALF_DEG, -90, 90)
  const minLon = clamp(lon - TILE_HALF_DEG, -180, 180)
  const maxLon = clamp(lon + TILE_HALF_DEG, -180, 180)

  return `https://gibs.earthdata.nasa.gov/wms/epsg4326/best/wms.cgi?SERVICE=WMS&REQUEST=GetMap`
    + `&VERSION=1.3.0&LAYERS=${GIBS_LAYER}&CRS=EPSG:4326`
    + `&BBOX=${minLat},${minLon},${maxLat},${maxLon}&WIDTH=${TILE_PX}&HEIGHT=${TILE_PX}`
    + `&FORMAT=image/jpeg&TIME=${date}`
}

export async function fetchTile(lat: number, lon: number, fetcher: typeof fetch = fetch) {
  for (const date of recentDates(4)) {
    try {
      const response = await fetcher(gibsUrl(lat, lon, date), { cache: 'force-cache' })
      const contentType = response.headers.get('content-type') ?? ''
      if (!response.ok || !contentType.startsWith('image/')) continue
      const blob = await response.blob()
      if (blob.size < 1500) continue
      return { dataUri: await blobToDataUri(blob), date }
    } catch {
      // Try the next recent date.
    }
  }
  return null
}

function recentDates(count: number) {
  const dates: string[] = []
  const now = new Date()
  for (let i = 1; i <= count; i += 1) {
    dates.push(new Date(now.getTime() - i * 2 * 86_400_000).toISOString().slice(0, 10))
  }
  return dates
}

function blobToDataUri(blob: Blob) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result))
    reader.onerror = reject
    reader.readAsDataURL(blob)
  })
}
