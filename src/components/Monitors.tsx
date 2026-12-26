import { Activity, Pause, Play, Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { call } from "@/lib/api";
import { clock, duration } from "@/lib/format";
import type { Check, Monitor } from "@/lib/types";
import { attempt, confirm, itemLabel, useApp } from "@/store";
import { MonitorChart } from "./charts";
import { Empty, Note, TabHeader } from "./common";
import { Badge, Button, Dialog, Field, IconButton, NumberInput, Select } from "./ui";

export function MonitorsTab() {
  const w = useApp((s) => s.workspace);
  const version = useApp((s) => s.monitorsVersion);
  const [list, setList] = useState<[Monitor, Check[]][] | null>(null);
  const [draft, setDraft] = useState<Monitor | null>(null);
  const id = w?.id;
  const load = useCallback(async () => {
    const l = await attempt(() => call<[Monitor, Check[]][]>("monitors_list", { workspace: id }));
    if (l) setList(l);
  }, [id]);
  useEffect(() => {
    void Promise.resolve().then(load);
  }, [load, version]);
  if (!w) return null;
  const requests = w.nodes.filter((n) => n.item.node === "request" && ["http", "graphql"].includes(n.item.kind)).map((n) => ({ value: n.item.id, label: itemLabel(w, n.item.id) }));
  const save = (m: Monitor) =>
    attempt(async () => {
      await call("monitor_save", { monitor: m });
      setDraft(null);
      await load();
    });
  const create = () => setDraft({ id: "", workspace: w.id, item: requests[0]?.value ?? "", environment: useApp.getState().environment, seconds: 60, enabled: true });
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Activity />} title="Monitoring">
        <Button disabled={!requests.length} onClick={create}>
          <Plus />
          New monitor
        </Button>
      </TabHeader>
      <div className="min-h-0 flex-1 overflow-auto p-3">
        <div className="mb-3 max-w-4xl">
          <Note tone="info">Checks only run while BakuAPI is open on this computer. A check passes when all tests pass, or without tests when the status is below 400.</Note>
        </div>
        {list?.length === 0 && (
          <Empty icon={<Activity />} title="No monitors yet">
            <p>{requests.length ? "A monitor sends a saved request again and again, and shows whether it works and how long it takes." : "Save an HTTP or GraphQL request first."}</p>
          </Empty>
        )}
        <div className="grid max-w-4xl gap-3">
          {list?.map(([m, checks]) => {
            const last = checks[0];
            const good = checks.filter((c) => c.ok);
            const env = w.environments.find((e) => e.item.id === m.environment)?.item.name;
            return (
              <article key={m.id} aria-label={itemLabel(w, m.item)} className="rounded border border-border bg-surface p-3">
                <header className="mb-2 flex items-center gap-2">
                  <Badge tone={!m.enabled ? "neutral" : !last ? "neutral" : last.ok ? "ok" : "bad"}>{!m.enabled ? "Paused" : !last ? "Waiting" : last.ok ? "Working" : "Failing"}</Badge>
                  <span className="min-w-0 flex-1 truncate font-medium">{itemLabel(w, m.item) || "Deleted request"}</span>
                  <span className="text-xs text-muted">
                    every {m.seconds < 60 ? `${m.seconds} s` : duration(m.seconds * 1000)}
                    {env && ` · ${env}`}
                  </span>
                  <IconButton label={m.enabled ? "Pause" : "Continue"} onClick={() => void save({ ...m, enabled: !m.enabled })}>
                    {m.enabled ? <Pause /> : <Play />}
                  </IconButton>
                  <IconButton
                    label="Delete monitor"
                    onClick={() =>
                      void confirm("Delete this monitor?", "Its measurements are deleted as well. The request stays.", "Delete").then(async (ok) => {
                        if (ok) await attempt(() => call("monitor_delete", { id: m.id }));
                        await load();
                      })
                    }
                  >
                    <Trash2 />
                  </IconButton>
                </header>
                {last && (
                  <p className="mb-2 text-xs text-muted">
                    Last check {clock(last.at)}: {last.ok ? duration(last.ms ?? 0) : <span className="text-bad">{last.error}</span>} · {Math.floor((good.length / checks.length) * 1000) / 10}% of the last {checks.length} passed
                    {good.length > 0 && ` · ${duration(good.reduce((a, c) => a + (c.ms ?? 0), 0) / good.length)} on average`}
                  </p>
                )}
                {checks.length > 1 && <MonitorChart checks={checks} />}
              </article>
            );
          })}
        </div>
      </div>
      {draft && (
        <Dialog
          open
          onClose={() => setDraft(null)}
          title="New monitor"
          footer={
            <Button variant="primary" onClick={() => void save(draft)}>
              Start monitoring
            </Button>
          }
        >
          <div className="flex flex-col gap-3">
            <Field label="Request">
              <Select label="Request" value={draft.item} onChange={(item) => setDraft({ ...draft, item })} options={requests} />
            </Field>
            <Field label="Environment">
              <Select label="Environment" value={draft.environment ?? ""} onChange={(e) => setDraft({ ...draft, environment: e || null })} options={[{ value: "", label: "None" }, ...w.environments.map((e) => ({ value: e.item.id, label: e.item.name }))]} />
            </Field>
            <Field label="Interval (seconds)">
              <NumberInput aria-label="Interval" value={draft.seconds} min={10} max={86_400} onCommit={(seconds) => setDraft({ ...draft, seconds })} />
            </Field>
          </div>
        </Dialog>
      )}
    </div>
  );
}
