import { useState } from "react"
import { BarChart3Icon, TableIcon } from "lucide-react"

import { Button } from "@/components/ui/button"
import { cn } from "cn"

export type Bar = { label: string; value: number; /** ausführlicher Name im Tooltip/der Tabelle */ full?: string; extra?: string }

/** Runde Achsen-Obergrenze (1, 2, 2.5, 5 × 10^n) */
function niceMax(v: number): number {
  if (v <= 0) return 1
  const p = Math.pow(10, Math.floor(Math.log10(v)))
  for (const m of [1, 2, 2.5, 5, 10]) if (v <= m * p) return m * p
  return 10 * p
}

/**
 * Einreihiges Balkendiagramm (eine Farbe = eine Serie, daher keine Legende). Hover zeigt den Wert,
 * der Umschalter oben rechts zeigt dieselben Daten als Tabelle.
 */
export function BarChart({
  data,
  format,
  unit,
  height = 180,
  labelEvery = 1,
  className,
  valueLabel = "Wert",
}: {
  data: Bar[]
  format: (v: number) => string
  unit?: string
  height?: number
  labelEvery?: number
  className?: string
  valueLabel?: string
}) {
  const [hover, setHover] = useState<number | null>(null)
  const [table, setTable] = useState(false)
  const max = niceMax(Math.max(0, ...data.map((d) => d.value)))
  const ticks = [max, max / 2, 0]
  const empty = data.every((d) => d.value === 0)

  return (
    <div className={cn("relative flex flex-col gap-2", className)}>
      <div className="absolute -top-11 right-0">
        <Button variant="ghost" size="icon-sm" aria-label={table ? "Als Diagramm" : "Als Tabelle"} title={table ? "Als Diagramm" : "Als Tabelle"} onClick={() => setTable(!table)}>
          {table ? <BarChart3Icon /> : <TableIcon />}
        </Button>
      </div>
      {table ? (
        <div className="max-h-72 overflow-auto rounded-md border">
          <table className="w-full text-sm">
            <thead className="sticky top-0 bg-muted text-left text-xs text-muted-foreground">
              <tr>
                <th className="px-3 py-1.5 font-medium">Bezeichnung</th>
                <th className="px-3 py-1.5 text-right font-medium">{valueLabel}</th>
              </tr>
            </thead>
            <tbody>
              {data.map((d, i) => (
                <tr key={i} className="border-t">
                  <td className="px-3 py-1">{d.full ?? d.label}</td>
                  <td className="px-3 py-1 text-right tabular-nums">
                    {format(d.value)}
                    {unit ? ` ${unit}` : ""}
                    {d.extra ? <span className="ml-2 text-muted-foreground">{d.extra}</span> : null}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="flex gap-2">
          {/* Y-Achse */}
          <div className="flex flex-col justify-between text-right text-[11px] text-muted-foreground tabular-nums" style={{ height }}>
            {ticks.map((t, i) => (
              <span key={i} className="-translate-y-1/2 leading-none first:translate-y-0 last:translate-y-0">
                {format(t)}
              </span>
            ))}
          </div>
          <div className="relative min-w-0 flex-1">
            {/* Raster */}
            <div className="pointer-events-none absolute inset-x-0 top-0 flex flex-col justify-between" style={{ height }}>
              {ticks.map((_, i) => (
                <div key={i} className={cn("border-t", i === ticks.length - 1 ? "border-border" : "border-dashed border-border/60")} />
              ))}
            </div>
            {empty && (
              <div className="absolute inset-x-0 top-0 flex items-center justify-center text-sm text-muted-foreground" style={{ height }}>
                Noch keine Daten im Zeitraum
              </div>
            )}
            {/* Balken – 2px Abstand, 4px runde Enden oben */}
            <div className="relative flex items-end gap-[2px]" style={{ height }} onMouseLeave={() => setHover(null)}>
              {data.map((d, i) => (
                <div
                  key={i}
                  className="group relative flex h-full min-w-0 flex-1 cursor-default items-end"
                  onMouseEnter={() => setHover(i)}
                  onTouchStart={() => setHover(i)}
                >
                  <div
                    className={cn("w-full rounded-t-[4px] bg-[var(--series-1)] transition-opacity", hover !== null && hover !== i && "opacity-45")}
                    style={{ height: `${(d.value / max) * 100}%`, minHeight: d.value > 0 ? 2 : 0 }}
                  />
                  {hover === i && (
                    <div
                      className={cn(
                        "pointer-events-none absolute z-10 w-max max-w-52 rounded-md border bg-popover px-2.5 py-1.5 text-xs text-popover-foreground shadow-md",
                        i < data.length / 3 ? "left-0" : i > (data.length * 2) / 3 ? "right-0" : "left-1/2 -translate-x-1/2",
                      )}
                      style={{ bottom: `calc(${(d.value / max) * 100}% + 6px)` }}
                    >
                      <div className="text-muted-foreground">{d.full ?? d.label}</div>
                      <div className="font-medium tabular-nums">
                        {format(d.value)}
                        {unit ? ` ${unit}` : ""}
                      </div>
                      {d.extra && <div className="text-muted-foreground">{d.extra}</div>}
                    </div>
                  )}
                </div>
              ))}
            </div>
            {/* X-Achse */}
            <div className="mt-1 flex gap-[2px] text-[11px] text-muted-foreground">
              {data.map((d, i) => (
                <div key={i} className="min-w-0 flex-1 overflow-visible text-center whitespace-nowrap">
                  {i % labelEvery === 0 ? d.label : ""}
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  )
}

/** Horizontaler Anteilsbalken (z.B. Zeit pro Kanal) – Wert als Text daneben, nicht nur Farbe. */
export function MeterRow({ label, value, max, text, sub }: { label: React.ReactNode; value: number; max: number; text: string; sub?: string }) {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-baseline justify-between gap-3 text-sm">
        <span className="min-w-0 truncate">{label}</span>
        <span className="shrink-0 tabular-nums">
          {text}
          {sub && <span className="ml-1.5 text-xs text-muted-foreground">{sub}</span>}
        </span>
      </div>
      <div className="h-1.5 overflow-hidden rounded-full bg-muted">
        <div className="h-full rounded-full bg-[var(--series-1)]" style={{ width: `${max > 0 ? Math.max(1, (value / max) * 100) : 0}%` }} />
      </div>
    </div>
  )
}
