import { Fragment, useEffect, useMemo, useState } from "react"
import { toast } from "sonner"
import {
  ChevronDownIcon,
  ChevronRightIcon,
  ClockIcon,
  DownloadIcon,
  HeadphonesIcon,
  Loader2Icon,
  MusicIcon,
  RadioTowerIcon,
  RefreshCwIcon,
  Trash2Icon,
  TrendingUpIcon,
  UsersIcon,
} from "lucide-react"

import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar"
import { Button } from "@/components/ui/button"
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Skeleton } from "@/components/ui/skeleton"
import { BarChart, MeterRow } from "@/components/dashboard/charts"
import { api, dur, hours, type Guild, type Stats, type StatsUser } from "@/lib/api"
import { cn } from "cn"

const RANGES = [
  { value: "7", label: "Letzte 7 Tage" },
  { value: "30", label: "Letzte 30 Tage" },
  { value: "90", label: "Letzte 90 Tage" },
  { value: "365", label: "Letztes Jahr" },
  { value: "0", label: "Gesamter Zeitraum" },
]
const WEEKDAYS = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"]

/** Achseneinheit passend zur Größenordnung: unter 2 h in Minuten, sonst Stunden. */
function timeAxis(values: number[]): { format: (v: number) => string; unit: string; label: string } {
  const max = Math.max(0, ...values)
  if (max < 7200) return { format: (v) => Math.round(v / 60).toLocaleString("de-DE"), unit: "min", label: "Musik (min)" }
  return { format: (v) => hours(v), unit: "h", label: "Musik (h)" }
}

function Kpi({ icon: Icon, label, value, hint }: { icon: React.ElementType; label: string; value: string; hint?: string }) {
  return (
    <Card size="sm" className="gap-1">
      <CardHeader className="gap-0">
        <CardDescription className="flex items-center gap-1.5">
          <Icon className="size-3.5" /> {label}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <div className="text-2xl font-semibold tracking-tight tabular-nums">{value}</div>
        {hint && <div className="mt-0.5 text-xs text-muted-foreground">{hint}</div>}
      </CardContent>
    </Card>
  )
}

function UserAvatar({ u, className }: { u: { name: string; avatar: string | null }; className?: string }) {
  return (
    <Avatar className={cn("size-7", className)}>
      {u.avatar && <AvatarImage src={u.avatar} alt="" />}
      <AvatarFallback className="text-xs">{u.name.slice(0, 2).toUpperCase()}</AvatarFallback>
    </Avatar>
  )
}

function csvExport(s: Stats, label: string) {
  const esc = (v: string | number) => `"${String(v).replace(/"/g, '""')}"`
  const rows = [["Nutzer", "Discord-ID", "Kanal", "Anwesend (h)", "Zugehört (h)", "Songs gewünscht", "Aktive Tage"]]
  for (const u of s.users) {
    rows.push([u.name, u.id, "Gesamt", (u.present / 3600).toFixed(2), (u.listen / 3600).toFixed(2), String(u.requested), String(u.active_days)])
    for (const c of u.channels) rows.push([u.name, u.id, c.name, (c.present / 3600).toFixed(2), (c.listen / 3600).toFixed(2), "", ""])
  }
  const blob = new Blob(["\ufeff" + rows.map((r) => r.map(esc).join(";")).join("\n")], { type: "text/csv;charset=utf-8" })
  const a = document.createElement("a")
  a.href = URL.createObjectURL(blob)
  a.download = `musicbot-statistik-${label}-${new Date().toISOString().slice(0, 10)}.csv`
  a.click()
  URL.revokeObjectURL(a.href)
}

function UsersTable({ users }: { users: StatsUser[] }) {
  const [open, setOpen] = useState<string | null>(null)
  const maxPresent = Math.max(1, ...users.map((u) => u.present))
  if (users.length === 0) return <div className="rounded-lg border border-dashed p-6 text-center text-sm text-muted-foreground">Noch niemand war mit dem Bot im Sprachkanal.</div>
  return (
    <div className="-mx-2 overflow-x-auto px-2">
      <table className="w-full min-w-[36rem] text-sm">
        <thead className="text-left text-xs text-muted-foreground">
          <tr className="border-b">
            <th className="py-2 pr-2 font-medium">Nutzer</th>
            <th className="w-[30%] py-2 pr-2 font-medium">Mit dem Bot im Kanal</th>
            <th className="py-2 pr-2 text-right font-medium">Zugehört</th>
            <th className="py-2 pr-2 text-right font-medium">Songs</th>
            <th className="hidden py-2 text-right font-medium md:table-cell">Tage</th>
          </tr>
        </thead>
        <tbody>
          {users.map((u, i) => (
            <Fragment key={u.id}>
              <tr className={cn("cursor-pointer border-b last:border-0 hover:bg-muted/50", open === u.id && "bg-muted/40")} onClick={() => setOpen(open === u.id ? null : u.id)}>
                <td className="py-2 pr-2">
                  <div className="flex items-center gap-2">
                    {open === u.id ? <ChevronDownIcon className="size-3.5 shrink-0 text-muted-foreground" /> : <ChevronRightIcon className="size-3.5 shrink-0 text-muted-foreground" />}
                    <span className="w-5 text-right text-xs text-muted-foreground tabular-nums">{i + 1}</span>
                    <UserAvatar u={u} />
                    <span className="truncate font-medium">{u.name || u.id}</span>
                  </div>
                </td>
                <td className="py-2 pr-2">
                  <div className="flex items-center gap-2">
                    <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                      <div className="h-full rounded-full bg-[var(--series-1)]" style={{ width: `${Math.max(1, (u.present / maxPresent) * 100)}%` }} />
                    </div>
                    <span className="w-24 shrink-0 text-right tabular-nums">{dur(u.present)}</span>
                  </div>
                </td>
                <td className="py-2 pr-2 text-right tabular-nums">{dur(u.listen)}</td>
                <td className="py-2 pr-2 text-right tabular-nums">{u.requested}</td>
                <td className="hidden py-2 text-right tabular-nums md:table-cell">{u.active_days}</td>
              </tr>
              {open === u.id && (
                <tr className="border-b bg-muted/20">
                  <td colSpan={5} className="px-3 py-3">
                    <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_14rem]">
                      <div className="flex flex-col gap-2.5">
                        <div className="text-xs font-medium text-muted-foreground">Zeit pro Sprachkanal</div>
                        {u.channels.map((c) => (
                          <MeterRow key={c.id} label={c.name || c.id} value={c.present} max={u.present} text={dur(c.present)} sub={`davon ${dur(c.listen)} Musik`} />
                        ))}
                      </div>
                      <div className="flex flex-col gap-1 text-xs text-muted-foreground">
                        <div>
                          Gewünschte Musik: <span className="text-foreground tabular-nums">{dur(u.requested_secs)}</span>
                        </div>
                        <div>
                          Anteil an der Gesamtzeit: <span className="text-foreground tabular-nums">{Math.round((u.present / Math.max(1, users.reduce((a, x) => a + x.present, 0))) * 100)} %</span>
                        </div>
                        <div className="font-mono">ID {u.id}</div>
                      </div>
                    </div>
                  </td>
                </tr>
              )}
            </Fragment>
          ))}
        </tbody>
      </table>
    </div>
  )
}

export function StatsPage({ guilds, current }: { guilds: Guild[]; current?: string }) {
  const [guild, setGuild] = useState<string>(current ?? "all")
  const [range, setRange] = useState("30")
  const [data, setData] = useState<Stats | null>(null)
  const [loading, setLoading] = useState(false)

  const load = async () => {
    setLoading(true)
    try {
      const g = guild === "all" ? "" : guild
      setData(await api<Stats>(`/api/stats?guild=${g}&days=${range}`))
    } catch (e) {
      toast.error((e as Error).message)
    } finally {
      setLoading(false)
    }
  }
  useEffect(() => {
    load()
    const t = setInterval(() => !document.hidden && load(), 30000)
    return () => clearInterval(t)
  }, [guild, range]) // eslint-disable-line react-hooks/exhaustive-deps

  const guildItems = useMemo(() => {
    const known = new Map<string, string>()
    guilds.forEach((g) => known.set(g.id, g.name))
    data?.guilds.forEach((g) => !known.has(g.id) && known.set(g.id, g.name || g.id))
    return [{ value: "all", label: "Alle Server" }, ...[...known].map(([value, label]) => ({ value, label }))]
  }, [guilds, data])

  const daily = data?.daily ?? []
  const many = daily.length > 45
  const bars = daily.map((d) => {
    const dt = new Date(d.date + "T12:00:00")
    return {
      label: many ? dt.toLocaleDateString("de-DE", { month: "short" }) : dt.toLocaleDateString("de-DE", { day: "numeric", month: "numeric" }),
      full: dt.toLocaleDateString("de-DE", { weekday: "short", day: "numeric", month: "long", year: "numeric" }),
      value: d.playing,
      extra: d.songs ? `${d.songs} Songs · bis zu ${d.peak} Zuhörer` : undefined,
    }
  })
  const labelEvery = Math.max(1, Math.ceil(bars.length / (many ? 12 : 10)))
  const t = data?.totals
  const rangeLabel = RANGES.find((r) => r.value === range)?.label ?? ""
  const maxCh = Math.max(1, ...(data?.channels ?? []).map((c) => c.connected))

  async function reset() {
    const which = guild === "all" ? "aller Server" : `von „${guildItems.find((g) => g.value === guild)?.label}“`
    if (!confirm(`Statistik ${which} wirklich löschen? Das kann nicht rückgängig gemacht werden.`)) return
    await api("/api/stats/reset", { body: { guild: guild === "all" ? null : guild } }).catch((e) => toast.error(e.message))
    load()
  }

  return (
    <div className="flex flex-col gap-4">
      {/* Filter in einer Zeile über allen Diagrammen */}
      <div className="flex flex-wrap items-center gap-2">
        <Select value={guild} onValueChange={(v) => setGuild(v as string)} items={guildItems}>
          <SelectTrigger className="w-full sm:w-56">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {guildItems.map((g) => (
              <SelectItem key={g.value} value={g.value}>
                {g.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <div className="flex flex-wrap gap-1 rounded-lg bg-muted p-1">
          {RANGES.map((r) => (
            <button
              key={r.value}
              type="button"
              onClick={() => setRange(r.value)}
              className={cn("rounded-md px-2.5 py-1 text-xs font-medium transition-colors", range === r.value ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground")}
            >
              {r.value === "0" ? "Alles" : r.value === "365" ? "1 Jahr" : `${r.value} Tage`}
            </button>
          ))}
        </div>
        <div className="ml-auto flex gap-1">
          <Button variant="outline" size="sm" disabled={!data || data.users.length === 0} onClick={() => data && csvExport(data, guild === "all" ? "alle" : guild)}>
            <DownloadIcon /> CSV
          </Button>
          <Button variant="ghost" size="icon-sm" aria-label="Aktualisieren" onClick={load}>
            {loading ? <Loader2Icon className="animate-spin" /> : <RefreshCwIcon />}
          </Button>
        </div>
      </div>

      {!data ? (
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-6">
          {Array.from({ length: 6 }).map((_, i) => (
            <Skeleton key={i} className="h-24" />
          ))}
        </div>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-3 md:grid-cols-3 2xl:grid-cols-6">
            <Kpi icon={MusicIcon} label="Musik gespielt" value={dur(t!.playing)} hint={rangeLabel} />
            <Kpi icon={RadioTowerIcon} label="Bot im Sprachkanal" value={dur(t!.connected)} hint={t!.connected ? `${Math.round((t!.playing / t!.connected) * 100)} % davon mit Musik` : undefined} />
            <Kpi icon={HeadphonesIcon} label="Hörer-Stunden" value={hours(t!.listener) + " h"} hint="Summe über alle Zuhörer" />
            <Kpi icon={TrendingUpIcon} label="Songs gestartet" value={t!.songs.toLocaleString("de-DE")} hint={`${t!.unique_tracks} verschiedene`} />
            <Kpi icon={UsersIcon} label="Nutzer" value={String(t!.users)} hint={`max. ${t!.peak} gleichzeitig`} />
            <Kpi icon={ClockIcon} label="Ø Musik pro Tag" value={dur(daily.length ? t!.playing / daily.length : 0)} hint={`über ${daily.length} Tage`} />
          </div>

          <div className="grid gap-4 xl:grid-cols-3">
            <Card className="xl:col-span-2">
              <CardHeader>
                <CardTitle>Musik pro Tag</CardTitle>
                <CardDescription>Wie lange der Bot pro Tag Musik gespielt hat</CardDescription>
              </CardHeader>
              <CardContent>
                {(() => {
                  const ax = timeAxis(bars.map((b) => b.value))
                  return <BarChart data={bars} format={ax.format} unit={ax.unit} labelEvery={labelEvery} height={200} valueLabel={ax.label} />
                })()}
              </CardContent>
            </Card>
            <Card>
              <CardHeader>
                <CardTitle>Sprachkanäle</CardTitle>
                <CardDescription>Zeit, die der Bot verbunden war</CardDescription>
              </CardHeader>
              <CardContent className="flex flex-col gap-3">
                {data.channels.length === 0 && <div className="text-sm text-muted-foreground">Noch keine Daten.</div>}
                {data.channels.slice(0, 8).map((c) => (
                  <MeterRow
                    key={c.id}
                    label={
                      <span>
                        {c.name || c.id}
                        {guild === "all" && <span className="ml-1.5 text-xs text-muted-foreground">{c.guild}</span>}
                      </span>
                    }
                    value={c.connected}
                    max={maxCh}
                    text={dur(c.connected)}
                    sub={`${dur(c.playing)} Musik`}
                  />
                ))}
              </CardContent>
            </Card>
          </div>

          <Card>
            <CardHeader>
              <CardTitle>Wer war wie lange dabei?</CardTitle>
              <CardDescription>Zeit mit dem Bot im selben Sprachkanal ({rangeLabel.toLowerCase()}). Zeile anklicken für die Aufteilung nach Kanal.</CardDescription>
              <CardAction>
                <span className="text-xs text-muted-foreground">{data.users.length} Nutzer</span>
              </CardAction>
            </CardHeader>
            <CardContent>
              <UsersTable users={data.users} />
            </CardContent>
          </Card>

          <div className="grid gap-4 lg:grid-cols-2 2xl:grid-cols-3">
            <Card className="2xl:col-span-1 lg:col-span-2">
              <CardHeader>
                <CardTitle>Meistgespielt</CardTitle>
                <CardDescription>{rangeLabel}</CardDescription>
              </CardHeader>
              <CardContent className="flex flex-col gap-1">
                {data.tracks.length === 0 && <div className="text-sm text-muted-foreground">Noch keine Songs.</div>}
                {data.tracks.slice(0, 10).map((tr, i) => (
                  <a key={tr.url} href={tr.url} target="_blank" rel="noreferrer" className="flex items-center gap-3 rounded-lg p-1.5 hover:bg-muted/60">
                    <span className="w-5 text-right text-xs text-muted-foreground tabular-nums">{i + 1}</span>
                    {tr.youtube_id ? (
                      <img src={`https://i.ytimg.com/vi/${tr.youtube_id}/default.jpg`} alt="" className="aspect-video w-14 shrink-0 rounded object-cover" />
                    ) : (
                      <div className="flex aspect-video w-14 shrink-0 items-center justify-center rounded bg-muted">
                        <MusicIcon className="size-4 text-muted-foreground" />
                      </div>
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sm font-medium">{tr.title}</div>
                      <div className="truncate text-xs text-muted-foreground">{tr.author ?? ""}</div>
                    </div>
                    <div className="shrink-0 text-right text-xs tabular-nums">
                      <div className="font-medium">{tr.plays}×</div>
                      <div className="text-muted-foreground">{dur(tr.secs)}</div>
                    </div>
                  </a>
                ))}
              </CardContent>
            </Card>
            <Card>
              <CardHeader>
                <CardTitle>Tageszeit</CardTitle>
                <CardDescription>Musik nach Uhrzeit (gesamter Zeitraum)</CardDescription>
              </CardHeader>
              <CardContent>
                <BarChart
                  data={data.hours.map((v, h) => ({ label: String(h), full: `${h}:00–${h}:59 Uhr`, value: v }))}
                  {...(() => {
                    const ax = timeAxis(data.hours)
                    return { format: ax.format, unit: ax.unit, valueLabel: ax.label }
                  })()}
                  labelEvery={3}
                  height={150}
                />
              </CardContent>
            </Card>
            <Card>
              <CardHeader>
                <CardTitle>Wochentage</CardTitle>
                <CardDescription>Musik nach Wochentag (gesamter Zeitraum)</CardDescription>
              </CardHeader>
              <CardContent>
                <BarChart
                  data={data.weekdays.map((v, i) => ({ label: WEEKDAYS[i], value: v }))}
                  {...(() => {
                    const ax = timeAxis(data.weekdays)
                    return { format: ax.format, unit: ax.unit, valueLabel: ax.label }
                  })()}
                  height={150}
                />
              </CardContent>
            </Card>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
            <span>
              Erfasst seit {data.since ? new Date(data.since * 1000).toLocaleDateString("de-DE", { day: "numeric", month: "long", year: "numeric" }) : "–"} · gezählt alle 10 Sekunden, solange der Bot in einem Sprachkanal ist
            </span>
            <Button variant="ghost" size="xs" className="text-muted-foreground" onClick={reset}>
              <Trash2Icon /> Statistik zurücksetzen
            </Button>
          </div>
        </>
      )}
    </div>
  )
}
