// Dashboard-API (siehe src/web.rs). Anmeldung per Cookie (mb_session).

export class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

export async function api<T = any>(path: string, opts: { method?: string; body?: unknown; raw?: BodyInit; headers?: Record<string, string> } = {}): Promise<T> {
  const headers: Record<string, string> = { ...(opts.headers ?? {}) }
  let body: BodyInit | undefined = opts.raw
  if (opts.body !== undefined) {
    headers["Content-Type"] = "application/json"
    body = JSON.stringify(opts.body)
  }
  const r = await fetch(path, { method: opts.method ?? (body ? "POST" : "GET"), headers, body, credentials: "same-origin" })
  if (!r.ok) throw new ApiError(r.status, (await r.text()) || r.statusText)
  const ct = r.headers.get("content-type") ?? ""
  return (ct.includes("json") ? r.json() : r.text()) as Promise<T>
}

export type Track = {
  title: string
  url: string
  duration: number | null
  author: string | null
  requester: string
  thumbnail: string | null
  youtube_id: string | null
  loading?: boolean
}

export type Named = { id: string; name: string }

export type GuildSettings = {
  text_channel_id: string
  voice_channel_id: string
  dj_role_id: string
  volume: number
  default_playlist: string | null
  repeat_mode: "OFF" | "ALL" | "SINGLE"
  skip_ratio: number
  queue_type: "FAIR" | "LINEAR"
  autoplay: boolean
}

export type Guild = {
  id: string
  name: string
  icon: string | null
  voice_channel: string | null
  text_channels: Named[]
  voice_channels: Named[]
  roles: Named[]
  current: Track | null
  position: number
  paused: boolean
  volume: number
  queue: Track[]
  queue_length: number
  history: Track[]
  panel: string | null
  settings: GuildSettings
  autoplay_next: Track | null
  autoplay_busy: boolean
  next: { url: string; cached: boolean; ready: boolean } | null
  listeners: Listener[]
}

export type Listener = { id: string; name: string; avatar: string; deaf: boolean }

export type SystemInfo = { rss_mb: number | null; load: number[] | null; cpus: number; os: string; arch: string }

export type Status = {
  connected: boolean
  version: string
  user: { name: string; id: string; avatar: string } | null
  owner: string
  uptime: number
  system: SystemInfo
  guilds: Guild[]
  playlists: string[]
}

export type SearchResult = {
  title: string
  url: string
  duration_ms: number | null
  author: string | null
  thumbnail: string | null
  youtube_id: string | null
}

export function fmt(ms: number | null | undefined): string {
  if (ms == null) return "LIVE"
  const s = Math.floor(ms / 1000)
  const h = Math.floor(s / 3600)
  const m = Math.floor((s % 3600) / 60)
  const sec = String(s % 60).padStart(2, "0")
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`
}

export function thumb(t: { youtube_id: string | null; thumbnail: string | null }): string | null {
  if (t.youtube_id) return `https://img.youtube.com/vi/${t.youtube_id}/mqdefault.jpg`
  return t.thumbnail
}

export function control(gid: string, action: string, extra: Record<string, unknown> = {}) {
  return api(`/api/guild/${gid}/control`, { body: { action, ...extra } })
}

/** Sekunden → "3 h 12 min" / "45 min" / "30 s" */
export function dur(secs: number): string {
  if (secs < 60) return `${Math.round(secs)} s`
  const m = Math.round(secs / 60)
  if (m < 60) return `${m} min`
  const h = Math.floor(m / 60)
  if (h < 48) return `${h} h ${m % 60} min`
  return `${Math.round(h / 24)} Tage ${h % 24} h`
}

/** Sekunden → Stunden mit einer Nachkommastelle (für Achsen/Tabellen) */
export function hours(secs: number): string {
  return (secs / 3600).toLocaleString("de-DE", { maximumFractionDigits: 1, minimumFractionDigits: secs > 0 && secs < 36000 ? 1 : 0 })
}

export type StatsUser = {
  id: string
  name: string
  avatar: string | null
  present: number
  listen: number
  requested: number
  requested_secs: number
  active_days: number
  channels: { id: string; name: string; present: number; listen: number }[]
}

export type Stats = {
  since: number
  range_days: number | null
  totals: { connected: number; playing: number; listener: number; songs: number; peak: number; users: number; unique_tracks: number }
  daily: { date: string; connected: number; playing: number; listener: number; songs: number; peak: number }[]
  hours: number[]
  weekdays: number[]
  users: StatsUser[]
  channels: { id: string; name: string; guild: string; connected: number; playing: number; listener: number }[]
  tracks: { url: string; title: string; author: string | null; youtube_id: string | null; plays: number; secs: number }[]
  guilds: { id: string; name: string }[]
}
