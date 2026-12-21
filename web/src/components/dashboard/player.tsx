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
  GripVerticalIcon,
  HistoryIcon,
  ListMusicIcon,
  ListPlusIcon,
  Loader2Icon,
  PauseIcon,
  PlayIcon,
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
  PanelTopIcon,
} from "lucide-react"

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

function IconButton({ label, onClick, children, active, disabled, variant }: {
  label: string
  onClick: () => void
  children: React.ReactNode
  active?: boolean
  disabled?: boolean
  variant?: "default" | "outline" | "ghost" | "secondary" | "destructive"
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant={variant ?? (active ? "default" : "outline")}
            size="icon-lg"
            aria-label={label}
            disabled={disabled}
            onClick={onClick}
          />
        }
      >
        {children}
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

function Cover({ t, className }: { t: { youtube_id: string | null; thumbnail: string | null }; className?: string }) {
  const src = thumb(t)
  return src ? (
    <img src={src} alt="" className={cn("aspect-video shrink-0 rounded-md bg-muted object-cover", className)} />
  ) : (
    <div className={cn("flex aspect-video shrink-0 items-center justify-center rounded-md bg-muted text-muted-foreground", className)}>
      <ListMusicIcon className="size-5" />
    </div>
  )
}

async function act(gid: string, action: string, extra: Record<string, unknown> = {}) {
  try {
    await control(gid, action, extra)
  } catch (e) {
    toast.error((e as Error).message)
  }
}

function NowPlaying({ g }: { g: Guild }) {
  const c = g.current
  // Fortschritt lokal weiterzählen, bis das nächste Update kommt
  const [pos, setPos] = useState(g.position)
  const [seeking, setSeeking] = useState<number | null>(null)
  const [vol, setVol] = useState<number | null>(null)
  useEffect(() => setPos(g.position), [g.position, c?.url])
  useEffect(() => {
    if (!c || g.paused || c.loading) return
    const t = setInterval(() => setPos((p) => p + 1000), 1000)
    return () => clearInterval(t)
  }, [c, g.paused])
  const s = g.settings
  const repeatLabel = s.repeat_mode === "OFF" ? "Repeat aus" : s.repeat_mode === "ALL" ? "Repeat: alle" : "Repeat: einzeln"
  const volume = vol ?? g.volume
  const VolIcon = volume === 0 ? VolumeXIcon : volume < 60 ? Volume1Icon : Volume2Icon
  const shown = Math.min(seeking ?? pos, c?.duration ?? Infinity)

  return (
    <Card>
      <CardHeader>
        <CardTitle>Läuft gerade</CardTitle>
        <CardDescription>
          {g.voice_channel ? `Sprachkanal: ${g.voice_channels.find((v) => v.id === g.voice_channel)?.name ?? "?"}` : "Nicht verbunden"}
        </CardDescription>
        <CardAction className="flex gap-1.5">
          {s.autoplay && (
            <Badge variant="secondary">
              <RadioIcon /> Autoplay
            </Badge>
          )}
          <Badge variant="outline">{s.queue_type === "FAIR" ? "Fair" : "Linear"}</Badge>
        </CardAction>
      </CardHeader>
      <CardContent className="flex flex-col gap-5">
        {c ? (
          <div className="flex flex-col gap-4 sm:flex-row sm:items-center">
            <Cover t={c} className="w-full sm:w-48" />
            <div className="min-w-0 flex-1">
              <a href={c.url} target="_blank" rel="noreferrer" className="line-clamp-2 text-lg font-semibold hover:underline">
                {c.title}
              </a>
              <div className="mt-1 truncate text-sm text-muted-foreground">
                {c.author ?? "Unbekannt"} · von {c.requester}
              </div>
              {c.loading && (
                <div className="mt-2 flex items-center gap-2 text-sm text-muted-foreground">
                  <Loader2Icon className="size-4 animate-spin" /> wird geladen …
                </div>
              )}
            </div>
          </div>
        ) : (
          <div className="flex items-center gap-4 rounded-lg border border-dashed p-6 text-muted-foreground">
            <ListMusicIcon className="size-8" />
            <div>
              <div className="font-medium text-foreground">Nichts läuft gerade</div>
              <div className="text-sm">Unten einen Song suchen – oder Autoplay einschalten.</div>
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
              <span>{fmt(c.duration)}</span>
            </div>
          </div>
        )}

        <div className="flex flex-wrap items-center justify-center gap-2">
          <IconButton label="Zurück" disabled={g.history.length === 0} onClick={() => act(g.id, "previous")}>
            <SkipBackIcon />
          </IconButton>
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  size="icon-lg"
                  className="size-11 rounded-full"
                  aria-label={g.paused ? "Fortsetzen" : "Pause"}
                  disabled={!c}
                  onClick={() => act(g.id, g.paused ? "resume" : "pause")}
                />
              }
            >
              {g.paused ? <PlayIcon /> : <PauseIcon />}
            </TooltipTrigger>
            <TooltipContent>{g.paused ? "Fortsetzen" : "Pause"}</TooltipContent>
          </Tooltip>
          <IconButton label="Überspringen" disabled={!c} onClick={() => act(g.id, "skip")}>
            <SkipForwardIcon />
          </IconButton>
          <IconButton label="Stoppen & Queue leeren" variant="destructive" disabled={!c && !g.voice_channel} onClick={() => act(g.id, "stop")}>
            <SquareIcon />
          </IconButton>
          <div className="mx-1 h-6 w-px bg-border" />
          <IconButton label="Mischen" disabled={g.queue_length < 2} onClick={() => act(g.id, "shuffle")}>
            <ShuffleIcon />
          </IconButton>
          <IconButton label={repeatLabel} active={s.repeat_mode !== "OFF"} onClick={() => act(g.id, "repeat")}>
            {s.repeat_mode === "SINGLE" ? <Repeat1Icon /> : <RepeatIcon />}
          </IconButton>
          <IconButton label={s.autoplay ? "Autoplay aus" : "Autoplay an (ähnliche Songs)"} active={s.autoplay} onClick={() => act(g.id, "autoplay")}>
            <RadioIcon />
          </IconButton>
          <IconButton label="Player-Panel in Discord neu posten" variant="ghost" disabled={!c} onClick={() => act(g.id, "panel")}>
            <PanelTopIcon />
          </IconButton>
        </div>

        <div className="flex items-center gap-3">
          <VolIcon className="size-4 shrink-0 text-muted-foreground" />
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
      </CardContent>
    </Card>
  )
}

function AddMusic({ g }: { g: Guild }) {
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
    <Card>
      <CardHeader>
        <CardTitle>Musik hinzufügen</CardTitle>
        <CardDescription>Suchen oder Link einfügen (YouTube, SoundCloud, Playlists, Streams)</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <form
          className="flex flex-col gap-2 sm:flex-row"
          onSubmit={(e) => {
            e.preventDefault()
            search()
          }}
        >
          <div className="relative flex-1">
            <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Songtitel oder Link …" className="h-9 pl-8" />
          </div>
          <div className="flex gap-2">
            <Select value={source} onValueChange={(v) => setSource(v as string)} items={[{ value: "youtube", label: "YouTube" }, { value: "soundcloud", label: "SoundCloud" }]}>
              <SelectTrigger className="h-9 w-32">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="youtube">YouTube</SelectItem>
                <SelectItem value="soundcloud">SoundCloud</SelectItem>
              </SelectContent>
            </Select>
            <Button type="submit" size="lg" className="h-9" disabled={busy === "search"}>
              {busy === "search" ? <Loader2Icon className="animate-spin" /> : isUrl ? <PlayIcon /> : <SearchIcon />}
              {isUrl ? "Abspielen" : "Suchen"}
            </Button>
          </div>
        </form>
        {needChannel && (
          <div className="flex items-center gap-2 text-sm">
            <span className="text-muted-foreground">Sprachkanal:</span>
            <Select value={channel} onValueChange={(v) => setChannel(v as string)} items={g.voice_channels.map((v) => ({ value: v.id, label: v.name }))}>
              <SelectTrigger className="w-56">
                <SelectValue placeholder="Kanal wählen" />
              </SelectTrigger>
              <SelectContent>
                {g.voice_channels.map((v) => (
                  <SelectItem key={v.id} value={v.id}>
                    {v.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        )}
        {busy === "search" && (
          <div className="flex flex-col gap-2">
            {[0, 1, 2].map((i) => (
              <Skeleton key={i} className="h-16 w-full" />
            ))}
          </div>
        )}
        {results && busy !== "search" && (
          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between">
              <span className="text-xs text-muted-foreground">{results.length} Treffer</span>
              <Button variant="ghost" size="icon-xs" aria-label="Ergebnisse schließen" onClick={() => setResults(null)}>
                <XIcon />
              </Button>
            </div>
            {results.map((r) => (
              <div key={r.url} className="flex flex-col gap-2 rounded-lg p-2 hover:bg-muted/60">
                <div className="flex items-center gap-3">
                  <button type="button" onClick={() => setPreview(preview === r.url ? null : r.url)} className="shrink-0" title="Vorschau">
                    <Cover t={r} className="w-24" />
                  </button>
                  <div className="min-w-0 flex-1">
                    <div className="line-clamp-2 text-sm font-medium">{r.title}</div>
                    <div className="truncate text-xs text-muted-foreground">
                      {r.author ?? "?"} · {fmt(r.duration_ms)}
                    </div>
                  </div>
                  <div className="flex shrink-0 gap-1">
                    <Tooltip>
                      <TooltipTrigger render={<Button size="icon" aria-label="Abspielen / anhängen" disabled={busy !== null} onClick={() => play(r.url)} />}>
                        {busy === r.url + false ? <Loader2Icon className="animate-spin" /> : <PlayIcon />}
                      </TooltipTrigger>
                      <TooltipContent>In die Queue</TooltipContent>
                    </Tooltip>
                    <Tooltip>
                      <TooltipTrigger render={<Button size="icon" variant="outline" aria-label="Als Nächstes" disabled={busy !== null} onClick={() => play(r.url, true)} />}>
                        {busy === r.url + true ? <Loader2Icon className="animate-spin" /> : <ListPlusIcon />}
                      </TooltipTrigger>
                      <TooltipContent>Als Nächstes</TooltipContent>
                    </Tooltip>
                  </div>
                </div>
                {preview === r.url && r.youtube_id && (
                  <iframe
                    className="aspect-video w-full rounded-md"
                    src={`https://www.youtube-nocookie.com/embed/${r.youtube_id}?autoplay=1`}
                    allow="autoplay; encrypted-media"
                    title={r.title}
                  />
                )}
              </div>
            ))}
          </div>
        )}
      </CardContent>
    </Card>
  )
}

function QueueRow({ t, i, id, onRemove }: { t: Track; i: number; id: string; onRemove: () => void }) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id })
  return (
    <div
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("group flex items-center gap-2 rounded-lg border bg-card p-1.5 pr-2", isDragging && "z-10 shadow-lg ring-2 ring-ring/40")}
    >
      <button type="button" className="cursor-grab touch-none p-1 text-muted-foreground active:cursor-grabbing" aria-label="Verschieben" {...attributes} {...listeners}>
        <GripVerticalIcon className="size-4" />
      </button>
      <span className="w-6 text-right font-mono text-xs text-muted-foreground tabular-nums">{i + 1}</span>
      <Cover t={t} className="w-16" />
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium">{t.title}</div>
        <div className="truncate text-xs text-muted-foreground">
          {fmt(t.duration)} · {t.requester}
        </div>
      </div>
      <Button variant="ghost" size="icon-sm" aria-label="Entfernen" className="opacity-60 group-hover:opacity-100" onClick={onRemove}>
        <Trash2Icon />
      </Button>
    </div>
  )
}

function Queue({ g }: { g: Guild }) {
  // Lokale Reihenfolge für flüssiges Drag-and-Drop; Server-Updates übernehmen sie danach
  const [items, setItems] = useState(g.queue)
  const dragging = useRef(false)
  useEffect(() => {
    if (!dragging.current) setItems(g.queue)
  }, [g.queue])
  const ids = items.map((t, i) => `${i}|${t.url}`)
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(TouchSensor, { activationConstraint: { delay: 150, tolerance: 6 } }),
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
  const total = g.queue.reduce((a, t) => a + (t.duration ?? 0), 0)

  return (
    <Card className="min-h-0">
      <CardHeader>
        <CardTitle>Warteschlange</CardTitle>
        <CardDescription>
          {g.queue_length} Titel · {fmt(total)}
          {g.queue_length > g.queue.length && ` · zeigt ${g.queue.length}`}
        </CardDescription>
        <CardAction>
          <Button variant="ghost" size="sm" disabled={g.queue_length === 0} onClick={() => act(g.id, "clear")}>
            <Trash2Icon /> Leeren
          </Button>
        </CardAction>
      </CardHeader>
      <CardContent>
        {items.length === 0 ? (
          <div className="rounded-lg border border-dashed p-6 text-center text-sm text-muted-foreground">Die Warteschlange ist leer.</div>
        ) : (
          <DndContext sensors={sensors} collisionDetection={closestCenter} onDragStart={() => (dragging.current = true)} onDragCancel={() => (dragging.current = false)} onDragEnd={onDragEnd}>
            <SortableContext items={ids} strategy={verticalListSortingStrategy}>
              <div className="flex flex-col gap-1.5">
                {items.map((t, i) => (
                  <QueueRow key={ids[i]} id={ids[i]} t={t} i={i} onRemove={() => act(g.id, "remove", { index: i })} />
                ))}
              </div>
            </SortableContext>
          </DndContext>
        )}
      </CardContent>
    </Card>
  )
}

function History({ g }: { g: Guild }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <HistoryIcon className="size-4" /> Zuletzt gespielt
        </CardTitle>
      </CardHeader>
      <CardContent>
        {g.history.length === 0 ? (
          <div className="text-sm text-muted-foreground">Noch nichts gespielt.</div>
        ) : (
          <div className="flex flex-col gap-1">
            {g.history.map((t, i) => (
              <div key={i + t.url} className="group flex items-center gap-2 rounded-lg p-1 hover:bg-muted/60">
                <Cover t={t} className="w-14" />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm">{t.title}</div>
                  <div className="truncate text-xs text-muted-foreground">
                    {fmt(t.duration)} · {t.requester}
                  </div>
                </div>
                <Tooltip>
                  <TooltipTrigger render={<Button variant="ghost" size="icon-sm" aria-label="Nochmal spielen" disabled={!g.voice_channel} onClick={() => act(g.id, "replay", { index: i })} />}>
                    <PlayIcon />
                  </TooltipTrigger>
                  <TooltipContent>{g.voice_channel ? "Nochmal spielen" : "Bot ist in keinem Sprachkanal"}</TooltipContent>
                </Tooltip>
              </div>
            ))}
          </div>
        )}
      </CardContent>
    </Card>
  )
}

export function Player({ g }: { g: Guild }) {
  return (
    <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,24rem)]">
      <div className="flex min-w-0 flex-col gap-4">
        <NowPlaying g={g} />
        <AddMusic g={g} />
        <Queue g={g} />
      </div>
      <div className="flex min-w-0 flex-col gap-4">
        <History g={g} />
      </div>
    </div>
  )
}
