import { Braces, Code2, Eye, Plug, Save, SendHorizontal, ShieldAlert, Trash2, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { statusTone } from "@/lib/format";
import { isStream, joinUrl, KINDS, METHODS, newBody, pathParams, splitUrl } from "@/lib/model";
import type { Request, RequestKind, RequestOptions } from "@/lib/types";
import { cn } from "@/lib/utils";
import { folders, known as lookup, type Known } from "@/lib/vars";
import { edit, isDirty, isProduction, openDialog, save, send, stop, useApp, type RequestTab as Tab } from "@/store";
import { BodyEditor } from "./Body";
import { Code, PairTable, Section, Split, VariableTable, VarInput } from "./common";
import { AuthEditor, HEADER_NAMES, ScriptsEditor, TestsEditor } from "./config";
import { GraphqlEditor, SchemaView } from "./Graphql";
import { GrpcMessage, GrpcSetup, methodOf, useServices } from "./Grpc";
import { ResponseView } from "./Response";
import { Composer, StreamView } from "./Stream";
import { Button, Checkbox, Field, IconButton, Input, Select, Tabs, TabsContent, TabsList, Textarea } from "./ui";

export function useKnown(parent: string | null, own: Request["variables"]): Map<string, Known> {
  const w = useApp((s) => s.workspace);
  const environment = useApp((s) => s.environment);
  const globals = useApp((s) => s.globals);
  const script = useApp((s) => s.scriptVariables);
  const dynamic = useApp((s) => s.info?.dynamic);
  return useMemo(() => (w ? lookup(w, environment, parent, own, globals, script, dynamic ?? []) : new Map<string, Known>()), [w, environment, parent, own, globals, script, dynamic]);
}

export function RequestTab({ tab }: { tab: Tab }) {
  const r = tab.draft;
  const change = (c: Partial<Request>) => edit<Tab>(tab.id, (d) => ({ ...d, ...c }));
  const known = useKnown(tab.parent, r.variables);
  const split = useApp((s) => s.layout.split);
  const stream = isStream(r);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <UrlBar tab={tab} change={change} known={known} />
      <Split id="request" direction={split} initial={split === "vertical" ? 48 : 52} min={12} first={<Config tab={tab} change={change} known={known} />} second={stream ? <StreamView tab={tab} /> : <ResponseView tab={tab} />} />
    </div>
  );
}

function UrlBar({ tab, change, known }: { tab: Tab; change: (c: Partial<Request>) => void; known: Map<string, Known> }) {
  const r = tab.draft;
  const live = useApp((s) => s.live[tab.id]);
  const production = useApp(() => isProduction());
  const running = Boolean(live?.busy || live?.stream?.running);
  const stream = isStream(r);
  const shown = joinUrl(r);
  // While typing, the text stays exactly as typed, for example with a `=` that has no value yet.
  const [typed, setTyped] = useState<{ text: string; shown: string } | null>(null);
  const [custom, setCustom] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const text = typed && typed.shown === shown ? typed.text : shown;
  const type = (v: string) => {
    const curl = /^\s*curl(\.exe)?\s/i.test(v);
    if (curl) return openDialog({ type: "import", text: v });
    const next = splitUrl(v, r.params);
    setTyped({ text: v, shown: joinUrl(next) });
    change({ ...next, path_params: pathParams(next.url, r.path_params) });
  };
  const methods = [...new Set([...METHODS, ...(r.method ? [r.method] : [])])].map((m) => ({ value: m, label: m }));
  const kind = (k: RequestKind) => change({ kind: k, method: k === "graphql" ? "POST" : k === "http" || k === "sse" ? "GET" : "", body: k === "graphql" ? newBody("graphql") : r.body.type === "graphql" ? newBody("none") : r.body });
  const verb = stream ? (r.kind === "grpc" ? "Call" : "Connect") : "Send";
  return (
    <div className="flex shrink-0 items-center gap-1.5 border-b px-2 py-1.5">
      <Select label="Protocol" className="w-26" value={r.kind} onChange={(k) => kind(k as RequestKind)} disabled={running} options={KINDS.map((k) => (k.value === "sse" ? { value: "sse", label: "SSE" } : k))} />
      {(r.kind === "http" || r.kind === "sse") &&
        (custom ? (
          <Input autoFocus aria-label="Custom method" className="w-24 font-mono text-xs uppercase" defaultValue={r.method} onBlur={(e) => (change({ method: e.target.value.trim().toUpperCase() || "GET" }), setCustom(false))} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
        ) : (
          <Select label="Method" className="w-24 font-mono text-xs font-semibold" value={r.method || "GET"} onChange={(m) => (m === "…" ? setTimeout(() => setCustom(true)) : change({ method: m }))} options={[...methods, { value: "…", label: "Custom…" }]} />
        ))}
      <VarInput inputRef={input} label="URL" data-url="" value={text} onChange={type} onBlur={() => setTyped(null)} known={known} placeholder={{ http: "https://api.example.com/items?page=1", graphql: "https://api.example.com/graphql", websocket: "wss://example.com/socket", sse: "https://example.com/events", grpc: "https://example.com:443" }[r.kind]} onKeyDown={(e) => e.key === "Enter" && void send(tab.id)} />
      {production && (
        <span className="flex items-center gap-1 text-xs font-semibold text-bad" title={`${production.name} is a production environment`}>
          <ShieldAlert className="size-4" aria-hidden />
          Production
        </span>
      )}
      {running ? (
        <Button className="w-24" onClick={() => stop(tab.id)}>
          <X />
          {live?.stream?.running ? (r.kind === "grpc" ? "End call" : "Disconnect") : "Cancel"}
        </Button>
      ) : (
        <Button variant="primary" className="w-24" onClick={() => void send(tab.id)}>
          {stream ? <Plug /> : <SendHorizontal />}
          {verb}
        </Button>
      )}
      <IconButton label="What will be sent" onClick={() => openDialog({ type: "preview", tab: tab.id })}>
        <Eye />
      </IconButton>
      {(r.kind === "http" || r.kind === "graphql") && (
        <IconButton label="Generate code" onClick={() => openDialog({ type: "code", tab: tab.id })}>
          <Code2 />
        </IconButton>
      )}
      <IconButton label="Save" className={isDirty(tab) || tab.item === null ? "text-accent" : undefined} onClick={() => void save(tab.id)}>
        <Save />
      </IconButton>
    </div>
  );
}

function Config({ tab, change, known }: { tab: Tab; change: (c: Partial<Request>) => void; known: Map<string, Known> }) {
  const r = tab.draft;
  const w = useApp((s) => s.workspace);
  const services = useServices(tab.id);
  const inherited = w ? folders(w, tab.parent).reduce((n, f) => n + f.tests.filter((t) => t.enabled).length, 0) : 0;
  const active = (l: { enabled: boolean }[]) => l.filter((x) => x.enabled).length;
  const web = r.kind === "http" || r.kind === "sse" || r.kind === "websocket";
  const runs = r.kind === "http" || r.kind === "graphql";
  const first = { http: "params", sse: "params", graphql: "query", websocket: "messages", grpc: "service" }[r.kind];
  const [view, setView] = useState(first);
  const items = [
    ...(r.kind === "graphql" ? [{ value: "query", label: "Query" }, { value: "schema", label: "Schema" }] : []),
    ...(r.kind === "grpc" ? [{ value: "service", label: "Service" }, { value: "message", label: "Message" }] : []),
    ...(r.kind === "websocket" || r.kind === "grpc" ? [{ value: "messages", label: r.kind === "grpc" ? "Send more" : "Messages", count: r.stream.messages.length }] : []),
    ...(web ? [{ value: "params", label: "Params", count: active(r.params) + r.path_params.length }] : []),
    { value: "headers", label: r.kind === "grpc" ? "Metadata" : "Headers", count: active(r.headers) },
    ...(r.kind === "http" || r.kind === "sse" ? [{ value: "body", label: "Body", count: r.body.type === "none" ? 0 : 1 }] : []),
    { value: "auth", label: "Authorization" },
    { value: "variables", label: "Variables", count: active(r.variables) },
    ...(runs ? [{ value: "tests", label: "Tests", count: active(r.tests) + inherited }, { value: "scripts", label: "Scripts", count: Number(Boolean(r.scripts.before.trim())) + Number(Boolean(r.scripts.after.trim())) }] : []),
    { value: "options", label: "Options" },
    { value: "docs", label: "Notes", count: r.examples.length },
  ];
  const current = items.some((i) => i.value === view) ? view : first;
  const body = r.body;
  return (
    <Tabs value={current} onValueChange={setView} className="flex min-h-0 flex-1 flex-col">
      <TabsList items={items} />
      <div className="min-h-0 flex-1 overflow-auto">
        <TabsContent value="query" className="h-full">
          {body.type === "graphql" && <GraphqlEditor tab={tab} body={body} onChange={(b) => change({ body: b })} known={known} />}
        </TabsContent>
        <TabsContent value="schema" className="h-full">
          <SchemaView tab={tab} />
        </TabsContent>
        <TabsContent value="service">
          <GrpcSetup tab={tab} change={change} />
        </TabsContent>
        <TabsContent value="message" className="h-full">
          <GrpcMessage tab={tab} change={change} known={known} />
        </TabsContent>
        <TabsContent value="messages" className="h-full">
          <Composer tab={tab} known={known} finish={r.kind === "grpc" && methodOf(services, r.grpc.method)?.client_streaming !== false} />
        </TabsContent>
        <TabsContent value="params">
          {r.path_params.length > 0 && (
            <Section title="Path parameters">
              <PairTable fixed label="Path parameters" pairs={r.path_params} onChange={(path_params) => change({ path_params })} known={known} />
            </Section>
          )}
          <PairTable label="Query parameters" pairs={r.params} onChange={(params) => change({ params })} known={known} warnSecrets />
        </TabsContent>
        <TabsContent value="headers">
          <PairTable label="Headers" pairs={r.headers} onChange={(headers) => change({ headers })} known={known} names={HEADER_NAMES} warnSecrets />
        </TabsContent>
        <TabsContent value="body" className="h-full">
          <BodyEditor body={body} onChange={(b) => change({ body: b })} known={known} />
        </TabsContent>
        <TabsContent value="auth">
          <AuthEditor auth={r.auth} onChange={(auth) => change({ auth })} known={known} parent={tab.parent ?? ""} tab={tab} />
        </TabsContent>
        <TabsContent value="variables">
          <VariableTable label="Request variables" variables={r.variables} onChange={(variables) => change({ variables })} known={known} />
        </TabsContent>
        <TabsContent value="tests">
          <TestsEditor tests={r.tests} onChange={(tests) => change({ tests })} known={known} inherited={inherited} />
        </TabsContent>
        <TabsContent value="scripts" className="h-full">
          <ScriptsEditor scripts={r.scripts} onChange={(scripts) => change({ scripts })} tab={tab.id} />
        </TabsContent>
        <TabsContent value="options">
          <Options r={r} change={change} />
        </TabsContent>
        <TabsContent value="docs">
          <Docs r={r} change={change} />
        </TabsContent>
      </div>
    </Tabs>
  );
}

const number = (v: string, max: number): number | null => (v.trim() === "" || !Number.isFinite(Number(v)) ? null : Math.min(max, Math.max(0, Math.round(Number(v)))));
export function CommonOptions({ options, onChange }: { options: RequestOptions; onChange: (o: RequestOptions) => void }) {
  const s = useApp((s) => s.settings);
  return (
    <>
      <Field label="Timeout (ms)" hint="Empty uses the value from the settings, 0 waits without a limit">
        <Input aria-label="Timeout" className="w-32" inputMode="numeric" value={options.timeout_ms ?? ""} placeholder={String(s?.timeout_ms ?? "")} onChange={(e) => onChange({ ...options, timeout_ms: number(e.target.value, 86_400_000) })} />
      </Field>
      <Field label="Redirects">
        <Select label="Redirects" className="w-56" value={options.follow_redirects === null ? "" : String(options.follow_redirects)} onChange={(v) => onChange({ ...options, follow_redirects: v === "" ? null : v === "true" })} options={[{ value: "", label: `As in the settings (${s?.follow_redirects ? "follow" : "stop"})` }, { value: "true", label: "Follow" }, { value: "false", label: "Do not follow" }]} />
      </Field>
      <Field label="Highest number of redirects">
        <Input aria-label="Highest number of redirects" className="w-32" inputMode="numeric" value={options.max_redirects ?? ""} placeholder={String(s?.max_redirects ?? "")} onChange={(e) => onChange({ ...options, max_redirects: number(e.target.value, 50) })} />
      </Field>
      <Field label="HTTP version">
        <Select label="HTTP version" className="w-56" value={options.http_version} onChange={(v) => onChange({ ...options, http_version: v as "auto" })} options={[{ value: "auto", label: "Negotiate with the server" }, { value: "http1", label: "Only HTTP/1.1" }, { value: "http2", label: "Only HTTP/2" }]} />
      </Field>
    </>
  );
}
function Options({ r, change }: { r: Request; change: (c: Partial<Request>) => void }) {
  const o = r.options;
  const s = r.stream;
  const set = (c: Partial<typeof o>) => change({ options: { ...o, ...c } });
  const setStream = (c: Partial<typeof s>) => change({ stream: { ...s, ...c } });
  const socket = r.kind === "websocket" || r.kind === "sse";
  return (
    <div className="flex max-w-xl flex-col gap-3 p-3">
      <CommonOptions options={o} onChange={(options) => change({ options })} />
      <Checkbox checked={o.no_cookies} onCheckedChange={(c) => set({ no_cookies: c === true })}>
        Do not send or keep cookies
      </Checkbox>
      <Checkbox checked={o.no_default_headers} onCheckedChange={(c) => set({ no_default_headers: c === true })}>
        Do not add User-Agent, Accept and Accept-Encoding
      </Checkbox>
      {socket && (
        <>
          <Checkbox checked={s.reconnect} onCheckedChange={(c) => setStream({ reconnect: c === true })}>
            Reconnect when the connection is lost
          </Checkbox>
          {s.reconnect && (
            <Field label="Highest number of attempts" hint="Empty tries without a limit, with growing pauses">
              <Input aria-label="Highest number of attempts" className="w-32" inputMode="numeric" value={s.max_reconnects ?? ""} onChange={(e) => setStream({ max_reconnects: number(e.target.value, 100_000) })} />
            </Field>
          )}
        </>
      )}
      {r.kind === "websocket" && (
        <Field label="Subprotocols" hint="Separated by commas">
          <Input aria-label="Subprotocols" defaultValue={s.subprotocols.join(", ")} onBlur={(e) => setStream({ subprotocols: e.target.value.split(",").map((p) => p.trim()).filter(Boolean) })} />
        </Field>
      )}
      {r.kind === "sse" && (
        <Field label="Last-Event-ID" hint="Sent with the first connection. Later ones continue after the last event.">
          <Input aria-label="Last-Event-ID" value={s.last_event_id} onChange={(e) => setStream({ last_event_id: e.target.value })} />
        </Field>
      )}
      {r.kind === "graphql" && (
        <>
          <Field label="Subscription URL" hint="Only when it differs from the address above">
            <Input aria-label="Subscription URL" value={s.subscription_url} onChange={(e) => setStream({ subscription_url: e.target.value })} placeholder="wss://…" />
          </Field>
          <Checkbox checked={s.legacy_graphql} onCheckedChange={(c) => setStream({ legacy_graphql: c === true })}>
            Use the older subscriptions-transport-ws protocol
          </Checkbox>
        </>
      )}
      <p className="text-xs text-faint">Proxy, certificate exceptions and additional authorities belong to this computer. They are in the application's settings and never in a workspace.</p>
    </div>
  );
}
function Docs({ r, change }: { r: Request; change: (c: Partial<Request>) => void }) {
  const [open, setOpen] = useState<number | null>(null);
  const set = (i: number, c: Partial<Request["examples"][number]>) => change({ examples: r.examples.map((e, n) => (n === i ? { ...e, ...c } : e)) });
  const current = open === null ? undefined : r.examples[open];
  return (
    <div className="flex flex-col gap-3 p-3">
      <Field label="Description" className="max-w-3xl">
        <Textarea aria-label="Description" value={r.description} onChange={(e) => change({ description: e.target.value })} placeholder="What this request is for. It is part of the workspace file and of exported documentation." />
      </Field>
      <h3 className="flex items-center gap-1.5 font-medium">
        <Braces className="size-3.5 text-faint" aria-hidden />
        Example responses
      </h3>
      {!r.examples.length && <p className="text-xs text-muted">Save a response as an example to use it in documentation and mock servers.</p>}
      <ul className="max-w-3xl">
        {r.examples.map((e, i) => (
          <li key={i} className={cn("flex items-center gap-2 border-t py-1", open === i && "bg-raised/50")}>
            <Input aria-label="Status of the example" className="w-16 font-mono text-xs" value={e.status} onChange={(x) => set(i, { status: number(x.target.value, 999) ?? 200 })} />
            <Input aria-label="Name of the example" value={e.name} onChange={(x) => set(i, { name: x.target.value })} />
            <span className={cn("text-xs", statusTone(e.status))}>{e.body.length} characters</span>
            <Button size="sm" onClick={() => setOpen(open === i ? null : i)}>
              {open === i ? "Close" : "Edit body"}
            </Button>
            <IconButton label={`Delete example ${e.name}`} onClick={() => {
                setOpen(null);
                change({ examples: r.examples.filter((_, n) => n !== i) });
              }}>
              <Trash2 />
            </IconButton>
          </li>
        ))}
      </ul>
      {current && open !== null && (
        <div className="h-64 max-w-3xl rounded border border-border">
          <Code key={open} label="Body of the example" language="json" value={current.body} onChange={(b) => set(open, { body: b })} />
        </div>
      )}
    </div>
  );
}
