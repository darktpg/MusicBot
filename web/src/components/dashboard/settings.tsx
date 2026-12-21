import { useEffect, useRef, useState } from "react"
import { toast } from "sonner"
import { DownloadIcon, Loader2Icon, PlusIcon, RefreshCwIcon, SaveIcon, Trash2Icon, UploadIcon, PowerIcon } from "lucide-react"

import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Separator } from "@/components/ui/separator"
import { Slider } from "@/components/ui/slider"
import { Switch } from "@/components/ui/switch"
import { Textarea } from "@/components/ui/textarea"
import { api, type Guild, type GuildSettings } from "@/lib/api"

function Field({ label, hint, children, htmlFor }: { label: string; hint?: string; children: React.ReactNode; htmlFor?: string }) {
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={htmlFor}>{label}</Label>
      {children}
      {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
    </div>
  )
}

function Toggle({ label, hint, checked, onChange }: { label: string; hint?: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className="flex items-start justify-between gap-4 rounded-lg border p-3">
      <div className="flex flex-col gap-0.5">
        <span className="text-sm font-medium">{label}</span>
        {hint && <span className="text-xs text-muted-foreground">{hint}</span>}
      </div>
      <Switch checked={checked} onCheckedChange={onChange} />
    </label>
  )
}

function Pick({ value, onChange, options, placeholder }: { value: string; onChange: (v: string) => void; options: { value: string; label: string }[]; placeholder?: string }) {
  return (
    <Select value={value} onValueChange={(v) => onChange(v as string)} items={options}>
      <SelectTrigger className="w-full">
        <SelectValue placeholder={placeholder} />
      </SelectTrigger>
      <SelectContent>
        {options.map((o) => (
          <SelectItem key={o.value} value={o.value}>
            {o.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

const err = (e: unknown) => toast.error((e as Error).message)

// ---------------------------------------------------------------------------------------------
export function ServerSettings({ g, playlists }: { g: Guild; playlists: string[] }) {
  const [s, setS] = useState<GuildSettings>(g.settings)
  const [globalSkip, setGlobalSkip] = useState(g.settings.skip_ratio < 0)
  useEffect(() => {
    setS(g.settings)
    setGlobalSkip(g.settings.skip_ratio < 0)
  }, [g.id]) // eslint-disable-line react-hooks/exhaustive-deps
  const set = <K extends keyof GuildSettings>(k: K, v: GuildSettings[K]) => setS((o) => ({ ...o, [k]: v }))
  const any = { value: "0", label: "Alle" }

  async function save() {
    try {
      await api(`/api/guild/${g.id}/settings`, { body: { ...s, skip_ratio: globalSkip ? -1 : s.skip_ratio < 0 ? 0.55 : s.skip_ratio } })
      toast.success("Gespeichert")
    } catch (e) {
      err(e)
    }
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Server-Einstellungen</CardTitle>
        <CardDescription>{g.name} – entspricht /settings in Discord</CardDescription>
      </CardHeader>
      <CardContent className="grid gap-5 md:grid-cols-2">
        <Field label="Text-Kanal für Befehle">
          <Pick value={s.text_channel_id} onChange={(v) => set("text_channel_id", v)} options={[any, ...g.text_channels.map((c) => ({ value: c.id, label: `# ${c.name}` }))]} />
        </Field>
        <Field label="Voice-Kanal">
          <Pick value={s.voice_channel_id} onChange={(v) => set("voice_channel_id", v)} options={[any, ...g.voice_channels.map((c) => ({ value: c.id, label: c.name }))]} />
        </Field>
        <Field label="DJ-Rolle" hint="Ohne Rolle dürfen nur Admins (Server verwalten) DJ-Aktionen ausführen.">
          <Pick value={s.dj_role_id} onChange={(v) => set("dj_role_id", v)} options={[{ value: "0", label: "Keine" }, ...g.roles.map((r) => ({ value: r.id, label: r.name }))]} />
        </Field>
        <Field label="Standard-Playlist" hint="Läuft, wenn die Warteschlange leer ist (und beim Start, wenn ein Voice-Kanal gesetzt ist).">
          <Pick value={s.default_playlist ?? "-"} onChange={(v) => set("default_playlist", v === "-" ? null : v)} options={[{ value: "-", label: "Keine" }, ...playlists.map((p) => ({ value: p, label: p }))]} />
        </Field>
        <Field label="Queue-Typ">
          <Pick value={s.queue_type} onChange={(v) => set("queue_type", v as GuildSettings["queue_type"])} options={[{ value: "FAIR", label: "Fair – abwechselnd pro Nutzer" }, { value: "LINEAR", label: "Linear – in Reihenfolge" }]} />
        </Field>
        <Field label="Repeat">
          <Pick value={s.repeat_mode} onChange={(v) => set("repeat_mode", v as GuildSettings["repeat_mode"])} options={[{ value: "OFF", label: "Aus" }, { value: "ALL", label: "Alle" }, { value: "SINGLE", label: "Einzeln" }]} />
        </Field>
        <Field label={`Skip-Quote: ${globalSkip ? "global" : Math.round((s.skip_ratio < 0 ? 0.55 : s.skip_ratio) * 100) + " %"}`}>
          <div className="flex items-center gap-3 pt-1">
            <Slider value={[Math.round((s.skip_ratio < 0 ? 0.55 : s.skip_ratio) * 100)]} min={0} max={100} step={5} disabled={globalSkip} onValueChange={(v) => set("skip_ratio", (Array.isArray(v) ? v[0] : (v as number)) / 100)} />
            <label className="flex shrink-0 items-center gap-2 text-xs text-muted-foreground">
              <Switch size="sm" checked={globalSkip} onCheckedChange={setGlobalSkip} /> global
            </label>
          </div>
        </Field>
        <Field label={`Standard-Lautstärke: ${s.volume} %`}>
          <Slider className="pt-2" value={[s.volume]} min={0} max={150} onValueChange={(v) => set("volume", Array.isArray(v) ? v[0] : (v as number))} />
        </Field>
        <div className="md:col-span-2">
          <Toggle label="📻 Autoplay" hint="Ist die Warteschlange leer, laufen ähnliche Songs (YouTube-Mix) weiter." checked={s.autoplay} onChange={(v) => set("autoplay", v)} />
        </div>
      </CardContent>
      <CardFooter className="justify-end">
        <Button onClick={save}>
          <SaveIcon /> Speichern
        </Button>
      </CardFooter>
    </Card>
  )
}

// ---------------------------------------------------------------------------------------------
type Cfg = Record<string, any>

export function BotSettings({ version, onRestart }: { version: string; onRestart: () => void }) {
  const [cfg, setCfg] = useState<Cfg | null>(null)
  const [token, setToken] = useState("")
  const [password, setPassword] = useState("")
  const [upd, setUpd] = useState<string | null>(null)
  const file = useRef<HTMLInputElement>(null)
  useEffect(() => {
    api<Cfg>("/api/config").then(setCfg).catch(err)
  }, [])
  if (!cfg) return <Loader2Icon className="m-8 animate-spin text-muted-foreground" />
  const set = (k: string, v: unknown) => setCfg((c) => ({ ...c!, [k]: v }))
  const str = (k: string, label: string, hint?: string, type = "text") => (
    <Field label={label} hint={hint} htmlFor={"c_" + k}>
      <Input id={"c_" + k} type={type} value={cfg[k] ?? ""} onChange={(e) => set(k, type === "number" ? +e.target.value : e.target.value)} />
    </Field>
  )

  async function save() {
    const body = { ...cfg, token, owner: cfg!.owner || "0", web: { ...cfg!.web, password } }
    delete (body as Cfg).has_token
    delete (body as Cfg).detected_owner
    try {
      const r = await api<{ restart_needed: boolean }>("/api/config", { body })
      setToken("")
      setPassword("")
      toast.success(r.restart_needed ? "Gespeichert – Neustart nötig, damit alles greift." : "Gespeichert")
    } catch (e) {
      err(e)
    }
  }

  async function upload() {
    const f = file.current?.files?.[0]
    if (!f) return toast.error("Bitte eine ZIP-Datei wählen")
    if (!confirm(`Update „${f.name}“ installieren? Der Bot startet danach neu.`)) return
    setUpd(`Lade hoch und installiere … (${Math.round(f.size / 1048576)} MB)`)
    try {
      const r = await api<{ old: string; new: string }>("/api/update", { raw: f, method: "POST", headers: { "Content-Type": "application/zip" } })
      setUpd(`✅ ${r.old} → ${r.new} installiert. Bot startet neu …`)
      const wait = async () => {
        try {
          const s = await api<{ version: string }>("/api/status")
          setUpd(`✅ Läuft wieder – Version ${s.version}`)
        } catch {
          setTimeout(wait, 2000)
        }
      }
      setTimeout(wait, 4000)
    } catch (e) {
      setUpd("❌ " + (e as Error).message)
    }
  }

  return (
    <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_minmax(0,24rem)]">
      <Card>
        <CardHeader>
          <CardTitle>Bot-Einstellungen</CardTitle>
          <CardDescription>config.toml – Änderungen an Token, Port oder Log-Level brauchen einen Neustart.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-6">
          <div className="grid gap-4 md:grid-cols-2">
            <Field label="Bot-Token" hint="Leer lassen = unverändert. Wird in token.env gespeichert." htmlFor="c_token">
              <Input id="c_token" type="password" value={token} placeholder={cfg.has_token ? "•••••• (gesetzt)" : "kein Token gesetzt!"} onChange={(e) => setToken(e.target.value)} />
            </Field>
            <Field label="Owner-ID" hint={`Leer = automatisch (erkannt: ${cfg.detected_owner})`} htmlFor="c_owner">
              <Input id="c_owner" value={cfg.owner === "0" ? "" : cfg.owner} onChange={(e) => set("owner", e.target.value)} />
            </Field>
            {str("game", "Aktivität", "z.B. „Playing /play“, „Listening music“, „NONE“")}
            <Field label="Status">
              <Pick value={String(cfg.status).toUpperCase()} onChange={(v) => set("status", v)} options={["ONLINE", "IDLE", "DND", "INVISIBLE"].map((v) => ({ value: v, label: v }))} />
            </Field>
          </div>
          <Separator />
          <div className="grid gap-4 md:grid-cols-3">
            {str("maxtime", "Max. Songlänge (s)", "0 = unbegrenzt", "number")}
            {str("maxytplaylistpages", "Max. Playlist-Seiten", "à 100 Titel", "number")}
            {str("skipratio", "Globale Skip-Quote", "0–1, z.B. 0.55", "number")}
            {str("alonetimeuntilstop", "Allein-Timeout (s)", "0 = aus", "number")}
            {str("playlistsfolder", "Playlist-Ordner")}
            <Field label="Log-Level">
              <Pick value={cfg.loglevel || "info"} onChange={(v) => set("loglevel", v)} options={["error", "warn", "info", "debug", "trace"].map((v) => ({ value: v, label: v }))} />
            </Field>
          </div>
          <Separator />
          <div className="grid gap-4 md:grid-cols-5">
            {str("success", "Erfolg")}
            {str("warning", "Warnung")}
            {str("error", "Fehler")}
            {str("loading", "Laden")}
            {str("searching", "Suchen")}
          </div>
          <div className="grid gap-2 md:grid-cols-2">
            <Toggle label="Im Kanal bleiben" hint="Nach Queue-Ende nicht verlassen" checked={cfg.stayinchannel} onChange={(v) => set("stayinchannel", v)} />
            <Toggle label="Song im Status" hint="Wenn nur ein Server Musik spielt" checked={cfg.songinstatus} onChange={(v) => set("songinstatus", v)} />
            <Toggle label="yt-dlp Auto-Update" hint="Täglich, DM an den Owner" checked={cfg.updatealerts} onChange={(v) => set("updatealerts", v)} />
            <Toggle label="/owner eval erlauben" hint="Nur für Entwickler" checked={cfg.eval} onChange={(v) => set("eval", v)} />
          </div>
          <Separator />
          <div className="grid gap-4 md:grid-cols-2">
            <Field label="Dashboard-Port" htmlFor="c_port">
              <Input id="c_port" type="number" value={cfg.web.port} onChange={(e) => set("web", { ...cfg.web, port: +e.target.value })} />
            </Field>
            <Field label="Neues Dashboard-Passwort" hint="Leer = unverändert" htmlFor="c_pw">
              <Input id="c_pw" type="password" value={password} onChange={(e) => setPassword(e.target.value)} />
            </Field>
          </div>
        </CardContent>
        <CardFooter className="justify-between gap-2">
          <Button variant="outline" onClick={onRestart}>
            <PowerIcon /> Neu starten
          </Button>
          <Button onClick={save}>
            <SaveIcon /> Speichern
          </Button>
        </CardFooter>
      </Card>
      <Card className="h-fit">
        <CardHeader>
          <CardTitle>Update</CardTitle>
          <CardDescription>Installiert: v{version}. Neue Release-ZIP hochladen – der Bot startet danach neu.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <Input ref={file} type="file" accept=".zip" />
          <Button onClick={upload}>
            <UploadIcon /> Update installieren
          </Button>
          {upd && <p className="text-sm text-muted-foreground">{upd}</p>}
        </CardContent>
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------------------------------------
export function Playlists() {
  const [names, setNames] = useState<string[]>([])
  const [sel, setSel] = useState("")
  const [text, setText] = useState("")
  const [newName, setNewName] = useState("")
  async function load(select?: string) {
    const n = await api<string[]>("/api/playlists")
    setNames(n)
    const s = select ?? (n.includes(sel) ? sel : (n[0] ?? ""))
    setSel(s)
    setText(s ? (await api<{ text: string }>(`/api/playlists/${encodeURIComponent(s)}`)).text : "")
  }
  useEffect(() => {
    load().catch(err)
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <Card>
      <CardHeader>
        <CardTitle>Server-Playlists</CardTitle>
        <CardDescription>Eine Zeile = Link oder Suchbegriff. „#shuffle“ mischt beim Abspielen. Persönliche Playlists verwalten Nutzer mit /playlist.</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-col gap-2 sm:flex-row">
          <div className="sm:w-64">
            <Pick value={sel} onChange={(v) => load(v).catch(err)} options={names.map((n) => ({ value: n, label: n }))} placeholder="Keine Playlists" />
          </div>
          <form
            className="flex flex-1 gap-2"
            onSubmit={async (e) => {
              e.preventDefault()
              const n = newName.trim().replace(/\s+/g, "_")
              if (!n) return
              try {
                await api(`/api/playlists/${encodeURIComponent(n)}`, { method: "PUT", body: { text: "" } })
                setNewName("")
                await load(n)
              } catch (er) {
                err(er)
              }
            }}
          >
            <Input value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="Neue Playlist …" />
            <Button type="submit" variant="outline">
              <PlusIcon /> Anlegen
            </Button>
          </form>
        </div>
        <Textarea className="min-h-72 font-mono text-xs" value={text} onChange={(e) => setText(e.target.value)} disabled={!sel} />
      </CardContent>
      <CardFooter className="justify-between">
        <Button
          variant="destructive"
          disabled={!sel}
          onClick={async () => {
            if (!confirm(`Playlist „${sel}“ löschen?`)) return
            await api(`/api/playlists/${encodeURIComponent(sel)}`, { method: "DELETE" }).catch(err)
            load("").catch(err)
          }}
        >
          <Trash2Icon /> Löschen
        </Button>
        <Button
          disabled={!sel}
          onClick={() =>
            api(`/api/playlists/${encodeURIComponent(sel)}`, { method: "PUT", body: { text } })
              .then(() => toast.success("Gespeichert"))
              .catch(err)
          }
        >
          <SaveIcon /> Speichern
        </Button>
      </CardFooter>
    </Card>
  )
}

// ---------------------------------------------------------------------------------------------
export function YouTube() {
  const [info, setInfo] = useState<Cfg | null>(null)
  const [cookies, setCookies] = useState<Cfg | null>(null)
  const [args, setArgs] = useState("")
  const [count, setCount] = useState(5)
  const [out, setOut] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  async function load() {
    const [y, c, cfg] = await Promise.all([api("/api/ytdlp"), api("/api/cookies"), api("/api/config")])
    setInfo(y)
    setCookies(c)
    setArgs((cfg.ytdlp.extra_args ?? []).join("\n"))
    setCount(cfg.ytdlp.search_results)
  }
  useEffect(() => {
    load().catch(err)
  }, [])

  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <Card>
        <CardHeader>
          <CardTitle>yt-dlp</CardTitle>
          <CardDescription>Lädt und entschlüsselt YouTube – wird täglich automatisch aktualisiert.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2 text-sm">
          {info ? (
            <>
              <div>
                Version <span className="font-semibold">{info.version}</span>
              </div>
              <div className="truncate text-xs text-muted-foreground">{info.path}</div>
              <div className="text-xs">deno: {info.deno}</div>
              <div className="truncate text-xs">ffmpeg: {info.ffmpeg}</div>
            </>
          ) : (
            <Loader2Icon className="animate-spin text-muted-foreground" />
          )}
          {out && <pre className="mt-2 max-h-48 overflow-auto rounded-md bg-muted p-2 text-xs whitespace-pre-wrap">{out}</pre>}
        </CardContent>
        <CardFooter>
          <Button
            variant="outline"
            disabled={busy}
            onClick={async () => {
              setBusy(true)
              setOut("Aktualisiere …")
              try {
                const r = await api("/api/ytdlp/update", { method: "POST" })
                setOut(r.output)
                load()
              } catch (e) {
                setOut((e as Error).message)
              } finally {
                setBusy(false)
              }
            }}
          >
            {busy ? <Loader2Icon className="animate-spin" /> : <RefreshCwIcon />} Jetzt aktualisieren
          </Button>
        </CardFooter>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Cookies</CardTitle>
          <CardDescription>Hilft gegen „Sign in to confirm you're not a bot“ auf Server-IPs. cookies.txt im Netscape-Format.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 text-sm">
          <div>{cookies?.exists ? `✅ cookies.txt vorhanden (${cookies.entries} Einträge)` : "Keine cookies.txt hinterlegt."}</div>
          <Input ref={file} type="file" accept=".txt" />
        </CardContent>
        <CardFooter className="justify-between">
          <Button variant="destructive" disabled={!cookies?.exists} onClick={() => api("/api/cookies", { method: "DELETE" }).then(load).catch(err)}>
            <Trash2Icon /> Entfernen
          </Button>
          <Button
            onClick={async () => {
              const f = file.current?.files?.[0]
              if (!f) return toast.error("Datei wählen")
              try {
                await api("/api/cookies", { method: "POST", raw: await f.text(), headers: { "Content-Type": "text/plain" } })
                toast.success("Cookies gespeichert")
                load()
              } catch (e) {
                err(e)
              }
            }}
          >
            <DownloadIcon /> Hochladen
          </Button>
        </CardFooter>
      </Card>
      <Card className="lg:col-span-2">
        <CardHeader>
          <CardTitle>Erweitert</CardTitle>
        </CardHeader>
        <CardContent className="grid gap-4 md:grid-cols-[1fr_12rem]">
          <Field label="Zusätzliche yt-dlp-Argumente" hint="Eins pro Zeile, z.B. --extractor-args">
            <Textarea className="min-h-28 font-mono text-xs" value={args} onChange={(e) => setArgs(e.target.value)} />
          </Field>
          <Field label="Suchtreffer (/search)" hint="1–25">
            <Input type="number" min={1} max={25} value={count} onChange={(e) => setCount(+e.target.value)} />
          </Field>
        </CardContent>
        <CardFooter className="justify-end">
          <Button
            onClick={() =>
              api("/api/config", { body: { ytdlp: { extra_args: args.split("\n").map((s) => s.trim()).filter(Boolean), search_results: count } } })
                .then(() => toast.success("Gespeichert"))
                .catch(err)
            }
          >
            <SaveIcon /> Speichern
          </Button>
        </CardFooter>
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------------------------------------
export function Logs() {
  const [lines, setLines] = useState<string[]>([])
  const ref = useRef<HTMLPreElement>(null)
  useEffect(() => {
    const load = () => api<string[]>("/api/logs").then(setLines).catch(() => {})
    load()
    const t = setInterval(load, 3000)
    return () => clearInterval(t)
  }, [])
  useEffect(() => {
    ref.current?.scrollTo(0, ref.current.scrollHeight)
  }, [lines])
  return (
    <Card>
      <CardHeader>
        <CardTitle>Logs</CardTitle>
        <CardDescription>Die letzten 500 Zeilen, aktualisiert alle 3 Sekunden.</CardDescription>
      </CardHeader>
      <CardContent>
        <pre ref={ref} className="h-[60vh] overflow-auto rounded-md bg-muted p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap">
          {lines.join("\n")}
        </pre>
      </CardContent>
    </Card>
  )
}
