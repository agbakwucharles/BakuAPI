import { ArrowDown, ArrowUp, CircleCheck, CircleX, FileUp, Play, ShieldAlert, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { call } from "@/lib/api";
import { duration, plural, statusTone, when } from "@/lib/format";
import { toRequest } from "@/lib/model";
import type { AppError, Plan, Report, RunResult, Target } from "@/lib/types";
import { cn } from "@/lib/utils";
import { attempt, confirm, decideScripts, isDirty, itemLabel, startRun, stop, toast, useApp, type ViewTab } from "@/store";
import { RunChart } from "./charts";
import { Empty, ErrorBox, Note, Rows, TabHeader } from "./common";
import { Tests } from "./Response";
import { kindTone } from "./Sidebar";
import { Badge, Button, Checkbox, Field, NumberInput, Select } from "./ui";

export function RunnerTab({ tab }: { tab: ViewTab }) {
  const w = useApp((s) => s.workspace);
  const live = useApp((s) => s.live[tab.id]);
  const environment = useApp((s) => s.environment);
  const unsaved = useApp((s) => s.tabs.some((t) => t.type === "request" && isDirty(t)));
  const [env, setEnv] = useState(environment);
  const [targets, setTargets] = useState<Target[] | null>(null);
  const [order, setOrder] = useState<string[]>([]);
  const [off, setOff] = useState<string[]>([]);
  const [data, setData] = useState<{ name: string; rows: Record<string, string>[] } | null>(null);
  const [plan, setPlan] = useState({ iterations: 1, parallel: 1, delay_ms: 0, per_second: 0, stop_on_failure: false });
  const id = w?.id;
  const nodes = w?.nodes;
  useEffect(() => {
    let on = true;
    void attempt(() => call<Target[]>("run_preview", { workspace: id, root: tab.item, environment: env })).then((l) => {
      if (!on || !l) return;
      setTargets(l);
      // An order the user chose stays, new requests go to the end.
      setOrder((o) => [...o.filter((x) => l.some((t) => t.id === x)), ...l.map((t) => t.id).filter((x) => !o.includes(x))]);
    });
    return () => {
      on = false;
    };
  }, [id, tab.item, env, nodes]);
  if (!w) return null;
  const list = order.flatMap((i) => targets?.find((t) => t.id === i) ?? []);
  const chosen = list.filter((t) => t.runnable && !off.includes(t.id));
  const e = w.environments.find((x) => x.item.id === env)?.item;
  const rounds = Math.max(plan.iterations, data?.rows.length ?? 0);
  const total = chosen.length * rounds;
  const move = (i: number, by: number) => {
    const o = list.map((t) => t.id);
    [o[i], o[i + by]] = [o[i + by]!, o[i]!];
    setOrder(o);
  };
  const run = () =>
    attempt(async () => {
      if (e?.kind === "production" && !(await confirm("Run against production?", `${plural(total, "request")} will be sent with "${e.name}", which is marked as production.`, "Run"))) return;
      let skip = false;
      // Every script of the run is shown before the first request is sent.
      for (const t of chosen) {
        const n = w.nodes.find((n) => n.item.id === t.id);
        if (n?.item.node !== "request") continue;
        const choice = await decideScripts({ workspace: w.id, request: toRequest(n.item), parent: n.parent, environment: env });
        if (!choice) return;
        if (choice === "skip") {
          skip = true;
          break;
        }
      }
      const p: Plan = { ...plan, requests: chosen.map((t) => t.id), data: data?.rows ?? [], skip_scripts: skip };
      await startRun(tab.id, tab.item, env, p);
    });
  if (live?.busy) return <Progress tab={tab} />;
  const number = (label: string, key: "iterations" | "parallel" | "delay_ms" | "per_second", min: number, max: number, hint?: string) => (
    <Field label={label} hint={hint}>
      <NumberInput aria-label={label} value={plan[key]} min={min} max={max} onCommit={(v) => setPlan({ ...plan, [key]: v })} />
    </Field>
  );
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Play />} title={`Run ${itemLabel(w, tab.item)}`}>
        <Button variant="primary" disabled={!total} onClick={() => void run()}>
          <Play />
          Run {plural(total, "request")}
        </Button>
      </TabHeader>
      <div className="flex min-h-0 flex-1">
        <div className="flex w-72 shrink-0 flex-col gap-3 overflow-auto border-r p-3">
          <Field label="Environment">
            <Select label="Environment" value={env ?? ""} onChange={(v) => setEnv(v || null)} options={[{ value: "", label: "None" }, ...w.environments.map((x) => ({ value: x.item.id, label: x.item.name }))]} />
          </Field>
          {e && e.kind !== "custom" && (
            <Badge tone={kindTone(e.kind)} className="self-start">
              {e.kind === "production" && <ShieldAlert />}
              {e.kind}
            </Badge>
          )}
          {number("Iterations", "iterations", 1, 10_000)}
          <Field label="Data file" hint="CSV with a header line or a JSON array. One iteration per row, columns are variables.">
            {data ? (
              <span className="flex h-7 items-center gap-1 rounded border border-border bg-background pl-2 text-xs">
                <span className="min-w-0 flex-1 truncate">
                  {data.name}, {plural(data.rows.length, "row")}
                </span>
                <Button variant="ghost" size="sm" className="px-1" aria-label="Remove data file" onClick={() => setData(null)}>
                  <X />
                </Button>
              </span>
            ) : (
              <Button className="self-start" onClick={() => void attempt(() => call<typeof data>("data_file")).then((d) => d && setData(d))}>
                <FileUp />
                Choose
              </Button>
            )}
          </Field>
          {number("Requests at the same time", "parallel", 1, 50, plan.parallel > 1 ? "Requests no longer wait for each other, so variables from earlier ones may be missing." : "One after the other")}
          {number("Pause between requests (ms)", "delay_ms", 0, 600_000)}
          {number("Highest number per second", "per_second", 0, 10_000, "0 for no limit")}
          <Checkbox checked={plan.stop_on_failure} onCheckedChange={(c) => setPlan({ ...plan, stop_on_failure: c === true })}>
            Stop after the first failure
          </Checkbox>
        </div>
        <div className="flex min-w-0 flex-1 flex-col">
          {unsaved && (
            <div className="border-b p-2">
              <Note>Runs use the saved requests. Some open tabs have changes that are not saved.</Note>
            </div>
          )}
          <div className="min-h-0 flex-1 overflow-auto">
            <p className="border-b px-3 py-1.5 text-xs text-muted">This will be sent{e ? ` with "${e.name}"` : ""}. Nothing has been sent yet.</p>
            {list.map((t, i) => (
              <div key={t.id} className={cn("group flex items-center gap-2 border-b border-border/70 px-3 py-1.5", (!t.runnable || off.includes(t.id)) && "opacity-55")}>
                <Checkbox checked={t.runnable && !off.includes(t.id)} disabled={!t.runnable} onCheckedChange={(c) => setOff(c === true ? off.filter((x) => x !== t.id) : [...off, t.id])} aria-label={`Run ${t.label}`} />
                <span className="w-14 shrink-0 font-mono text-[11px] font-semibold text-muted">{t.method}</span>
                <span className="min-w-0 flex-1">
                  <span className="block truncate">{t.label}</span>
                  <span className="block truncate font-mono text-xs text-faint">{t.url}</span>
                  {!t.runnable ? <span className="text-xs text-faint">Connections are not part of runs</span> : t.problem && <span className="block truncate text-xs text-warn">{t.problem}</span>}
                </span>
                <span className="flex opacity-0 group-focus-within:opacity-100 group-hover:opacity-100">
                  <Button variant="ghost" size="sm" className="px-1" disabled={i === 0} aria-label={`Move ${t.label} up`} onClick={() => move(i, -1)}>
                    <ArrowUp />
                  </Button>
                  <Button variant="ghost" size="sm" className="px-1" disabled={i === list.length - 1} aria-label={`Move ${t.label} down`} onClick={() => move(i, 1)}>
                    <ArrowDown />
                  </Button>
                </span>
              </div>
            ))}
            {targets?.length === 0 && <Empty title="There are no requests here" />}
          </div>
        </div>
      </div>
    </div>
  );
}
function Progress({ tab }: { tab: ViewTab }) {
  const live = useApp((s) => s.live[tab.id]);
  const results = live?.results ?? [];
  const planned = live?.planned ?? 0;
  const failed = results.filter((r) => !r.passed).length;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Play />} title="Running…">
        <span className="text-muted tabular-nums">
          {results.length} of {planned}
          {failed > 0 && <span className="text-bad"> · {failed} failed</span>}
        </span>
        <Button onClick={() => stop(tab.id)}>Cancel</Button>
      </TabHeader>
      <div role="progressbar" aria-label="Progress" aria-valuenow={results.length} aria-valuemax={planned} className="h-1 shrink-0 bg-raised">
        <div className="h-full bg-accent-solid" style={{ width: `${(results.length / Math.max(planned, 1)) * 100}%` }} />
      </div>
      <ResultRows results={results} stick />
    </div>
  );
}
function ResultRows({ results, stick, selected, onSelect }: { results: RunResult[]; stick?: boolean; selected?: number | null; onSelect?: (i: number) => void }) {
  return (
    <Rows
      label="Results"
      items={results}
      height={30}
      stick={stick}
      render={(r) => (
        <button type="button" disabled={!onSelect} onClick={() => onSelect?.(r.index)} className={cn("flex h-7.5 w-full items-center gap-2 border-b border-border/60 px-3 text-left enabled:hover:bg-raised", selected === r.index && "bg-raised")}>
          {r.passed ? <CircleCheck className="size-3.5 shrink-0 text-ok" aria-label="Passed" /> : <CircleX className="size-3.5 shrink-0 text-bad" aria-label="Failed" />}
          <span className={cn("w-8 shrink-0 font-mono text-xs", r.status ? statusTone(r.status) : "text-bad")}>{r.status ?? "—"}</span>
          <span className="w-13 shrink-0 font-mono text-[11px] text-muted">{r.method}</span>
          <span className="min-w-0 flex-1 truncate">
            {r.name}
            {r.error && <span className="ml-2 text-xs text-bad">{r.error}</span>}
          </span>
          {r.iteration > 0 && <span className="text-xs text-faint">#{r.iteration + 1}</span>}
          <span className="w-16 shrink-0 text-right text-xs text-muted tabular-nums">{duration(r.ms)}</span>
        </button>
      )}
    />
  );
}

export function ReportTab({ tab }: { tab: ViewTab }) {
  const [report, setReport] = useState<Report | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [only, setOnly] = useState(false);
  const [selected, setSelected] = useState<number | null>(null);
  useEffect(() => {
    let on = true;
    call<Report>("run_get", { id: Number(tab.item) }).then(
      (r) => on && setReport(r),
      (e: AppError) => on && setError(e),
    );
    return () => {
      on = false;
    };
  }, [tab.item]);
  const shown = useMemo(() => (only ? report?.results.filter((r) => !r.passed) : report?.results) ?? [], [report, only]);
  if (error) return <ErrorBox error={error} />;
  if (!report) return null;
  const current = report.results.find((r) => r.index === selected);
  const save = (junit: boolean) =>
    attempt(async () => {
      const p = await call<string | null>("run_export", { id: Number(tab.item), junit });
      if (p) toast(`Saved to ${p}`);
    });
  const good = !report.failed && !report.stopped;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={good ? <CircleCheck className="!text-ok" /> : <CircleX className="!text-bad" />} title={report.name}>
        <Button onClick={() => void save(false)}>JSON report</Button>
        <Button onClick={() => void save(true)}>JUnit report</Button>
      </TabHeader>
      <dl className="flex shrink-0 flex-wrap gap-x-8 gap-y-2 border-b px-4 py-2.5">
        {(
          [
            ["Requests", `${report.passed} passed, ${report.failed} failed`, report.failed > 0],
            ["Tests", `${report.tests_passed} passed, ${report.tests_failed} failed`, report.tests_failed > 0],
            ["Duration", duration(report.duration_ms), false],
            ["Environment", report.environment ?? "None", false],
            ["Started", when(report.started), false],
          ] as const
        ).map(([n, v, bad]) => (
          <div key={n}>
            <dt className="text-xs text-muted">{n}</dt>
            <dd className={cn("font-medium", bad && "text-bad")}>{v}</dd>
          </div>
        ))}
        {report.stopped && (
          <div className="w-full">
            <Note>
              {report.stopped}. {report.planned - report.results.length} of {report.planned} requests were not sent.
            </Note>
          </div>
        )}
      </dl>
      {report.results.length > 1 && (
        <div className="shrink-0 border-b px-4 py-2">
          <RunChart results={report.results} />
        </div>
      )}
      <div className="flex shrink-0 items-center border-b px-3 py-1.5">
        <Checkbox checked={only} onCheckedChange={(c) => setOnly(c === true)}>
          Only failures
        </Checkbox>
      </div>
      <div className="flex min-h-0 flex-1">
        <ResultRows results={shown} selected={selected} onSelect={(i) => setSelected(i === selected ? null : i)} />
        {current && (
          <aside aria-label="Details" className="selectable w-[42%] shrink-0 overflow-auto border-l p-3">
            <p className="font-medium">{current.name}</p>
            <p className="mb-2 font-mono text-xs break-all text-muted">
              {current.method} {current.url}
            </p>
            {current.error && <Note>{current.error}</Note>}
            <Tests tests={current.tests} />
            {current.logs.length > 0 && <pre className="mt-2 border-t pt-2 font-mono text-xs whitespace-pre-wrap">{current.logs.join("\n")}</pre>}
          </aside>
        )}
      </div>
    </div>
  );
}
