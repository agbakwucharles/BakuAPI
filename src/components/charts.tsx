import { Bar, BarChart, CartesianGrid, Cell, Line, LineChart, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { clock, duration } from "@/lib/format";
import type { Check, RunResult } from "@/lib/types";

const axis = { tick: { fill: "var(--faint)", fontSize: 11 }, tickLine: false, axisLine: false } as const;
const Box = ({ title, value, note }: { title: string; value: string; note?: string | null }) => (
  <div className="max-w-72 rounded border border-border bg-raised px-2 py-1.5 text-xs shadow-lg">
    <div className="truncate text-muted">{title}</div>
    <div className="font-medium tabular-nums">{value}</div>
    {note && <div className="text-bad">{note}</div>}
  </div>
);
const MAX = 400;

/** Response time of each request in the order of the run. The table below has the same values. */
export function RunChart({ results }: { results: RunResult[] }) {
  const rows = results.slice(0, MAX).map((r) => ({ n: r.index + 1, ms: r.ms, r }));
  return (
    <figure aria-label="Response time of each request">
      <figcaption className="mb-1 flex gap-4 text-xs text-muted">
        <span className="flex-1">Response time of each request{results.length > MAX && ` (first ${MAX})`}</span>
        <span className="flex items-center gap-1.5">
          <span className="size-2 rounded-[2px] bg-series-1" aria-hidden />
          Passed
        </span>
        <span className="flex items-center gap-1.5">
          <span className="size-2 rounded-[2px] bg-bad" aria-hidden />
          Failed
        </span>
      </figcaption>
      <div className="h-36">
        <ResponsiveContainer width="100%" height="100%">
          <BarChart data={rows} margin={{ top: 4, right: 4, bottom: 0, left: 0 }} barCategoryGap={rows.length > 120 ? 0 : 2}>
            <CartesianGrid vertical={false} stroke="var(--border)" />
            <XAxis dataKey="n" {...axis} minTickGap={24} />
            <YAxis {...axis} width={58} tickFormatter={duration} />
            <Tooltip cursor={{ fill: "var(--raised)" }} isAnimationActive={false} content={({ payload }) => { const r = (payload[0]?.payload as { r: RunResult } | undefined)?.r; return r ? <Box title={r.name} value={duration(r.ms)} note={r.passed ? null : (r.error ?? `Status ${r.status ?? ""}`)} /> : null; }} />
            <Bar dataKey="ms" maxBarSize={24} radius={[3, 3, 0, 0]} isAnimationActive={false}>
              {rows.map((r) => (
                <Cell key={r.n} fill={r.r.passed ? "var(--series-1)" : "var(--bad)"} />
              ))}
            </Bar>
          </BarChart>
        </ResponsiveContainer>
      </div>
    </figure>
  );
}

/** Response time over time. Failed checks have no point and are marked with a line. */
export function MonitorChart({ checks }: { checks: Check[] }) {
  const rows = [...checks].reverse().map((c) => ({ ...c, ms: c.ok ? c.ms : null }));
  return (
    <figure aria-label="Response time of the checks">
      <div className="h-32">
        <ResponsiveContainer width="100%" height="100%">
          <LineChart data={rows} margin={{ top: 4, right: 8, bottom: 0, left: 0 }}>
            <CartesianGrid vertical={false} stroke="var(--border)" />
            <XAxis dataKey="at" type="number" domain={["dataMin", "dataMax"]} {...axis} tickFormatter={clock} minTickGap={60} />
            <YAxis {...axis} width={58} tickFormatter={duration} />
            {rows.filter((r) => !r.ok).map((r) => (
              <ReferenceLine key={r.at} x={r.at} stroke="var(--bad)" strokeWidth={2} strokeOpacity={0.6} />
            ))}
            <Tooltip cursor={{ stroke: "var(--strong)" }} isAnimationActive={false} content={({ payload, active }) => { const c = payload[0]?.payload as Check | undefined; return active && c ? <Box title={new Date(c.at).toLocaleString()} value={c.ms === null ? "Failed" : duration(c.ms)} note={c.error} /> : null; }} />
            <Line dataKey="ms" stroke="var(--series-1)" strokeWidth={2} dot={rows.length < 40 ? { r: 2.5, fill: "var(--series-1)", strokeWidth: 0 } : false} activeDot={{ r: 4, stroke: "var(--surface)", strokeWidth: 2 }} isAnimationActive={false} />
          </LineChart>
        </ResponsiveContainer>
      </div>
    </figure>
  );
}
