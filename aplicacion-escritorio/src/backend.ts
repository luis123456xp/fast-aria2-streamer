import { invoke } from '@tauri-apps/api/core'

export type Theme = 'dark' | 'light' | 'system'
export type Level = 'debug' | 'info' | 'warn' | 'error'
export interface Settings {
  home: string
  enabled: boolean
  blockPopups: boolean
  adguardEnabled: boolean
  connections: number
  bufferMib: number
  speedKib: number
  cacheMib: number
  directory: string | null
  autoClean: boolean
  timeoutSeconds: number
  retries: number
  logLevel: Level
  theme: Theme
}
export interface Tab {
  id: string
  url: string
  title: string
  back: boolean
  forward: boolean
  loading: boolean
  media: 'idle' | 'preparing' | 'active' | 'fallback'
}
export interface Page { url: string; title: string; visited: number }
export interface Transfer {
  id: string; host: string; size: number; bufferBytes: number; bufferTarget: number
  cachedBytes: number; fullyCached: boolean; speed: number; connections: number; owner: string
}
export interface Download {
  id: string; file: string; bytes: number; total: number
  state: 'complete' | 'interrupted' | 'active'
}
export interface Entry { time: number; level: Level; message: string }
export interface HlsStatus {
  enabled: boolean; compatible: boolean; attempted: boolean; hits: number
  cachedBytes: number; connections: number; bufferSeconds: number
  download: { state: string; completed: number; total: number; message: string } | null
}
export interface Snapshot {
  hls: HlsStatus | null
  settings: Settings; adguard: 'active' | 'disabled' | 'loading' | 'unavailable'; tabs: Tab[]; active: string; fullscreen: boolean
  history: Page[]; favorites: Page[]; downloads: Download[]; transfers: Transfer[]
  cacheBytes: number; logs: Entry[]; addressFocus: number
}
export type Action =
  | { kind: 'newTab' | 'back' | 'forward' | 'reload' | 'stop' | 'home' | 'fullscreen' | 'favorite' | 'clearHistory' | 'clearCache' | 'downloadHls' | 'cancelHlsDownload' }
  | { kind: 'closeTab' | 'selectTab' | 'cancelTransfer' | 'cancelDownload'; id: string }
  | { kind: 'navigate'; url: string }

export const backend = {
  snapshot: () => invoke<Snapshot>('snapshot'),
  action: (action: Action) => invoke<void>('browse', { action }),
  layout: (region: { x: number; y: number; width: number; height: number; hidden: boolean }) =>
    invoke<void>('layout', { region }),
  save: (settings: Settings) => invoke<void>('save_settings', { settings }),
  directory: () => invoke<string | null>('select_directory'),
}

export function message(error: unknown) {
  if (typeof error === 'string') return error
  return error instanceof Error ? error.message : 'La operación no se pudo completar.'
}

export function formatBytes(value: number) {
  if (value < 1024) return value.toLocaleString('es-MX') + ' B'
  const units = ['KiB', 'MiB', 'GiB', 'TiB']
  const idx = Math.min(Math.floor(Math.log(value) / Math.log(1024)) - 1, units.length - 1)
  return (value / 1024 ** (idx + 1)).toLocaleString('es-MX', { maximumFractionDigits: 1 }) + ' ' + units[idx]
}

