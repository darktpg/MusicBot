import { useEffect, useRef, useState } from "react"
import { toast } from "sonner"
import {
  DndContext,
  KeyboardSensor,
  PointerSensor,
  TouchSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core"
import { SortableContext, arrayMove, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable"
import { CSS } from "@dnd-kit/utilities"
import {
  CheckIcon,
  DicesIcon,
  GripVerticalIcon,
  HeadphoneOffIcon,
  HistoryIcon,
  ListMusicIcon,
  ListPlusIcon,
  Loader2Icon,
  PanelTopIcon,
  PauseIcon,
  PlayIcon,
  PlusIcon,
  RadioIcon,
  Repeat1Icon,
  RepeatIcon,
  SearchIcon,
  ShuffleIcon,
  SkipBackIcon,
  SkipForwardIcon,
  SquareIcon,
  Trash2Icon,
  Volume1Icon,
  Volume2Icon,
  VolumeXIcon,
  XIcon,
  ZapIcon,
} from "lucide-react"

import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Skeleton } from "@/components/ui/skeleton"
import { Slider } from "@/components/ui/slider"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { api, control, fmt, thumb, type Guild, type SearchResult, type Track } from "@/lib/api"
import { cn } from "cn"

function one(v: number | readonly number[]): number {
  return Array.isArray(v) ? (v[0] as number) : (v as number)
}

export async function act(gid: string, action: string, extra: Record<string, unknown> = {}) {
  try {
    await control(gid, action, extra)
  } catch (e) {
    toast.error((e as Error).message)
  }
}

function Tip({ label, children }: { label: string; children: React.ReactElement }) {
  return (
    <Tooltip>
      <TooltipTrigger render={children} />
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

export function Cover({ t, className, hq }: { t: { youtube_id: string | null; thumbnail: string | null }; className?: string; hq?: boolean }) {
  const src = hq && t.youtube_id ? `https://i.ytimg.com/vi/${t.youtube_id}/hqdefault.jpg` : thumb(t)
  return src ? (
    <img src={src} alt="" loading="lazy" className={cn("aspect-video shrink-0 rounded-md bg-muted object-cover", className)} />
  ) : (
    <div className={cn("flex aspect-video shrink-0 items-center justify-center rounded-md bg-muted text-muted-foreground", className)}>
      <ListMusicIcon className="size-5" />
    </div>
  )
}

/** Position lokal weiterzählen, bis das nächste Live-Update kommt. */
export function usePosition(g: Guild) {
  const c = g.current
  const [pos, setPos] = useState(g.position)
  useEffect(() => setPos(g.position), [g.position, c?.url])
  useEffect(() => {
    if (!c || g.paused || c.loading) return
    const t = setInterval(() => setPos((p) => p + 1000), 1000)
    return () => clearInterval(t)
  }, [c, g.paused])
  return [Math.min(pos, c?.duration ?? Infinity), setPos] as const
}

// ---------------------------------------------------------------- Läuft gerade

function NowPlaying({ g }: { g: Guild }) {
  const c = g.current
  const [pos, setPos] = usePosition(g)
  const [seeking, setSeeking] = useState<number | null>(null)
  const [vol, setVol] = useState<number | null>(null)
  const s = g.settings
  const repeatLabel = s.repeat_mode === "OFF" ? "Repeat aus" : s.repeat_mode === "ALL" ? "Repeat: alle" : "Repeat: einzeln"
  const volume = vol ?? g.volume
  const VolIcon = volume === 0 ? VolumeXIcon : volume < 60 ? Volume1Icon : Volume2Icon
  const shown = seeking ?? pos
  const channel = g.voice_channels.find((v) => v.id === g.voice_channel)?.name
  const bg = c ? thumb(c) : null

  return (
    <Card className="relative isolate overflow-hidden">
      {bg && <img src={bg} alt="" aria-hidden className="absolute inset-0 -z-10 size-full scale-125 object-cover opacity-25 blur-3xl saturate-150 dark:opacity-30" />}
      <CardContent className="flex flex-col gap-5">
        <div className="flex items-center gap-2 text-xs text-muted-foreground">
          <span className={cn("size-2 rounded-full", g.voice_channel ? (c && !g.paused ? "animate-pulse bg-emerald-500" : "bg-amber-500") : "bg-muted-foreground/40")} />
          <span className="truncate">{channel ? `Verbunden mit ${channel}` : "Nicht verbunden"}</span>
          <div className="ml-auto flex gap-1.5">
            {s.autoplay && (
              <Badge variant="secondary">
                <RadioIcon /> Autoplay
              </Badge>
            )}
            <Badge variant="outline">{s.queue_type === "FAIR" ? "Fair" : "Linear"}</Badge>
          </div>
        </div>

        {c ? (
          <div className="flex flex-col gap-4 sm:flex-row sm:items-center lg:flex-col lg:items-stretch 2xl:flex-row 2xl:items-center">
            <a href={c.url} target="_blank" rel="noreferrer" className="relative shrink-0">
              <Cover t={c} hq className="w-full rounded-xl shadow-lg sm:w-56 lg:w-full 2xl:w-56" />
              {c.loading && (
                <div className="absolute inset-0 flex items-center justify-center rounded-xl bg-background/60 backdrop-blur-sm">
                  <Loader2Icon className="size-7 animate-spin" />
                </div>
              )}
            </a>
            <div className="min-w-0 flex-1">
              <a href={c.url} target="_blank" rel="noreferrer" className="line-clamp-2 text-xl font-semibold tracking-tight hover:underline">
                {c.title}
              </a>
              <div className="mt-1 truncate text-sm text-muted-foreground">{c.author ?? "Unbekannt"}</div>
              <div className="mt-2 flex flex-wrap gap-1.5">
                <Badge variant="outline">{c.requester === "Autoplay" ? "📻 Autoplay" : `von ${c.requester}`}</Badge>
                {c.loading && (
                  <Badge variant="secondary">
                    <Loader2Icon className="animate-spin" /> lädt …
                  </Badge>
                )}
                {g.paused && <Badge variant="secondary">pausiert</Badge>}
              </div>
            </div>
          </div>
        ) : (
          <div className="flex items-center gap-4 rounded-xl border border-dashed p-6 text-muted-foreground">
            <ListMusicIcon className="size-8 shrink-0" />
            <div>
              <div className="font-medium text-foreground">Nichts läuft gerade</div>
              <div className="text-sm">Such einen Song – oder schalte Autoplay ein.</div>
            </div>
          </div>
        )}

        {c && (
          <div className="flex flex-col gap-1.5">
            <Slider
              value={[shown]}
              min={0}
              max={c.duration ?? 1}
              disabled={c.duration == null}
              onValueChange={(v) => setSeeking(one(v))}
              onValueCommitted={(v) => {
                const ms = one(v)
                setSeeking(null)
                setPos(ms)
                act(g.id, "seek", { value: Math.round(ms) })
              }}
            />
            <div className="flex justify-between font-mono text-xs text-muted-foreground tabular-nums">
              <span>{fmt(shown)}</span>
              <span>{c.duration == null ? "LIVE" : `-${fmt(Math.max(0, c.duration - shown))}`}</span>
            </div>
          </div>
        )}

        <div className="flex items-center justify-center gap-1.5 sm:gap-2">
          <Tip label={repeatLabel}>
            <Button variant={s.repeat_mode !== "OFF" ? "secondary" : "ghost"} size="icon-lg" aria-label={repeatLabel} className={cn(s.repeat_mode !== "OFF" && "text-emerald-600 dark:text-emerald-400")} onClick={() => act(g.id, "repeat")}>
              {s.repeat_mode === "SINGLE" ? <Repeat1Icon /> : <RepeatIcon />}
            </Button>
          </Tip>
          <Tip label="Zurück">
            <Button variant="ghost" size="icon-lg" aria-label="Zurück" disabled={g.history.length === 0} onClick={() => act(g.id, "previous")}>
              <SkipBackIcon className="size-5" />
            </Button>
          </Tip>
          <Button size="icon-lg" className="size-14 rounded-full shadow-md [&_svg]:size-6!" aria-label={g.paused ? "Fortsetzen" : "Pause"} disabled={!c} onClick={() => act(g.id, g.paused ? "resume" : "pause")}>
            {g.paused || !c ? <PlayIcon className="fill-current" /> : <PauseIcon className="fill-current" />}
          </Button>
          <Tip label="Überspringen">
            <Button variant="ghost" size="icon-lg" aria-label="Überspringen" disabled={!c} onClick={() => act(g.id, "skip")}>
              <SkipForwardIcon className="size-5" />
            </Button>
          </Tip>
          <Tip label="Mischen">
            <Button variant="ghost" size="icon-lg" aria-label="Mischen" disabled={g.queue_length < 2} onClick={() => act(g.id, "shuffle")}>
              <ShuffleIcon />
            </Button>
          </Tip>
        </div>

        <div className="flex items-center gap-3">
          <button type="button" className="text-muted-foreground hover:text-foreground" aria-label={volume === 0 ? "Ton an" : "Stumm"} onClick={() => act(g.id, "volume", { value: volume === 0 ? 100 : 0 })}>
            <VolIcon className="size-4" />
          </button>
          <Slider
            value={[volume]}
            min={0}
            max={150}
            onValueChange={(v) => setVol(one(v))}
            onValueCommitted={(v) => {
              setVol(null)
              act(g.id, "volume", { value: one(v) })
            }}
          />
          <span className="w-10 text-right font-mono text-xs text-muted-foreground tabular-nums">{volume}%</span>
        </div>

        <div className="flex flex-wrap gap-2">
          <Button variant={s.autoplay ? "default" : "outline"} size="sm" onClick={() => act(g.id, "autoplay")}>
            <RadioIcon /> Autoplay {s.autoplay ? "an" : "aus"}
          </Button>
          <Button variant="outline" size="sm" disabled={!c} onClick={() => act(g.id, "panel")}>
            <PanelTopIcon /> Panel neu posten
          </Button>
          <Button variant="ghost" size="sm" className="ml-auto text-destructive hover:text-destructive" disabled={!c && !g.voice_channel} onClick={() => act(g.id, "stop")}>
            <SquareIcon /> Stopp
          </Button>
        </div>
      </CardContent>
    </Card>
  )
}

// ---------------------------------------------------------------- Als Nächstes / Autoplay

function ReadyBadge({ g, url }: { g: Guild; url: string }) {
  if (!g.next || g.next.url !== url) return null
  if (g.next.ready)
    return (
      <Badge className="bg-emerald-500/15 text-emerald-700 dark:text-emerald-400">
        <ZapIcon /> startbereit
      </Badge>
    )
  if (g.next.cached)
    return (
      <Badge variant="secondary">
        <CheckIcon /> vorgeladen
      </Badge>
    )
  return (
    <Badge variant="outline">
      <Loader2Icon className="animate-spin" /> lädt vor
    </Badge>
  )
}

function UpNext({ g }: { g: Guild }) {
  const s = g.settings
  const queued = g.queue[0]
  const auto = !queued && s.autoplay ? g.autoplay_next : null
  const repeatOne = s.repeat_mode === "SINGLE" && g.current
  const t = repeatOne ? g.current : (queued ?? auto)

  return (
    <Card size="sm">
      <CardHeader>
        <CardTitle className="flex items-center gap-2">{auto ? <RadioIcon className="size-4 text-primary" /> : <SkipForwardIcon className="size-4" />} Als Nächstes</CardTitle>
        <CardDescription>{repeatOne ? "Repeat einzeln" : queued ? "aus der Warteschlange" : auto ? "Autoplay-Vorschlag – ähnlich zum aktuellen Song" : s.autoplay ? "Autoplay sucht …" : "nichts geplant"}</CardDescription>
        {t && (
          <CardAction>
            <ReadyBadge g={g} url={t.url} />
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        {t ? (
          <div className="flex items-center gap-3">
            <Cover t={t} className="w-24" />
            <div className="min-w-0 flex-1">
              <a href={t.url} target="_blank" rel="noreferrer" className="line-clamp-2 text-sm font-medium hover:underline">
                {t.title}
              </a>
              <div className="truncate text-xs text-muted-foreground">
                {t.author ?? ""} · {fmt(t.duration)}
              </div>
            </div>
          </div>
        ) : g.autoplay_busy ? (
          <div className="flex items-center gap-3">
            <Skeleton className="aspect-video w-24" />
            <div className="flex flex-1 flex-col gap-1.5">
              <Skeleton className="h-4 w-3/4" />
              <Skeleton className="h-3 w-1/2" />
            </div>
          </div>
        ) : !s.autoplay ? (
          <div className="flex items-center justify-between gap-3 text-sm text-muted-foreground">
            <span>Wenn die Queue leer ist, endet die Musik.</span>
            <Button size="sm" variant="outline" onClick={() => act(g.id, "autoplay", { value: true })}>
              <RadioIcon /> Autoplay
            </Button>
          </div>
        ) : (
          <div className="text-sm text-muted-foreground">Sobald ein YouTube-Song läuft, erscheint hier ein Vorschlag.</div>
        )}
        {auto && (
          <div className="flex gap-2">
            <Button size="sm" variant="outline" disabled={g.autoplay_busy} onClick={() => act(g.id, "autoplay_reroll")}>
              {g.autoplay_busy ? <Loader2Icon className="animate-spin" /> : <DicesIcon />} Anderer Vorschlag
            </Button>
            <Button size="sm" variant="ghost" onClick={() => act(g.id, "autoplay_keep")}>
              <PlusIcon /> In die Queue
            </Button>
          </div>
        )}
      </CardContent>
    </Card>
  )
}

function Listeners({ g }: { g: Guild }) {
  if (!g.voice_channel) return null
  return (
    <Card size="sm">
      <CardHeader>
        <CardTitle>Im Sprachkanal</CardTitle>
        <CardDescription>{g.listeners.length === 0 ? "Niemand außer dem Bot" : `${g.listeners.length} ${g.listeners.length === 1 ? "Person" : "Personen"}`}</CardDescription>
      </CardHeader>
      {g.listeners.length > 0 && (
        <CardContent className="flex flex-wrap gap-2">
          {g.listeners.map((l) => (
            <div key={l.id} className="flex items-center gap-2 rounded-full border bg-background/50 py-0.5 pr-3 pl-0.5">
              <Avatar className="size-6">
                <AvatarImage src={l.avatar} alt="" />
                <AvatarFallback className="text-[10px]">{l.name.slice(0, 2)}</AvatarFallback>
              </Avatar>
              <span className="max-w-32 truncate text-xs">{l.name}</span>
              {l.deaf && <HeadphoneOffIcon className="size-3 text-muted-foreground" aria-label="taub geschaltet" />}
            </div>
          ))}
        </CardContent>
      )}
    </Card>
  )
}

// ---------------------------------------------------------------- Suche

function AddMusic({ g, className, bare }: { g: Guild; className?: string; bare?: boolean }) {
  const [q, setQ] = useState("")
  const [source, setSource] = useState("youtube")
  const [channel, setChannel] = useState<string>("")
  const [results, setResults] = useState<SearchResult[] | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [preview, setPreview] = useState<string | null>(null)
  const needChannel = !g.voice_channel
  const isUrl = /^https?:\/\//i.test(q.trim())

  useEffect(() => {
    if (!channel) setChannel(g.settings.voice_channel_id !== "0" ? g.settings.voice_channel_id : (g.voice_channels[0]?.id ?? ""))
  }, [g.id]) // eslint-disable-line react-hooks/exhaustive-deps

  async function play(query: string, next = false) {
    setBusy(query + next)
    try {
      const r = await api<{ message: string }>(`/api/guild/${g.id}/play`, { body: { query, channel_id: channel, next } })
      toast.success(r.message)
      if (isUrl) setQ("")
    } catch (e) {
      toast.error((e as Error).message)
    } finally {
      setBusy(null)
    }
  }

  async function search() {
    if (!q.trim()) return
    if (isUrl) return play(q.trim())
    setBusy("search")
    setPreview(null)
    try {
      setResults(await api<SearchResult[]>(`/api/search?source=${source}&q=${encodeURIComponent(q.trim())}`))
    } catch (e) {
      toast.error((e as Error).message)
    } finally {
      setBusy(null)
    }
  }

  return (
    <Card className={cn(bare && "gap-0 bg-transparent py-0 ring-0", className)}>
      {!bare && (
        <CardHeader>
          <CardTitle>Musik hinzufügen</CardTitle>
          <CardDescription>Suchen oder Link einfügen – YouTube, SoundCloud, Playlists, Streams</CardDescription>
        </CardHeader>
      )}
      <CardContent className={cn("flex min-h-0 flex-1 flex-col gap-3", bare && "px-0")}>
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            search()
          }}
        >
          <div className="relative flex-1">
            <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Songtitel oder Link …" className="h-9 pr-8 pl-8" enterKeyHint="search" />
            {q && (
              <button type="button" aria-label="Leeren" className="absolute top-1/2 right-2 -translate-y-1/2 text-muted-foreground hover:text-foreground" onClick={() => setQ("")}>
                <XIcon className="size-4" />
              </button>
            )}
          </div>
          <Button type="submit" size="lg" className="h-9" disabled={busy === "search" || !q.trim()}>
            {busy === "search" || (isUrl && busy) ? <Loader2Icon className="animate-spin" /> : isUrl ? <PlayIcon /> : <SearchIcon />}
            <span className="hidden sm:inline">{isUrl ? "Abspielen" : "Suchen"}</span>
          </Button>
        </form>
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <div className="flex gap-1 rounded-lg bg-muted p-0.5">
            {[
              ["youtube", "YouTube"],
              ["soundcloud", "SoundCloud"],
            ].map(([v, l]) => (
              <button key={v} type="button" onClick={() => setSource(v)} className={cn("rounded-md px-2.5 py-1 text-xs font-medium", source === v ? "bg-background shadow-sm" : "text-muted-foreground")}>
                {l}
              </button>
            ))}
          </div>
          {needChannel && (
            <Select value={channel} onValueChange={(v) => setChannel(v as string)} items={g.voice_channels.map((v) => ({ value: v.id, label: v.name }))}>
              <SelectTrigger size="sm" className="min-w-40">
                <SelectValue placeholder="Sprachkanal wählen" />
              </SelectTrigger>
              <SelectContent>
                {g.voice_channels.map((v) => (
                  <SelectItem key={v.id} value={v.id}>
                    {v.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
        </div>
        {busy === "search" && (
          <div className="flex flex-col gap-2">
            {[0, 1, 2, 3].map((i) => (
              <div key={i} className="flex items-center gap-3 p-2">
                <Skeleton className="aspect-video w-24" />
                <div className="flex flex-1 flex-col gap-1.5">
                  <Skeleton className="h-4 w-4/5" />
                  <Skeleton className="h-3 w-1/3" />
                </div>
              </div>
            ))}
          </div>
        )}
        {results && busy !== "search" && (
          <div className="-mx-2 flex min-h-0 flex-col gap-0.5 overflow-y-auto px-2 lg:flex-1">
            <div className="flex items-center justify-between">
              <span className="text-xs text-muted-foreground">{results.length} Treffer</span>
              <Button variant="ghost" size="icon-xs" aria-label="Ergebnisse schließen" onClick={() => setResults(null)}>
                <XIcon />
              </Button>
            </div>
            {results.map((r) => (
              <div key={r.url} className="flex flex-col gap-2 rounded-lg p-1.5 hover:bg-muted/60">
                <div className="flex items-center gap-3">
                  <button type="button" onClick={() => setPreview(preview === r.url ? null : r.url)} className="relative shrink-0" title="Vorschau">
                    <Cover t={r} className="w-24" />
                    <span className="absolute right-1 bottom-1 rounded bg-black/75 px-1 font-mono text-[10px] text-white">{fmt(r.duration_ms)}</span>
                  </button>
                  <div className="min-w-0 flex-1">
                    <div className="line-clamp-2 text-sm font-medium">{r.title}</div>
                    <div className="truncate text-xs text-muted-foreground">{r.author ?? "?"}</div>
                  </div>
                  <div className="flex shrink-0 flex-col gap-1 sm:flex-row">
                    <Tip label="In die Queue">
                      <Button size="icon" aria-label="In die Queue" disabled={busy !== null} onClick={() => play(r.url)}>
                        {busy === r.url + false ? <Loader2Icon className="animate-spin" /> : <PlayIcon />}
                      </Button>
                    </Tip>
                    <Tip label="Als Nächstes">
                      <Button size="icon" variant="outline" aria-label="Als Nächstes" disabled={busy !== null} onClick={() => play(r.url, true)}>
                        {busy === r.url + true ? <Loader2Icon className="animate-spin" /> : <ListPlusIcon />}
                      </Button>
                    </Tip>
                  </div>
                </div>
                {preview === r.url && r.youtube_id && (
                  <iframe className="aspect-video w-full rounded-md" src={`https://www.youtube-nocookie.com/embed/${r.youtube_id}?autoplay=1`} allow="autoplay; encrypted-media" title={r.title} />
                )}
              </div>
            ))}
          </div>
        )}
      </CardContent>
    </Card>
  )
}

// ---------------------------------------------------------------- Warteschlange

function QueueRow({ g, t, i, id }: { g: Guild; t: Track; i: number; id: string }) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id })
  return (
    <div
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("group flex items-center gap-2 rounded-lg p-1.5 pr-1 hover:bg-muted/60", isDragging && "z-10 bg-card shadow-lg ring-2 ring-ring/40")}
    >
      <button type="button" className="cursor-grab touch-none p-1 text-muted-foreground active:cursor-grabbing" aria-label="Verschieben" {...attributes} {...listeners}>
        <GripVerticalIcon className="size-4" />
      </button>
      <span className="w-5 text-right font-mono text-xs text-muted-foreground tabular-nums">{i + 1}</span>
      <Cover t={t} className="w-16" />
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium">{t.title}</div>
        <div className="flex items-center gap-1.5 truncate text-xs text-muted-foreground">
          <span>
            {fmt(t.duration)} · {t.requester}
          </span>
          {i === 0 && g.next?.url === t.url && (g.next.ready ? <ZapIcon className="size-3 text-emerald-600 dark:text-emerald-400" aria-label="startbereit" /> : g.next.cached ? <CheckIcon className="size-3" aria-label="vorgeladen" /> : null)}
        </div>
      </div>
      <div className="flex opacity-100 transition-opacity lg:opacity-0 lg:group-hover:opacity-100 lg:focus-within:opacity-100">
        <Tip label="Jetzt spielen">
          <Button variant="ghost" size="icon-sm" aria-label="Jetzt spielen" onClick={() => act(g.id, "play_now", { index: i })}>
            <PlayIcon />
          </Button>
        </Tip>
        <Tip label="Entfernen">
          <Button variant="ghost" size="icon-sm" aria-label="Entfernen" onClick={() => act(g.id, "remove", { index: i })}>
            <Trash2Icon />
          </Button>
        </Tip>
      </div>
    </div>
  )
}

function QueueList({ g }: { g: Guild }) {
  // Lokale Reihenfolge für flüssiges Drag-and-Drop; Server-Updates übernehmen sie danach
  const [items, setItems] = useState(g.queue)
  const dragging = useRef(false)
  useEffect(() => {
    if (!dragging.current) setItems(g.queue)
  }, [g.queue])
  const ids = items.map((t, i) => `${i}|${t.url}`)
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(TouchSensor, { activationConstraint: { delay: 180, tolerance: 6 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  )
  function onDragEnd(e: DragEndEvent) {
    dragging.current = false
    if (!e.over || e.active.id === e.over.id) return
    const from = ids.indexOf(String(e.active.id))
    const to = ids.indexOf(String(e.over.id))
    setItems((it) => arrayMove(it, from, to))
    act(g.id, "move", { from, to })
  }
  if (items.length === 0)
    return (
      <div className="flex flex-col items-center gap-2 rounded-lg border border-dashed p-8 text-center text-sm text-muted-foreground">
        <ListMusicIcon className="size-6" />
        Die Warteschlange ist leer.
        {g.settings.autoplay && g.autoplay_next && <span className="text-xs">Danach läuft der Autoplay-Vorschlag.</span>}
      </div>
    )
  return (
    <DndContext sensors={sensors} collisionDetection={closestCenter} onDragStart={() => (dragging.current = true)} onDragCancel={() => (dragging.current = false)} onDragEnd={onDragEnd}>
      <SortableContext items={ids} strategy={verticalListSortingStrategy}>
        <div className="flex flex-col">
          {items.map((t, i) => (
            <QueueRow key={ids[i]} id={ids[i]} g={g} t={t} i={i} />
          ))}
        </div>
      </SortableContext>
    </DndContext>
  )
}

function HistoryList({ g }: { g: Guild }) {
  if (g.history.length === 0) return <div className="p-6 text-center text-sm text-muted-foreground">Noch nichts gespielt.</div>
  return (
    <div className="flex flex-col">
      {g.history.map((t, i) => (
        <div key={i + t.url} className="group flex items-center gap-2 rounded-lg p-1.5 hover:bg-muted/60">
          <Cover t={t} className="w-16" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm">{t.title}</div>
            <div className="truncate text-xs text-muted-foreground">
              {fmt(t.duration)} · {t.requester}
            </div>
          </div>
          <Tip label={g.voice_channel ? "Nochmal spielen" : "Bot ist in keinem Sprachkanal"}>
            <Button variant="ghost" size="icon-sm" aria-label="Nochmal spielen" disabled={!g.voice_channel} onClick={() => act(g.id, "replay", { index: i })}>
              <PlayIcon />
            </Button>
          </Tip>
          <Tip label="Als Nächstes">
            <Button variant="ghost" size="icon-sm" aria-label="Als Nächstes" disabled={!g.voice_channel} onClick={() => act(g.id, "replay", { index: i, next: true })}>
              <ListPlusIcon />
            </Button>
          </Tip>
        </div>
      ))}
    </div>
  )
}

function Segmented<T extends string>({ value, onChange, items }: { value: T; onChange: (v: T) => void; items: { value: T; label: React.ReactNode }[] }) {
  return (
    <div className="flex gap-1 rounded-lg bg-muted p-0.5">
      {items.map((it) => (
        <button
          key={it.value}
          type="button"
          onClick={() => onChange(it.value)}
          className={cn("flex flex-1 items-center justify-center gap-1.5 rounded-md px-3 py-1 text-xs font-medium whitespace-nowrap transition-colors", value === it.value ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground")}
        >
          {it.label}
        </button>
      ))}
    </div>
  )
}

function QueueCard({ g, className, withSearch }: { g: Guild; className?: string; withSearch?: boolean }) {
  const [tab, setTab] = useState<"queue" | "history" | "search">(withSearch && g.queue_length === 0 ? "search" : "queue")
  const total = g.queue.reduce((a, t) => a + (t.duration ?? 0), 0)
  return (
    <Card className={cn("min-h-0", className)}>
      <CardHeader>
        <CardTitle>{tab === "queue" ? "Warteschlange" : tab === "history" ? "Verlauf" : "Suche"}</CardTitle>
        <CardDescription>
          {tab === "queue" ? `${g.queue_length} Titel · ${fmt(total)}${g.queue_length > g.queue.length ? ` · zeigt ${g.queue.length}` : ""}` : tab === "history" ? `${g.history.length} zuletzt gespielte Songs` : "Songs finden und hinzufügen"}
        </CardDescription>
        {tab === "queue" && (
          <CardAction>
            <Button variant="ghost" size="sm" disabled={g.queue_length === 0} onClick={() => confirm("Warteschlange leeren?") && act(g.id, "clear")}>
              <Trash2Icon /> Leeren
            </Button>
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="flex min-h-0 flex-1 flex-col gap-3">
        <Segmented
          value={tab}
          onChange={setTab}
          items={[
            ...(withSearch ? [{ value: "search" as const, label: <><SearchIcon className="size-3.5" /> Suche</> }] : []),
            { value: "queue" as const, label: <><ListMusicIcon className="size-3.5" /> Queue{g.queue_length ? ` (${g.queue_length})` : ""}</> },
            { value: "history" as const, label: <><HistoryIcon className="size-3.5" /> Verlauf</> },
          ]}
        />
        <div className="-mx-2 min-h-0 flex-1 overflow-y-auto px-2">
          {tab === "queue" ? <QueueList g={g} /> : tab === "history" ? <HistoryList g={g} /> : <AddMusic g={g} bare />}
        </div>
      </CardContent>
    </Card>
  )
}

/** Player-Seite: Desktop nutzt die volle Höhe (Spalten scrollen einzeln), Handy stapelt. */
export function Player({ g }: { g: Guild }) {
  return (
    <div className="grid gap-4 lg:h-full lg:min-h-0 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)] 2xl:grid-cols-[minmax(0,1.05fr)_minmax(0,1fr)_minmax(0,1fr)]">
      <div className="flex min-w-0 flex-col gap-4 lg:min-h-0 lg:overflow-y-auto lg:pr-1">
        <NowPlaying g={g} />
        <UpNext g={g} />
        <Listeners g={g} />
        {/* Suche: auf dem Handy und bei 2 Spalten hier, bei 3 Spalten eigene Spalte */}
        <AddMusic g={g} className="hidden lg:flex 2xl:hidden" />
      </div>
      {/* Handy: Suche/Queue/Verlauf als Tabs */}
      <QueueCard g={g} withSearch className="lg:hidden" />
      <QueueCard g={g} className="hidden lg:flex" />
      <AddMusic g={g} className="hidden min-h-0 2xl:flex" />
    </div>
  )
}
