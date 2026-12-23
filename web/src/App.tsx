import { useCallback, useEffect, useState } from "react"
import { toast } from "sonner"
import {
  BarChart3Icon,
  CpuIcon,
  DiscIcon,
  FileTextIcon,
  ListMusicIcon,
  Loader2Icon,
  LogOutIcon,
  MenuIcon,
  MoonIcon,
  MusicIcon,
  PauseIcon,
  PlayIcon,
  ServerCogIcon,
  SkipForwardIcon,
  SunIcon,
  WifiOffIcon,
  TvMinimalPlayIcon,
} from "lucide-react"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet"
import { Toaster } from "@/components/ui/sonner"
import { TooltipProvider } from "@/components/ui/tooltip"
import { useTheme } from "@/components/theme-provider"
import { Player, act, Cover, usePosition } from "@/components/dashboard/player"
import { StatsPage } from "@/components/dashboard/stats"
import { BotSettings, Logs, Playlists, ServerSettings, YouTube } from "@/components/dashboard/settings"
import { api, ApiError, dur, fmt, type Guild, type Status } from "@/lib/api"
import { cn } from "cn"

type Page = "player" | "stats" | "server" | "playlists" | "youtube" | "bot" | "logs"
const PAGES: { id: Page; label: string; icon: React.ElementType; hint: string }[] = [
  { id: "player", label: "Player", icon: DiscIcon, hint: "Läuft gerade, Warteschlange, Suche" },
  { id: "stats", label: "Statistik", icon: BarChart3Icon, hint: "Wer war wie lange mit dem Bot im Kanal" },
  { id: "server", label: "Server", icon: ServerCogIcon, hint: "Einstellungen für diesen Server" },
  { id: "playlists", label: "Playlists", icon: ListMusicIcon, hint: "Server-Playlists bearbeiten" },
  { id: "youtube", label: "YouTube", icon: TvMinimalPlayIcon, hint: "yt-dlp, Cookies, Werkzeuge" },
  { id: "bot", label: "Bot & System", icon: CpuIcon, hint: "Globale Konfiguration, Update, Neustart" },
  { id: "logs", label: "Logs", icon: FileTextIcon, hint: "Protokoll des Bots" },
]

function Login({ onDone }: { onDone: () => void }) {
  const [pw, setPw] = useState("")
  const [busy, setBusy] = useState(false)
  return (
    <div className="relative flex min-h-svh items-center justify-center overflow-hidden p-4">
      <div aria-hidden className="absolute -top-40 left-1/2 size-[40rem] -translate-x-1/2 rounded-full bg-primary/20 blur-3xl" />
      <Card className="relative w-full max-w-sm">
        <CardHeader>
          <div className="mb-2 flex size-11 items-center justify-center rounded-xl bg-primary text-primary-foreground">
            <MusicIcon className="size-5" />
          </div>
          <CardTitle className="text-lg">MusicBot Dashboard</CardTitle>
          <CardDescription>Das Passwort steht in config.toml unter [web].</CardDescription>
        </CardHeader>
        <CardContent>
          <form
            className="flex flex-col gap-3"
            onSubmit={async (e) => {
              e.preventDefault()
              setBusy(true)
              try {
                await api("/api/login", { body: { password: pw } })
                onDone()
              } catch {
                toast.error("Falsches Passwort")
              } finally {
                setBusy(false)
              }
            }}
          >
            <Input type="password" autoFocus placeholder="Passwort" value={pw} onChange={(e) => setPw(e.target.value)} className="h-10" />
            <Button type="submit" size="lg" className="h-10" disabled={busy}>
              {busy && <Loader2Icon className="animate-spin" />} Anmelden
            </Button>
          </form>
        </CardContent>
      </Card>
    </div>
  )
}

/** Status per Server-Sent Events (Fallback: Polling). */
function useStatus(enabled: boolean, onUnauthorized: () => void) {
  const [status, setStatus] = useState<Status | null>(null)
  const [live, setLive] = useState(false)
  useEffect(() => {
    if (!enabled) return
    let es: EventSource | null = null
    let closed = false
    const fetchOnce = () =>
      api<Status>("/api/status")
        .then(setStatus)
        .catch((e) => e instanceof ApiError && e.status === 401 && onUnauthorized())
    fetchOnce()
    const connect = () => {
      es = new EventSource("/api/events")
      es.addEventListener("status", (ev) => {
        setStatus(JSON.parse((ev as MessageEvent).data))
        setLive(true)
      })
      es.onerror = () => {
        setLive(false)
        es?.close()
        if (closed) return
        fetchOnce()
        setTimeout(connect, 3000)
      }
    }
    connect()
    const poll = setInterval(() => {
      if (!document.hidden && es?.readyState !== EventSource.OPEN) fetchOnce()
    }, 5000)
    return () => {
      closed = true
      es?.close()
      clearInterval(poll)
    }
  }, [enabled, onUnauthorized])
  return { status, live }
}

function usePage(): [Page, (p: Page) => void] {
  const read = () => {
    const h = window.location.hash.replace("#", "") as Page
    return PAGES.some((p) => p.id === h) ? h : "player"
  }
  const [page, setPage] = useState<Page>(read)
  useEffect(() => {
    const on = () => setPage(read())
    window.addEventListener("hashchange", on)
    return () => window.removeEventListener("hashchange", on)
  }, [])
  return [page, (p) => (window.location.hash = p)]
}

/** Kleines animiertes Equalizer-Symbol für "spielt gerade". */
function Eq({ paused }: { paused?: boolean }) {
  return (
    <span className="flex h-3 items-end gap-[2px]" aria-label={paused ? "pausiert" : "spielt"}>
      {[0, 1, 2].map((i) => (
        <span key={i} className={cn("w-[3px] rounded-full bg-primary", paused ? "h-1" : "animate-[eq_0.9s_ease-in-out_infinite]")} style={{ animationDelay: `${i * 0.15}s`, height: paused ? undefined : "100%" }} />
      ))}
    </span>
  )
}

function GuildIcon({ g, className }: { g: Guild; className?: string }) {
  return g.icon ? (
    <img src={g.icon} alt="" className={cn("size-8 shrink-0 rounded-lg", className)} />
  ) : (
    <div className={cn("flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted text-xs font-semibold", className)}>{g.name.slice(0, 2).toUpperCase()}</div>
  )
}

function Sidebar({ status, live, gid, setGid, page, setPage, onLogout, onNavigate }: {
  status: Status | null
  live: boolean
  gid: string
  setGid: (g: string) => void
  page: Page
  setPage: (p: Page) => void
  onLogout: () => void
  onNavigate?: () => void
}) {
  const { theme, setTheme } = useTheme()
  const dark = theme === "dark" || (theme === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches)
  const guilds = [...(status?.guilds ?? [])].sort((a, b) => Number(!!b.current) - Number(!!a.current) || a.name.localeCompare(b.name))
  return (
    <div className="flex h-full flex-col gap-4 bg-sidebar p-3 text-sidebar-foreground">
      <div className="flex items-center gap-2.5 px-1 pt-1">
        {status?.user ? <img src={status.user.avatar} alt="" className="size-9 rounded-xl" /> : <div className="flex size-9 items-center justify-center rounded-xl bg-primary text-primary-foreground"><MusicIcon className="size-4" /></div>}
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-semibold">{status?.user?.name ?? "MusicBot"}</div>
          <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <span className={cn("size-1.5 rounded-full", live ? "bg-emerald-500" : "bg-muted-foreground/40")} />
            {live ? "Live" : "Verbinde …"} · v{status?.version}
          </div>
        </div>
      </div>
      {status && !status.connected && (
        <Badge variant="destructive" className="mx-1">
          <WifiOffIcon /> Discord getrennt
        </Badge>
      )}

      <nav className="flex flex-col gap-0.5">
        {PAGES.map((p) => (
          <button
            key={p.id}
            type="button"
            onClick={() => {
              setPage(p.id)
              onNavigate?.()
            }}
            className={cn(
              "flex items-center gap-2.5 rounded-lg px-2.5 py-2 text-sm transition-colors",
              page === p.id ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground" : "text-muted-foreground hover:bg-sidebar-accent/60 hover:text-sidebar-foreground",
            )}
          >
            <p.icon className={cn("size-4", page === p.id && "text-primary")} />
            {p.label}
          </button>
        ))}
      </nav>

      <div className="flex min-h-0 flex-1 flex-col gap-1">
        <div className="px-2.5 text-xs font-medium text-muted-foreground">Server</div>
        <div className="-mx-1 flex min-h-0 flex-col gap-0.5 overflow-y-auto px-1">
          {guilds.map((g) => (
            <button
              key={g.id}
              type="button"
              onClick={() => {
                setGid(g.id)
                onNavigate?.()
              }}
              className={cn("flex items-center gap-2.5 rounded-lg px-1.5 py-1.5 text-left transition-colors", gid === g.id ? "bg-sidebar-accent" : "hover:bg-sidebar-accent/60")}
            >
              <GuildIcon g={g} />
              <div className="min-w-0 flex-1">
                <div className={cn("truncate text-sm", gid === g.id && "font-medium")}>{g.name}</div>
                {g.current ? <div className="truncate text-xs text-muted-foreground">{g.current.title}</div> : g.voice_channel ? <div className="text-xs text-muted-foreground">verbunden</div> : null}
              </div>
              {g.current && <Eq paused={g.paused} />}
            </button>
          ))}
        </div>
      </div>

      <div className="flex flex-col gap-2 border-t border-sidebar-border pt-3">
        {status && (
          <div className="grid grid-cols-2 gap-x-2 px-1.5 text-xs text-muted-foreground">
            <span>Laufzeit</span>
            <span className="text-right tabular-nums">{dur(status.uptime)}</span>
            {status.system.rss_mb != null && (
              <>
                <span>Speicher</span>
                <span className="text-right tabular-nums">{status.system.rss_mb} MB</span>
              </>
            )}
            {status.system.load && (
              <>
                <span>CPU-Last</span>
                <span className="text-right tabular-nums">
                  {status.system.load[0]} / {status.system.cpus} Kerne
                </span>
              </>
            )}
          </div>
        )}
        <div className="flex gap-1">
          <Button variant="ghost" size="sm" className="flex-1 justify-start" onClick={() => setTheme(dark ? "light" : "dark")}>
            {dark ? <SunIcon /> : <MoonIcon />} {dark ? "Hell" : "Dunkel"}
          </Button>
          <Button variant="ghost" size="sm" onClick={onLogout}>
            <LogOutIcon /> Abmelden
          </Button>
        </div>
      </div>
    </div>
  )
}

function MiniPlayer({ g, onOpen }: { g: Guild; onOpen: () => void }) {
  const c = g.current!
  const [pos] = usePosition(g)
  const pct = c.duration ? (pos / c.duration) * 100 : 0
  return (
    <div className="relative flex items-center gap-3 overflow-hidden rounded-xl border bg-card/95 p-2 shadow-lg backdrop-blur">
      <div className="absolute inset-x-0 top-0 h-0.5 bg-muted">
        <div className="h-full bg-primary transition-[width] duration-1000 ease-linear" style={{ width: `${pct}%` }} />
      </div>
      <button type="button" className="flex min-w-0 flex-1 items-center gap-3 text-left" onClick={onOpen}>
        <Cover t={c} className="w-14" />
        <div className="min-w-0">
          <div className="truncate text-sm font-medium">{c.title}</div>
          <div className="truncate text-xs text-muted-foreground">
            {fmt(pos)} / {fmt(c.duration)} · {g.name}
          </div>
        </div>
      </button>
      <Button size="icon" className="rounded-full" aria-label={g.paused ? "Fortsetzen" : "Pause"} onClick={() => act(g.id, g.paused ? "resume" : "pause")}>
        {g.paused ? <PlayIcon className="fill-current" /> : <PauseIcon className="fill-current" />}
      </Button>
      <Button size="icon" variant="ghost" aria-label="Überspringen" onClick={() => act(g.id, "skip")}>
        <SkipForwardIcon />
      </Button>
    </div>
  )
}

export function App() {
  const [authed, setAuthed] = useState<boolean | null>(null)
  const [gid, setGid] = useState<string>(() => localStorage.getItem("mb_guild") ?? "")
  const [page, setPage] = usePage()
  const [menu, setMenu] = useState(false)
  const unauthorized = useCallback(() => setAuthed(false), [])

  useEffect(() => {
    api("/api/status")
      .then(() => setAuthed(true))
      .catch(() => setAuthed(false))
  }, [])
  const { status, live } = useStatus(authed === true, unauthorized)

  useEffect(() => {
    if (status && status.guilds.length && !status.guilds.some((g) => g.id === gid)) {
      // Standard: ein Server, auf dem gerade Musik läuft
      setGid((status.guilds.find((g) => g.current) ?? status.guilds[0]).id)
    }
  }, [status, gid])
  useEffect(() => {
    if (gid) localStorage.setItem("mb_guild", gid)
  }, [gid])

  const restart = async () => {
    if (!confirm("Bot neu starten?")) return
    await api("/api/restart", { method: "POST" }).catch(() => {})
    toast.info("Starte neu …")
  }
  const logout = async () => {
    await api("/api/logout", { method: "POST" }).catch(() => {})
    setAuthed(false)
  }

  if (authed === null) return <Loader2Icon className="m-auto mt-[40vh] size-6 animate-spin text-muted-foreground" />
  if (!authed)
    return (
      <>
        <Login onDone={() => setAuthed(true)} />
        <Toaster position="top-center" />
      </>
    )

  const g = status?.guilds.find((x) => x.id === gid)
  const info = PAGES.find((p) => p.id === page)!
  const guildPage = page === "player" || page === "server"
  const sidebarProps = { status, live, gid, setGid, page, setPage, onLogout: logout }
  const mobileTabs: Page[] = ["player", "stats", "server", "playlists"]

  return (
    <TooltipProvider>
      <div className="flex h-svh overflow-hidden bg-muted/30">
        {/* Desktop: feste Seitenleiste */}
        <aside className="hidden w-64 shrink-0 border-r border-sidebar-border lg:block xl:w-72">
          <Sidebar {...sidebarProps} />
        </aside>
        {/* Handy: dieselbe Leiste als Sheet */}
        <Sheet open={menu} onOpenChange={setMenu}>
          <SheetContent side="left" className="w-[85vw] max-w-xs p-0" showCloseButton={false}>
            <SheetTitle className="sr-only">Navigation</SheetTitle>
            <Sidebar {...sidebarProps} onNavigate={() => setMenu(false)} />
          </SheetContent>
        </Sheet>

        <div className="flex min-w-0 flex-1 flex-col">
          <header className="flex shrink-0 items-center gap-3 border-b bg-background/80 px-3 py-2.5 backdrop-blur lg:px-6 lg:py-3">
            <Button variant="ghost" size="icon" className="lg:hidden" aria-label="Menü" onClick={() => setMenu(true)}>
              <MenuIcon />
            </Button>
            {guildPage && g && <GuildIcon g={g} className="hidden size-9 sm:block" />}
            <div className="min-w-0 flex-1">
              <h1 className="truncate text-base font-semibold tracking-tight lg:text-lg">
                {info.label}
                {guildPage && g && <span className="font-normal text-muted-foreground"> · {g.name}</span>}
              </h1>
              <p className="hidden truncate text-xs text-muted-foreground sm:block">{info.hint}</p>
            </div>
            <span className={cn("size-2 rounded-full lg:hidden", live ? "bg-emerald-500" : "bg-muted-foreground/40")} title={live ? "Live" : "Verbinde …"} />
          </header>

          <main className={cn("min-h-0 flex-1 overflow-y-auto p-3 pb-36 sm:p-4 sm:pb-36 lg:p-6", page === "player" ? "lg:overflow-hidden" : g?.current && "lg:pb-28")}>
            {page === "player" && (g ? <Player key={g.id} g={g} /> : <Empty loading={!status} />)}
            {page === "stats" && <StatsPage guilds={status?.guilds ?? []} />}
            {page === "server" && <div className="mx-auto max-w-4xl">{g ? <ServerSettings key={g.id} g={g} playlists={status?.playlists ?? []} /> : <Empty loading={!status} />}</div>}
            {page === "playlists" && <div className="mx-auto max-w-6xl"><Playlists /></div>}
            {page === "youtube" && <div className="mx-auto max-w-6xl"><YouTube /></div>}
            {page === "bot" && <div className="mx-auto max-w-6xl"><BotSettings version={status?.version ?? ""} onRestart={restart} /></div>}
            {page === "logs" && <Logs />}
          </main>

          {/* Mini-Player (außer auf der Player-Seite) */}
          {g?.current && page !== "player" && (
            <div className="pointer-events-none fixed inset-x-0 bottom-16 z-30 px-3 lg:bottom-4 lg:left-auto lg:w-[26rem] lg:px-0 lg:pr-6">
              <div className="pointer-events-auto">
                <MiniPlayer g={g} onOpen={() => setPage("player")} />
              </div>
            </div>
          )}

          {/* Handy: Navigation unten */}
          <nav className="fixed inset-x-0 bottom-0 z-30 grid grid-cols-5 border-t bg-background/95 pb-[env(safe-area-inset-bottom)] backdrop-blur lg:hidden">
            {mobileTabs.map((id) => {
              const p = PAGES.find((x) => x.id === id)!
              return (
                <button key={id} type="button" onClick={() => setPage(id)} className={cn("flex flex-col items-center gap-0.5 py-2 text-[11px]", page === id ? "text-primary" : "text-muted-foreground")}>
                  <p.icon className="size-5" />
                  {p.label}
                </button>
              )
            })}
            <button type="button" onClick={() => setMenu(true)} className={cn("flex flex-col items-center gap-0.5 py-2 text-[11px]", !mobileTabs.includes(page) ? "text-primary" : "text-muted-foreground")}>
              <MenuIcon className="size-5" />
              Mehr
            </button>
          </nav>
        </div>
      </div>
      <Toaster position="top-center" richColors />
    </TooltipProvider>
  )
}

function Empty({ loading }: { loading: boolean }) {
  return (
    <div className="flex flex-col items-center gap-2 p-12 text-sm text-muted-foreground">
      {loading ? <Loader2Icon className="animate-spin" /> : "Der Bot ist auf keinem Server oder nicht mit Discord verbunden."}
    </div>
  )
}

export default App
