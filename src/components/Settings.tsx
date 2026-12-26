import { Plus, Settings2, Trash2, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { call } from "@/lib/api";
import { COMMANDS, combination, commandFor, keysOf, show, usable, type CommandId } from "@/lib/shortcuts";
import type { Cookie, Proxy, Settings as S } from "@/lib/types";
import { attempt, confirm, refreshSession, saveSettings, toast, useApp } from "@/store";
import { Note, TabHeader } from "./common";
import { Button, Checkbox, Field, IconButton, Input, NumberInput, Select, Tabs, TabsContent, TabsList, Textarea } from "./ui";

const Row = ({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) => (
  <div className="flex items-center gap-6 border-b py-2.5">
    <div className="min-w-0 flex-1">
      <p>{label}</p>
      {hint && <p className="text-xs text-muted">{hint}</p>}
    </div>
    {children}
  </div>
);
export function SettingsTab() {
  const s = useApp((x) => x.settings);
  const info = useApp((x) => x.info);
  if (!s || !info) return null;
  const set = (c: Partial<S>) => void saveSettings(c);
  const toggle = (label: string, key: "word_wrap" | "follow_redirects" | "confirm_production", hint?: string) => (
    <Row label={label} hint={hint}>
      <Checkbox aria-label={label} checked={s[key]} onCheckedChange={(c) => set({ [key]: c === true })} />
    </Row>
  );
  const number = (label: string, key: "font_size" | "timeout_ms" | "connect_timeout_ms" | "max_redirects" | "memory_limit_mb" | "body_limit_mb" | "history_limit", min: number, max: number, hint?: string) => (
    <Row label={label} hint={hint}>
      <NumberInput aria-label={label} value={s[key]} min={min} max={max} onCommit={(v) => set({ [key]: v })} />
    </Row>
  );
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<Settings2 />} title="Settings" />
      <Tabs defaultValue="general" className="flex min-h-0 flex-1 flex-col">
        <TabsList items={[{ value: "general", label: "General" }, { value: "requests", label: "Requests" }, { value: "network", label: "Proxy and TLS" }, { value: "cookies", label: "Cookies and session" }, { value: "keys", label: "Keyboard" }, { value: "about", label: "About" }]} />
        <div className="min-h-0 flex-1 overflow-auto px-4 py-2">
          <div className="max-w-3xl">
            <TabsContent value="general">
              <Row label="Theme">
                <Select label="Theme" className="w-40" value={s.theme} onChange={(t) => set({ theme: t as S["theme"] })} options={[{ value: "system", label: "Like the system" }, { value: "dark", label: "Dark" }, { value: "light", label: "Light" }]} />
              </Row>
              {number("Font size of the editors", "font_size", 9, 28)}
              {toggle("Wrap long lines", "word_wrap")}
              {number("History entries for each workspace", "history_limit", 0, 20_000, "0 keeps no history. Credentials are removed before an entry is written.")}
              {toggle("Ask before changing production", "confirm_production", "Applies to requests that can change data, while an environment marked as production is active")}
            </TabsContent>
            <TabsContent value="requests">
              {number("Timeout (ms)", "timeout_ms", 0, 86_400_000, "0 waits without a limit")}
              {number("Timeout for connecting (ms)", "connect_timeout_ms", 100, 600_000)}
              {toggle("Follow redirects", "follow_redirects", "Credentials are not sent on to another host")}
              {number("Highest number of redirects", "max_redirects", 0, 50)}
              {number("Body size kept in memory (MB)", "memory_limit_mb", 1, 50, "Larger bodies go to a temporary file and can be saved from there")}
              {number("Largest body (MB)", "body_limit_mb", 1, 20_480, "Reading stops here")}
            </TabsContent>
            <TabsContent value="network">
              <Network s={s} />
            </TabsContent>
            <TabsContent value="cookies">
              <Session />
            </TabsContent>
            <TabsContent value="keys">
              <Keys s={s} />
            </TabsContent>
            <TabsContent value="about" className="selectable flex flex-col gap-3 py-2">
              <p className="text-base font-semibold">BakuAPI {info.version}</p>
              <p className="text-muted">Local-first API development studio by TechWithBaku. MIT license. No account, no telemetry and no cloud: the application only contacts the addresses you send requests to.</p>
              <p className="text-xs text-muted">
                History, settings and logs: <span className="font-mono break-all">{info.data_dir}</span>
              </p>
            </TabsContent>
          </div>
        </div>
      </Tabs>
    </div>
  );
}

function Network({ s }: { s: S }) {
  const [proxy, setProxy] = useState<Proxy>(s.proxy);
  const [password, setPassword] = useState("");
  const [host, setHost] = useState("");
  const [ca, setCa] = useState<{ name: string; pem: string } | null>(null);
  const custom = proxy.mode === "custom" ? proxy : null;
  const addHost = async () => {
    const h = host.trim().toLowerCase();
    if (!h || !(await confirm(`Accept invalid certificates from ${h}?`, "BakuAPI can then no longer tell whether it talks to the real server. Everybody between you and the server could read and change requests, including credentials.", "Accept for this host"))) return;
    if (await saveSettings({ insecure_hosts: [...new Set([...s.insecure_hosts, h])] })) setHost("");
  };
  return (
    <>
      <Row label="Proxy" hint="Only for this computer, never part of a workspace. WebSocket connections do not use a proxy.">
        <Select
          label="Proxy"
          className="w-48"
          value={proxy.mode}
          onChange={(mode) => {
            const p: Proxy = mode === "custom" ? { mode, url: "", username: "", bypass: "localhost, 127.0.0.1" } : { mode: mode as "system" };
            setProxy(p);
            if (mode !== "custom") void saveSettings({ proxy: p }, "");
          }}
          options={[{ value: "system", label: "Like the system" }, { value: "off", label: "No proxy" }, { value: "custom", label: "Own proxy" }]}
        />
      </Row>
      {custom && (
        <div className="flex flex-col gap-3 border-b py-3">
          <Field label="Address">
            <Input value={custom.url} onChange={(e) => setProxy({ ...custom, url: e.target.value })} placeholder="http://proxy.example.com:8080 or socks5://…" />
          </Field>
          <div className="flex gap-3">
            <Field label="Username" className="flex-1">
              <Input value={custom.username} onChange={(e) => setProxy({ ...custom, username: e.target.value })} />
            </Field>
            <Field label="Password" className="flex-1" hint="Kept in the credential store">
              <Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="Unchanged" />
            </Field>
          </div>
          <Field label="Hosts without proxy" hint="Separated by commas">
            <Input value={custom.bypass} onChange={(e) => setProxy({ ...custom, bypass: e.target.value })} />
          </Field>
          <Button
            variant="primary"
            className="self-start"
            onClick={() =>
              void saveSettings({ proxy }, password || undefined).then((ok) => {
                if (!ok) return;
                setPassword("");
                toast("Proxy saved");
              })
            }
          >
            Save proxy
          </Button>
        </div>
      )}
      <h3 className="mt-5 font-semibold">Certificate exceptions</h3>
      <p className="mb-2 text-xs text-muted">Certificates are always verified. An exception applies to one host and is shown with every response that needed it.</p>
      {s.insecure_hosts.map((h) => (
        <div key={h} className="flex items-center gap-2 border-t py-1">
          <span className="flex-1 font-mono text-xs">{h}</span>
          <IconButton label={`Remove the exception for ${h}`} onClick={() => void saveSettings({ insecure_hosts: s.insecure_hosts.filter((x) => x !== h) })}>
            <Trash2 />
          </IconButton>
        </div>
      ))}
      <div className="flex gap-2 border-t py-2">
        <Input aria-label="Host for an exception" value={host} onChange={(e) => setHost(e.target.value)} placeholder="localhost or *.dev.example.com" className="max-w-72" />
        <Button disabled={!host.trim()} onClick={() => void addHost()}>
          <Plus />
          Add exception
        </Button>
      </div>
      <h3 className="mt-5 font-semibold">Additional certificate authorities</h3>
      <p className="mb-2 text-xs text-muted">Better than an exception when your company or test system has its own authority.</p>
      {s.authorities.map((a) => (
        <div key={a.name} className="flex items-center gap-2 border-t py-1">
          <span className="flex-1">{a.name}</span>
          <IconButton label={`Remove ${a.name}`} onClick={() => void saveSettings({ authorities: s.authorities.filter((x) => x !== a) })}>
            <Trash2 />
          </IconButton>
        </div>
      ))}
      {ca ? (
        <div className="flex flex-col gap-2 border-t py-2">
          <Input aria-label="Name of the authority" value={ca.name} onChange={(e) => setCa({ ...ca, name: e.target.value })} placeholder="Name" />
          <Textarea aria-label="Certificate" value={ca.pem} onChange={(e) => setCa({ ...ca, pem: e.target.value })} placeholder="-----BEGIN CERTIFICATE-----" className="font-mono text-xs" />
          <span className="flex gap-2">
            <Button variant="primary" disabled={!ca.name.trim() || !ca.pem.trim()} onClick={() => void saveSettings({ authorities: [...s.authorities, ca] }).then((ok) => ok && setCa(null))}>
              Trust this authority
            </Button>
            <Button onClick={() => setCa(null)}>Cancel</Button>
          </span>
        </div>
      ) : (
        <Button className="mt-1" onClick={() => setCa({ name: "", pem: "" })}>
          <Plus />
          Add authority
        </Button>
      )}
    </>
  );
}

function Session() {
  const w = useApp((s) => s.workspace);
  const environment = useApp((s) => s.environment);
  const variables = useApp((s) => s.scriptVariables);
  const [cookies, setCookies] = useState<Cookie[]>([]);
  const workspace = w?.id;
  useEffect(() => {
    let on = true;
    if (workspace) void call<{ cookies: Cookie[] }>("session_get", { workspace, environment }).then((s) => on && setCookies(s.cookies), () => undefined);
    void refreshSession();
    return () => {
      on = false;
    };
  }, [workspace, environment]);
  if (!w) return <p className="py-3 text-muted">Open a workspace first.</p>;
  const clear = (args: { cookie: [string, string, string] | null; variables: boolean }) =>
    attempt(async () => {
      setCookies(await call<Cookie[]>("session_clear", { workspace, environment, ...args }));
      await refreshSession();
    });
  return (
    <div className="py-2">
      <Note tone="info">Cookies and variables that scripts set are only kept in memory until BakuAPI is closed. Every workspace and every environment has its own.</Note>
      <h3 className="mt-4 mb-1 flex items-center font-semibold">
        <span className="flex-1">Cookies</span>
        <Button size="sm" disabled={!cookies.length} onClick={() => void clear({ cookie: null, variables: false })}>
          Delete all
        </Button>
      </h3>
      {cookies.map((c) => (
        <div key={`${c.domain}${c.path}${c.name}`} className="selectable flex items-center gap-3 border-t py-1 font-mono text-xs">
          <span className="w-48 truncate text-muted">
            {c.domain}
            {c.path}
          </span>
          <span className="w-40 truncate">{c.name}</span>
          <span className="min-w-0 flex-1 truncate text-muted">{c.value}</span>
          <IconButton label={`Delete cookie ${c.name}`} onClick={() => void clear({ cookie: [c.domain, c.path, c.name], variables: false })}>
            <X />
          </IconButton>
        </div>
      ))}
      {!cookies.length && <p className="text-xs text-muted">No cookies.</p>}
      <h3 className="mt-5 mb-1 flex items-center font-semibold">
        <span className="flex-1">Variables set by scripts</span>
        <Button size="sm" disabled={!Object.keys(variables).length} onClick={() => void clear({ cookie: null, variables: true })}>
          Delete all
        </Button>
      </h3>
      {Object.entries(variables).map(([n, v]) => (
        <div key={n} className="selectable flex gap-3 border-t py-1 font-mono text-xs">
          <span className="w-48 truncate">{n}</span>
          <span className="min-w-0 flex-1 truncate text-muted">{v}</span>
        </div>
      ))}
      {!Object.keys(variables).length && <p className="text-xs text-muted">No variables.</p>}
    </div>
  );
}

function Keys({ s }: { s: S }) {
  const [recording, setRecording] = useState<CommandId | null>(null);
  const set = (id: CommandId, keys: string | null) => {
    const { [id]: _, ...rest } = s.shortcuts;
    void saveSettings({ shortcuts: keys === null || keys === COMMANDS[id].keys ? rest : { ...rest, [id]: keys } });
  };
  return (
    <>
      {(Object.keys(COMMANDS) as CommandId[]).map((id) => (
        <Row key={id} label={COMMANDS[id].label}>
          <Button
            data-recording={recording === id || undefined}
            className="min-w-32 font-mono"
            onClick={() => setRecording(recording === id ? null : id)}
            onBlur={() => setRecording(null)}
            onKeyDown={(e) => {
              if (recording !== id) return;
              e.preventDefault();
              e.stopPropagation();
              if (e.key === "Escape") return setRecording(null);
              const combo = combination(e.nativeEvent);
              if (!combo) return;
              if (!usable(combo)) return toast("Use a combination with Control, Alt or Command, or a function key", "bad");
              const other = commandFor(combo, s.shortcuts);
              if (other && other !== id) return toast(`${show(combo)} is already used for "${COMMANDS[other].label}"`, "bad");
              set(id, combo);
              setRecording(null);
            }}
          >
            {recording === id ? "Press the keys…" : show(keysOf(id, s.shortcuts))}
          </Button>
          <Button variant="ghost" disabled={!(id in s.shortcuts)} onClick={() => set(id, null)}>
            Reset
          </Button>
        </Row>
      ))}
    </>
  );
}
