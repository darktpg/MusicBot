import { useCallback, useEffect, useState } from "react"
import { toast } from "sonner"
import { Loader2Icon, LogOutIcon, MoonIcon, MusicIcon, SunIcon, WifiOffIcon } from "lucide-react"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Toaster } from "@/components/ui/sonner"
import { TooltipProvider } from "@/components/ui/tooltip"
import { useTheme } from "@/components/theme-provider"
import { Player } from "@/components/dashboard/player"
import { BotSettings, Logs, Playlists, ServerSettings, YouTube } from "@/components/dashboard/settings"
import { api, ApiError, type Status } from "@/lib/api"

function Login({ onDone }: { onDone: () => void }) {
  const [pw, setPw] = useState("")
  const [busy, setBusy] = useState(false)
  return (
    <div className="flex min-h-svh items-center justify-center p-4">
      <Card className="w-full max-w-sm">
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <MusicIcon className="size-5 text-primary" /> MusicBot
          </CardTitle>
          <CardDescription>Passwort steht in config.toml unter [web].</CardDescription>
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
            <Input type="password" autoFocus placeholder="Passwort" value={pw} onChange={(e) => setPw(e.target.value)} />
            <Button type="submit" size="lg" disabled={busy}>
              {busy && <Loader2Icon className="animate-spin" />} Anmelden
            </Button>
          </form>
        </CardContent>
      </Card>
    </div>
  )
}

/// Status per Server-Sent Events (Fallback: Polling).
function useStatus(enabled: boolean, onUnauthorized: () => void) {
  const [status, setStatus] = useState<Status | null>(null)
  const [live, setLive] = useState(false)
  useEffect(() => {
    if (!enabled) return
    let es: EventSource | null = null
    let poll: ReturnType<typeof setInterval> | null = null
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
    poll = setInterval(() => {
      if (!document.hidden && es?.readyState !== EventSource.OPEN) fetchOnce()
    }, 5000)
    return () => {
      closed = true
      es?.close()
      if (poll) clearInterval(poll)
    }
  }, [enabled, onUnauthorized])
  return { status, live }
}

export function App() {
  const [authed, setAuthed] = useState<boolean | null>(null)
  const [gid, setGid] = useState<string>(() => localStorage.getItem("mb_guild") ?? "")
  const [tab, setTab] = useState<string>("player")
  const { theme, setTheme } = useTheme()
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

  if (authed === null) return <Loader2Icon className="m-auto mt-[40vh] size-6 animate-spin text-muted-foreground" />
  if (!authed)
    return (
      <>
        <Login onDone={() => setAuthed(true)} />
        <Toaster position="top-center" />
      </>
    )

  const g = status?.guilds.find((x) => x.id === gid)
  const dark = theme === "dark" || (theme === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches)

  return (
    <TooltipProvider>
      <div className="min-h-svh bg-muted/30">
        <header className="sticky top-0 z-20 border-b bg-background/80 backdrop-blur">
          <div className="mx-auto flex max-w-7xl items-center gap-3 px-4 py-2.5">
            {status?.user ? <img src={status.user.avatar} alt="" className="size-8 rounded-full" /> : <MusicIcon className="size-6 text-primary" />}
            <div className="hidden min-w-0 sm:block">
              <div className="truncate text-sm font-semibold">{status?.user?.name ?? "MusicBot"}</div>
              <div className="text-xs text-muted-foreground">v{status?.version}</div>
            </div>
            {status && !status.connected && (
              <Badge variant="destructive">
                <WifiOffIcon /> Discord getrennt
              </Badge>
            )}
            <div className="ml-auto flex items-center gap-2">
              <span className={`size-2 rounded-full ${live ? "bg-emerald-500" : "bg-muted-foreground/40"}`} title={live ? "Live" : "Verbinde …"} />
              {status && status.guilds.length > 0 && (
                <Select value={gid} onValueChange={(v) => setGid(v as string)} items={status.guilds.map((x) => ({ value: x.id, label: x.name }))}>
                  <SelectTrigger className="w-40 sm:w-60">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {status.guilds.map((x) => (
                      <SelectItem key={x.id} value={x.id}>
                        {x.current ? "🎶 " : ""}
                        {x.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )}
              <Button variant="ghost" size="icon" aria-label="Design wechseln" onClick={() => setTheme(dark ? "light" : "dark")}>
                {dark ? <SunIcon /> : <MoonIcon />}
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label="Abmelden"
                onClick={async () => {
                  await api("/api/logout", { method: "POST" }).catch(() => {})
                  setAuthed(false)
                }}
              >
                <LogOutIcon />
              </Button>
            </div>
          </div>
        </header>
        <main className="mx-auto max-w-7xl p-4">
          <Tabs value={tab} onValueChange={(v) => setTab(v as string)} className="gap-4">
            <div className="-mx-4 overflow-x-auto px-4">
              <TabsList>
                <TabsTrigger value="player">Player</TabsTrigger>
                <TabsTrigger value="server">Server</TabsTrigger>
                <TabsTrigger value="bot">Bot</TabsTrigger>
                <TabsTrigger value="playlists">Playlists</TabsTrigger>
                <TabsTrigger value="youtube">YouTube</TabsTrigger>
                <TabsTrigger value="logs">Logs</TabsTrigger>
              </TabsList>
            </div>
            <TabsContent value="player">
              {g ? <Player g={g} /> : <Empty loading={!status} />}
            </TabsContent>
            <TabsContent value="server">{g ? <ServerSettings key={g.id} g={g} playlists={status?.playlists ?? []} /> : <Empty loading={!status} />}</TabsContent>
            <TabsContent value="bot">
              <BotSettings version={status?.version ?? ""} onRestart={restart} />
            </TabsContent>
            <TabsContent value="playlists">
              <Playlists />
            </TabsContent>
            <TabsContent value="youtube">
              <YouTube />
            </TabsContent>
            <TabsContent value="logs">
              <Logs />
            </TabsContent>
          </Tabs>
        </main>
      </div>
      <Toaster position="bottom-right" richColors />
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
