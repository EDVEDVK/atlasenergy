import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'

const backendPort = process.env.BACKEND_PORT ?? process.env.PORT ?? '8000'
const backendUrl = process.env.VITE_BACKEND_URL ?? `http://127.0.0.1:${backendPort}`
const frontendPort = Number(process.env.VITE_PORT ?? process.env.FRONTEND_PORT ?? '5173')

// https://vite.dev/config/
export default defineConfig({
  // Relative base so built assets resolve when index.html is served as a
  // renamed file (atlas/atlas.html) behind the backend's ServeDir fallback.
  base: './',
  plugins: [react()],
  server: {
    host: process.env.VITE_HOST ?? '127.0.0.1',
    port: frontendPort,
    proxy: {
      '/api': {
        target: backendUrl,
        changeOrigin: true,
      },
      '/healthz': {
        target: backendUrl,
        changeOrigin: true,
      },
    },
  },
  test: {
    environment: 'jsdom',
    globals: true,
  },
})
