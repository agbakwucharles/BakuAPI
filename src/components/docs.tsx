// Tabs for everything that is saved in the workspace except requests.
import { Boxes, CircleStop, Folder as FolderIcon, Globe, Layers, Library, Play, Plus, Save, Server, Trash2 } from "lucide-react";
import { useState } from "react";
import { call } from "@/lib/api";
import { preciseClock, statusTone } from "@/lib/format";
import { METHODS, mockResponse } from "@/lib/model";
import type { Condition, Environment, Folder, Manifest, Mock, MockResponse, Op, Route, Variable } from "@/lib/types";
import { cn } from "@/lib/utils";
import { attempt, edit, isDirty, itemLabel, openView, save, setEnvironment, startMock, stopMock, toast, useApp, type EditTab, type EnvironmentTab as EnvTab, type FolderTab as FTab, type GlobalsTab as GTab, type MockTab as MTab, type WorkspaceTab as WTab } from "@/store";
import { AddButton, Code, CopyButton, Empty, Note, PairTable, Rows, Split, TabHeader, VariableTable } from "./common";
import { AuthEditor, HEADER_NAMES, OPS, ScriptsEditor, TestsEditor } from "./config";
import { CommonOptions, useKnown } from "./RequestTab";
import { Badge, Button, Checkbox, Field, IconButton, Input, NumberInput, Select, Tabs, TabsContent, TabsList, Textarea } from "./ui";

const SaveButton = ({ tab }: { tab: EditTab }) => (
  <Button variant={isDirty(tab) ? "primary" : "default"} disabled={!isDirty(tab) && tab.item !== null} onClick={() => void save(tab.id)}>
    <Save />
    Save
  </Button>
);

export function FolderTab({ tab }: { tab: FTab }) {
  const f = tab.draft;
  const w = useApp((s) => s.workspace);
  const change = (c: Partial<Folder>) => edit<FTab>(tab.id, (d) => ({ ...d, ...c }));
  const known = useKnown(tab.item, f.variables);
  const collection = tab.parent === null;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={collection ? <Library /> : <FolderIcon />} title={f.name} onTitle={(name) => change({ name })}>
        <Button onClick={() => tab.item && openView("runner", tab.item)}>
          <Play />
          Run
        </Button>
        <SaveButton tab={tab} />
      </TabHeader>
      <p className="border-b px-4 py-1.5 text-xs text-muted">
        {!collection && w && `${itemLabel(w, tab.parent ?? "")} · `}Everything here applies to all requests below. A request can override it.
      </p>
      <Tabs defaultValue="auth" className="flex min-h-0 flex-1 flex-col">
        <TabsList items={[{ value: "auth", label: "Authorization" }, { value: "headers", label: "Headers", count: f.headers.length }, { value: "variables", label: "Variables", count: f.variables.length }, { value: "tests", label: "Tests", count: f.tests.length }, { value: "scripts", label: "Scripts" }, { value: "docs", label: "Notes" }]} />
        <div className="min-h-0 flex-1 overflow-auto">
          <TabsContent value="auth">
            <AuthEditor auth={f.auth} onChange={(auth) => change({ auth })} known={known} parent={tab.parent} />
          </TabsContent>
          <TabsContent value="headers">
            <PairTable label="Headers" pairs={f.headers} onChange={(headers) => change({ headers })} known={known} names={HEADER_NAMES} warnSecrets />
          </TabsContent>
          <TabsContent value="variables">
            <VariableTable label="Variables" variables={f.variables} onChange={(variables) => change({ variables })} known={known} />
          </TabsContent>
          <TabsContent value="tests">
            <TestsEditor tests={f.tests} onChange={(tests) => change({ tests })} known={known} inherited={0} />
          </TabsContent>
          <TabsContent value="scripts" className="h-full">
            <ScriptsEditor folder scripts={f.scripts} onChange={(scripts) => change({ scripts })} tab={tab.id} />
          </TabsContent>
          <TabsContent value="docs" className="p-3">
            <Textarea aria-label="Description" className="min-h-48 max-w-3xl" value={f.description} onChange={(e) => change({ description: e.target.value })} placeholder="Description, part of the workspace files and of exported documentation" />
          </TabsContent>
        </div>
      </Tabs>
    </div>
  );
}

export function EnvironmentTab({ tab }: { tab: EnvTab }) {
  const e = tab.draft;
  const active = useApp((s) => s.environment === tab.item && tab.item !== null);
  const change = (c: Partial<Environment>) => edit<EnvTab>(tab.id, (d) => ({ ...d, ...c }));
  const known = useKnown(null, e.variables);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Layers />} title={e.name} onTitle={(name) => change({ name })}>
        <Select label="Kind" className="w-32" value={e.kind} onChange={(kind) => change({ kind: kind as Environment["kind"] })} options={["local", "testing", "staging", "production", "custom"].map((k) => ({ value: k, label: k[0]!.toUpperCase() + k.slice(1) }))} />
        <Button disabled={tab.item === null} onClick={() => setEnvironment(active ? null : tab.item)}>
          {active ? "Deactivate" : "Use"}
        </Button>
        <SaveButton tab={tab} />
      </TabHeader>
      {e.kind === "production" && (
        <div className="p-3 pb-0">
          <Note>While this environment is active, BakuAPI marks the window and asks before requests that can change data.</Note>
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-auto">
        <VariableTable label="Environment variables" variables={e.variables} onChange={(variables) => change({ variables })} known={known} />
      </div>
    </div>
  );
}
export function GlobalsTab({ tab }: { tab: GTab }) {
  const known = useKnown(null, []);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Globe />} title="Global variables">
        <SaveButton tab={tab} />
      </TabHeader>
      <p className="border-b px-4 py-1.5 text-xs text-muted">Available in every workspace on this computer and never shared. All other variables with the same name are stronger.</p>
      <div className="min-h-0 flex-1 overflow-auto">
        <VariableTable label="Global variables" variables={tab.draft} onChange={(v: Variable[]) => edit<GTab>(tab.id, () => v)} known={known} />
      </div>
    </div>
  );
}
export function WorkspaceTab({ tab }: { tab: WTab }) {
  const m = tab.draft;
  const w = useApp((s) => s.workspace);
  const [missing, setMissing] = useState<string[] | null>(null);
  const change = (c: Partial<Manifest>) => edit<WTab>(tab.id, (d) => ({ ...d, ...c }));
  const known = useKnown(null, []);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Boxes />} title={m.name} onTitle={(name) => change({ name })}>
        <SaveButton tab={tab} />
      </TabHeader>
      <Tabs defaultValue="variables" className="flex min-h-0 flex-1 flex-col">
        <TabsList items={[{ value: "variables", label: "Variables", count: m.variables.length }, { value: "defaults", label: "Request defaults" }, { value: "about", label: "Files" }]} />
        <div className="min-h-0 flex-1 overflow-auto">
          <TabsContent value="variables">
            <VariableTable label="Workspace variables" variables={m.variables} onChange={(variables) => change({ variables })} known={known} />
          </TabsContent>
          <TabsContent value="defaults" className="flex max-w-xl flex-col gap-3 p-3">
            <CommonOptions options={m.options} onChange={(options) => change({ options })} />
          </TabsContent>
          <TabsContent value="about" className="flex max-w-3xl flex-col gap-4 p-3">
            <Field label="Description">
              <Textarea aria-label="Description" value={m.description} onChange={(e) => change({ description: e.target.value })} />
            </Field>
            <Field label="Folder" hint="One small YAML file per request. Put this folder under Git to share it, credentials are not in it.">
              <span className="selectable flex items-center gap-1 font-mono text-xs break-all">
                {w?.path}
                <CopyButton text={w?.path ?? ""} label="Copy path" />
              </span>
            </Field>
            <div className="flex flex-col items-start gap-2">
              <Button onClick={() => void attempt(async () => setMissing(await call<string[]>("secrets_missing", { id: w?.id })))}>Check stored credentials</Button>
              {missing && (missing.length ? <Note>Not on this computer yet: {missing.join("; ")}</Note> : <p className="text-xs text-ok">Every credential that the files mention is in the credential store.</p>)}
            </div>
            {w && w.problems.length > 0 && (
              <Note>
                These files cannot be read and are left alone:
                <ul className="mt-1 list-disc pl-4">
                  {w.problems.map((p) => (
                    <li key={p.file}>
                      <b>{p.file}</b>: {p.message}
                    </li>
                  ))}
                </ul>
              </Note>
            )}
          </TabsContent>
        </div>
      </Tabs>
    </div>
  );
}

// ---- Mock servers

const PARTS: { value: Condition["part"]; label: string }[] = [
  { value: "path", label: "Path parameter" },
  { value: "query", label: "Query parameter" },
  { value: "header", label: "Header" },
  { value: "json", label: "JSON body" },
  { value: "body", label: "Body text" },
];
export function MockTab({ tab }: { tab: MTab }) {
  const m = tab.draft;
  const w = useApp((s) => s.workspace);
  const address = useApp((s) => (tab.item ? s.mocks[tab.item] : undefined));
  const [at, setAt] = useState(0);
  const change = (c: Partial<Mock>) => edit<MTab>(tab.id, (d) => ({ ...d, ...c }));
  const route = m.routes[at];
  const setRoute = (c: Partial<Route>) => change({ routes: m.routes.map((r, i) => (i === at ? { ...r, ...c } : r)) });
  const add = (routes: Route[]) => {
    change({ routes: [...m.routes, ...routes] });
    setAt(m.routes.length);
  };
  const collections = w?.nodes.filter((n) => n.parent === null) ?? [];
  const start = async () => {
    // The server uses the saved state, so what is on the screen has to be saved first.
    if ((isDirty(tab) || tab.item === null) && !(await save(tab.id))) return;
    const now = useApp.getState().tabs.find((t): t is MTab => t.id === tab.id && t.type === "mock");
    if (now?.item) await startMock({ ...now.draft, id: now.item });
  };
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Server />} title={m.name} onTitle={(name) => change({ name })}>
        {address && (
          <span className="selectable flex items-center font-mono text-xs text-ok">
            http://{address}
            <CopyButton text={`http://${address}`} label="Copy address" />
          </span>
        )}
        {address ? (
          <>
            {isDirty(tab) && <Button onClick={() => void start()}>Save and restart</Button>}
            <Button onClick={() => tab.item && void stopMock(tab.item)}>
              <CircleStop />
              Stop
            </Button>
          </>
        ) : (
          <Button variant="primary" onClick={() => void start()}>
            <Play />
            Start
          </Button>
        )}
        <SaveButton tab={tab} />
      </TabHeader>
      <div className="flex shrink-0 flex-wrap items-center gap-x-5 gap-y-2 border-b px-3 py-2">
        <label className="flex items-center gap-2">
          Port
          <NumberInput aria-label="Port" value={m.port} min={0} max={65535} onCommit={(port) => change({ port })} />
          <span className="text-xs text-faint">0 picks a free one</span>
        </label>
        <Checkbox checked={m.cors} onCheckedChange={(c) => change({ cors: c === true })}>
          Allow browsers from any origin (CORS)
        </Checkbox>
        <Checkbox checked={m.lan} onCheckedChange={(c) => change({ lan: c === true })}>
          Reachable from the local network
        </Checkbox>
        {collections.length > 0 && (
          <Select
            label="Add routes from examples"
            className="ml-auto w-56"
            value=""
            onChange={(root) =>
              void attempt(async () => {
                const routes = (await call<Route[]>("mock_routes", { workspace: w?.id, root })).map((r) => ({ ...{ method: "GET", path: "/", disabled: false }, ...r, responses: (r.responses ?? []).map(mockResponse) }));
                if (!routes.length) return toast("The requests of this collection have no saved examples", "bad");
                add(routes);
                toast(`${routes.length} routes added`);
              })
            }
            options={[{ value: "", label: "Add routes from examples…" }, ...collections.map((c) => ({ value: c.item.id, label: c.item.name }))]}
          />
        )}
      </div>
      {m.lan && (
        <div className="px-3 pt-2">
          <Note>Everybody in your network can reach this server while it runs. You are asked again on every start.</Note>
        </div>
      )}
      <Split
        id="mock"
        direction="vertical"
        initial={72}
        first={
          <Split
            id="mock-routes"
            direction="horizontal"
            initial={28}
            first={
              <div className="min-h-0 flex-1 overflow-auto">
                <div className="flex items-center border-b py-1 pr-1 pl-3">
                  <span className="flex-1 text-xs font-medium text-muted">Routes, the first match answers</span>
                  <AddButton onClick={() => add([{ method: "GET", path: "/", disabled: false, responses: [mockResponse()] }])}>Route</AddButton>
                </div>
                {m.routes.map((r, i) => (
                  <button key={i} type="button" onClick={() => setAt(i)} className={cn("flex h-8 w-full items-center gap-2 px-3 text-left hover:bg-raised", i === at && "bg-raised", r.disabled && "opacity-50")}>
                    <span className="w-14 shrink-0 font-mono text-[11px] font-semibold text-muted">{r.method}</span>
                    <span className="truncate font-mono text-xs">{r.path}</span>
                  </button>
                ))}
              </div>
            }
            second={route ? <RouteEditor key={at} route={route} onChange={setRoute} onDelete={() => (change({ routes: m.routes.filter((_, i) => i !== at) }), setAt(Math.max(0, at - 1)))} /> : <Empty title="No route yet">Add a route, or take the routes from the examples of a collection.</Empty>}
          />
        }
        second={<MockLog id={tab.item ?? ""} running={Boolean(address)} />}
      />
    </div>
  );
}
function MockLog({ id, running }: { id: string; running: boolean }) {
  const log = useApp((s) => s.live[`mock-${id}`]?.log) ?? [];
  if (!log.length) return <Empty title={running ? "Waiting for requests" : "Not running"} />;
  return (
    <Rows
      label="Received requests"
      stick
      items={log}
      height={24}
      render={(e) => (
        <div className="selectable flex h-6 items-center gap-3 border-b border-border/50 px-3 font-mono text-xs" title={e.body}>
          <span className="text-faint">{preciseClock(e.at)}</span>
          <span className={cn("w-8", statusTone(e.status))}>{e.status}</span>
          <span className="w-14">{e.method}</span>
          <span className="flex-1 truncate">{e.path}</span>
          <span className="truncate text-faint">{e.route ?? "no route"}</span>
        </div>
      )}
    />
  );
}
function RouteEditor({ route, onChange, onDelete }: { route: Route; onChange: (r: Partial<Route>) => void; onDelete: () => void }) {
  const [at, setAt] = useState(0);
  const r = route.responses[at];
  const set = (c: Partial<MockResponse>) => onChange({ responses: route.responses.map((x, i) => (i === at ? { ...x, ...c } : x)) });
  const when = (i: number, c: Partial<Condition>) => r && set({ when: r.when.map((w, n) => (n === i ? { ...w, ...c } : w)) });
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-auto">
      <div className="flex items-center gap-2 border-b p-2">
        <Select label="Method" className="w-24" value={route.method} onChange={(method) => onChange({ method })} options={["ANY", ...METHODS].map((x) => ({ value: x, label: x }))} />
        <Input aria-label="Path" className="flex-1 font-mono text-xs" value={route.path} onChange={(e) => onChange({ path: e.target.value })} placeholder="/users/:id" />
        <Checkbox checked={!route.disabled} onCheckedChange={(c) => onChange({ disabled: c !== true })}>
          Active
        </Checkbox>
        <IconButton label="Delete route" onClick={onDelete}>
          <Trash2 />
        </IconButton>
      </div>
      <div className="flex flex-wrap items-center gap-1 border-b px-2 py-1">
        {route.responses.map((x, i) => (
          <Button key={i} size="sm" variant={i === at ? "default" : "ghost"} aria-pressed={i === at} onClick={() => setAt(i)}>
            <span className={statusTone(x.status)}>{x.status}</span>
            {x.when.length ? "if…" : "default"}
          </Button>
        ))}
        <AddButton onClick={() => (onChange({ responses: [...route.responses, mockResponse()] }), setAt(route.responses.length))}>Response</AddButton>
        {route.responses.length > 1 && (
          <Button size="sm" variant="ghost" className="ml-auto" onClick={() => (onChange({ responses: route.responses.filter((_, i) => i !== at) }), setAt(0))}>
            <Trash2 />
            Remove response
          </Button>
        )}
      </div>
      {r && (
        <>
          <div className="flex flex-col gap-1.5 border-b p-2">
            <p className="text-xs text-muted">The first response whose conditions all hold is sent. Put the one without conditions last.</p>
            {r.when.map((w, i) => (
              <div key={i} className="flex items-center gap-1.5">
                <Select label="Part of the request" className="w-36" value={w.part} onChange={(part) => when(i, { part: part as Condition["part"] })} options={PARTS} />
                {w.part !== "body" && <Input aria-label="Name" className="w-32 font-mono text-xs" value={w.name} onChange={(e) => when(i, { name: e.target.value })} placeholder={w.part === "json" ? "$.path" : "Name"} />}
                <Select label="Condition" className="w-36" value={w.op} onChange={(op) => when(i, { op: op as Op })} options={(["equals", "not_equals", "contains", "not_contains", "matches", "exists", "not_exists"] as Op[]).map((o) => ({ value: o, label: OPS[o] }))} />
                {!["exists", "not_exists"].includes(w.op) && <Input aria-label="Value" className="font-mono text-xs" value={w.value} onChange={(e) => when(i, { value: e.target.value })} />}
                <IconButton label="Remove condition" onClick={() => set({ when: r.when.filter((_, n) => n !== i) })}>
                  <Trash2 />
                </IconButton>
              </div>
            ))}
            <span>
              <Button size="sm" variant="ghost" onClick={() => set({ when: [...r.when, { part: "query", name: "", op: "equals", value: "" }] })}>
                <Plus />
                Condition
              </Button>
            </span>
          </div>
          <div className="flex items-center gap-4 border-b p-2">
            <label className="flex items-center gap-2">
              Status
              <NumberInput aria-label="Status" className="w-18" value={r.status} min={200} max={599} onCommit={(status) => set({ status })} />
            </label>
            <label className="flex items-center gap-2">
              Delay (ms)
              <NumberInput aria-label="Delay" value={r.delay_ms} min={0} max={300000} onCommit={(delay_ms) => set({ delay_ms })} />
            </label>
            <Badge>{r.body.length} characters</Badge>
          </div>
          <PairTable label="Response headers" pairs={r.headers} onChange={(headers) => set({ headers })} names={["Content-Type", "Cache-Control", "Location", "Set-Cookie"]} />
          <div className="h-56 min-h-40 flex-1">
            <Code key={at} label="Response body" language="json" value={r.body} onChange={(body) => set({ body })} />
          </div>
        </>
      )}
    </div>
  );
}
