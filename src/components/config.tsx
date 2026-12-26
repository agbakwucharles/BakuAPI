// Parts of the request editor that folders use as well.
import { Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { call, toAppError } from "@/lib/api";
import { assertion, newAuth } from "@/lib/model";
import type { Assertion, Auth, OAuth2, Op, Scripts, Subject, TokenStatus } from "@/lib/types";
import { cn } from "@/lib/utils";
import { folders, type Known } from "@/lib/vars";
import { attempt, busy, draftOf, stop, toast, typedScript, useApp, type RequestTab } from "@/store";
import { Code, Note, SecretInput, VarInput } from "./common";
import { Badge, Button, Checkbox, Field, IconButton, NumberInput, Select } from "./ui";

export const HEADER_NAMES = ["Accept", "Accept-Language", "Authorization", "Cache-Control", "Content-Type", "Cookie", "If-Match", "If-Modified-Since", "If-None-Match", "Idempotency-Key", "Origin", "Prefer", "Range", "Referer", "User-Agent", "X-Api-Key", "X-Request-Id"];

const AUTH: { value: Auth["type"]; label: string }[] = [
  { value: "inherit", label: "Inherit from parent" },
  { value: "none", label: "No authentication" },
  { value: "bearer", label: "Bearer token" },
  { value: "basic", label: "Basic" },
  { value: "api_key", label: "API key" },
  { value: "oauth2", label: "OAuth 2.0" },
  { value: "digest", label: "Digest" },
  { value: "mtls", label: "Client certificate (mTLS)" },
];

export function AuthEditor({ auth, onChange, known, parent, tab }: { auth: Auth; onChange: (a: Auth) => void; known: Map<string, Known>; parent: string | null; /** Only requests can sign in */ tab?: RequestTab }) {
  const w = useApp((s) => s.workspace);
  const from = w && auth.type === "inherit" ? folders(w, parent).reverse().find((f) => f.auth.type !== "inherit") : undefined;
  const effective = auth.type === "inherit" ? from?.auth : auth;
  const text = (label: string, value: string, change: (v: string) => void, placeholder?: string) => (
    <Field label={label}>
      <VarInput label={label} value={value} onChange={change} known={known} placeholder={placeholder} />
    </Field>
  );
  return (
    <div className="flex max-w-xl flex-col gap-3 p-3">
      <Select label="Authentication" className="w-64" value={auth.type} onChange={(t) => t !== auth.type && onChange(newAuth(t as Auth["type"]))} options={AUTH.filter((a) => a.value !== "inherit" || parent !== null || auth.type === "inherit")} />
      {auth.type === "inherit" && (
        <p className="text-muted">
          {from ? (
            <>
              Uses <b>{AUTH.find((a) => a.value === from.auth.type)?.label}</b> from "{from.name}".
            </>
          ) : (
            "No folder or collection above sets an authentication, so none is sent."
          )}
        </p>
      )}
      {(auth.type === "basic" || auth.type === "digest") && (
        <>
          {text("Username", auth.username, (username) => onChange({ ...auth, username }))}
          <Field label="Password">
            <SecretInput label="Password" value={auth.password} onChange={(password) => onChange({ ...auth, password })} known={known} />
          </Field>
        </>
      )}
      {auth.type === "bearer" && (
        <>
          <Field label="Token">
            <SecretInput label="Token" value={auth.token} onChange={(token) => onChange({ ...auth, token })} known={known} />
          </Field>
          {text("Prefix", auth.prefix, (prefix) => onChange({ ...auth, prefix }))}
        </>
      )}
      {auth.type === "api_key" && (
        <>
          {text("Header or parameter name", auth.name, (name) => onChange({ ...auth, name }))}
          <Field label="Value">
            <SecretInput label="Value" value={auth.value} onChange={(value) => onChange({ ...auth, value })} known={known} />
          </Field>
          <Field label="Send as">
            <Select label="Send as" className="w-48" value={auth.location} onChange={(l) => onChange({ ...auth, location: l as "header" })} options={[{ value: "header", label: "Header" }, { value: "query", label: "Query parameter" }]} />
          </Field>
          {auth.location === "query" && <Note>Keys in the address often end up in server logs and browser histories.</Note>}
        </>
      )}
      {auth.type === "mtls" && (
        <>
          <Field label="Certificate chain (PEM)">
            <textarea aria-label="Certificate chain" value={auth.certificate} onChange={(e) => onChange({ ...auth, certificate: e.target.value })} spellCheck={false} placeholder="-----BEGIN CERTIFICATE-----" className="min-h-28 w-full rounded border border-border bg-background px-2 py-1.5 font-mono text-xs" />
          </Field>
          <Field label="Private key (PEM, not encrypted)">
            <SecretInput multiline label="Private key" value={auth.private_key} onChange={(private_key) => onChange({ ...auth, private_key })} />
          </Field>
        </>
      )}
      {auth.type === "oauth2" && <OAuthFields auth={auth} onChange={onChange} known={known} />}
      {effective?.type === "oauth2" && (tab ? <Token tab={tab} grant={effective.grant} /> : <p className="text-xs text-muted">Sign in from the Authorization tab of a request that inherits this. The token is shared by all of them.</p>)}
      {auth.type !== "inherit" && auth.type !== "none" && <p className="text-xs text-faint">Credentials are moved to the credential store of this computer when you save. The workspace file only says that they exist.</p>}
    </div>
  );
}
function OAuthFields({ auth, onChange, known }: { auth: OAuth2; onChange: (a: Auth) => void; known: Map<string, Known> }) {
  const text = (label: string, key: "auth_url" | "token_url" | "client_id" | "scope" | "audience", placeholder?: string) => (
    <Field label={label}>
      <VarInput label={label} value={auth[key]} onChange={(v) => onChange({ ...auth, [key]: v })} known={known} placeholder={placeholder} />
    </Field>
  );
  const code = auth.grant === "authorization_code";
  return (
    <>
      <Field label="Grant">
        <Select
          label="Grant"
          className="w-64"
          value={auth.grant}
          onChange={(g) => onChange({ ...auth, grant: g as OAuth2["grant"] })}
          options={[
            { value: "authorization_code", label: "Authorization code with PKCE" },
            { value: "client_credentials", label: "Client credentials" },
          ]}
        />
      </Field>
      {code && text("Authorization URL", "auth_url", "https://…/authorize")}
      {text("Token URL", "token_url", "https://…/token")}
      {text("Client ID", "client_id")}
      <Field label={code ? "Client secret (only for confidential clients)" : "Client secret"}>
        <SecretInput label="Client secret" value={auth.client_secret} onChange={(client_secret) => onChange({ ...auth, client_secret })} known={known} />
      </Field>
      {text("Scope", "scope", "Separated by spaces")}
      {text("Audience", "audience")}
      <Field label="Send client credentials">
        <Select label="Send client credentials" className="w-64" value={auth.client_auth} onChange={(c) => onChange({ ...auth, client_auth: c as "basic" })} options={[{ value: "basic", label: "In the Authorization header" }, { value: "body", label: "In the body" }]} />
      </Field>
      {code && (
        <Field label="Redirect port" hint={`Register http://127.0.0.1${auth.redirect_port ? `:${auth.redirect_port}` : ""}/callback at the provider. 0 picks a free port for each sign-in, which providers should allow for loopback addresses.`}>
          <NumberInput aria-label="Redirect port" value={auth.redirect_port} min={0} max={65535} onCommit={(redirect_port) => onChange({ ...auth, redirect_port })} />
        </Field>
      )}
    </>
  );
}
function Token({ tab, grant }: { tab: RequestTab; grant: OAuth2["grant"] }) {
  const running = useApp((s) => Boolean(s.live[tab.id]?.busy));
  const environment = useApp((s) => s.environment);
  const [status, setStatus] = useState<(TokenStatus & { expired: boolean }) | null>(null);
  const take = (s: TokenStatus) => setStatus({ ...s, expired: s.expires_at !== null && s.expires_at * 1000 < Date.now() });
  const [problem, setProblem] = useState("");
  const load = useCallback(
    async (clear: boolean) => {
      try {
        const t = useApp.getState().tabs.find((t): t is RequestTab => t.id === tab.id && t.type === "request");
        if (t) take(await call<TokenStatus>("oauth_status", { draft: draftOf(t), clear }));
        setProblem("");
      } catch (e) {
        setStatus(null);
        setProblem(toAppError(e).message);
      }
    },
    [tab.id],
  );
  useEffect(() => {
    // The status depends on the address and client, which change while typing.
    const t = setTimeout(() => void load(false), 400);
    return () => clearTimeout(t);
  }, [load, environment, tab.draft.auth]);
  return (
    <div className="flex flex-wrap items-center gap-2 rounded border border-border p-2.5">
      <Badge tone={status?.present ? (status.expired ? "warn" : "ok") : "neutral"}>{status?.present ? (status.expired ? "Token expired" : "Token available") : "No token yet"}</Badge>
      <span className="flex-1 text-xs text-muted">
        {problem ||
          (status?.present
            ? `${status.expires_at ? `Valid until ${new Date(status.expires_at * 1000).toLocaleString()}.` : "The server gave no expiry."} ${status.refreshable ? "It is renewed automatically." : ""}`
            : grant === "client_credentials"
              ? "It is requested with the first request."
              : "Sign in with your browser to get one.")}
      </span>
      {grant === "authorization_code" &&
        (running ? (
          <Button onClick={() => stop(tab.id)}>Cancel sign-in</Button>
        ) : (
          <Button
            variant={status?.present ? "default" : "primary"}
            onClick={() =>
              void busy(tab.id, async (run) => {
                take(await call<TokenStatus>("oauth_authorize", { id: run, draft: draftOf(tab) }));
                toast("Signed in");
              })
            }
          >
            {status?.present ? "Sign in again" : "Sign in"}
          </Button>
        ))}
      {status?.present && <Button onClick={() => void load(true)}>Delete token</Button>}
    </div>
  );
}

const SUBJECTS: { value: Subject; label: string; path?: string; ops: Op[]; initial: Partial<Assertion> }[] = [
  { value: "status", label: "Status", ops: ["equals", "not_equals", "less_than", "greater_than", "one_of"], initial: { op: "equals", expected: "200" } },
  { value: "time", label: "Response time (ms)", ops: ["less_than", "greater_than"], initial: { op: "less_than", expected: "1000" } },
  { value: "size", label: "Size (bytes)", ops: ["less_than", "greater_than", "equals"], initial: { op: "less_than", expected: "100000" } },
  { value: "header", label: "Header", path: "Name", ops: ["exists", "not_exists", "equals", "not_equals", "contains", "not_contains", "matches"], initial: { op: "contains", path: "Content-Type", expected: "application/json" } },
  { value: "body", label: "Body text", ops: ["contains", "not_contains", "equals", "matches", "has_length"], initial: { op: "contains" } },
  { value: "json", label: "JSON value", path: "$.path", ops: ["equals", "not_equals", "exists", "not_exists", "contains", "not_contains", "matches", "less_than", "greater_than", "one_of", "is_type", "has_length"], initial: { op: "exists", path: "$" } },
  { value: "schema", label: "JSON schema", ops: ["matches"], initial: { op: "matches", expected: '{\n  "type": "object"\n}' } },
];
export const OPS: Record<Op, string> = {
  equals: "equals",
  not_equals: "does not equal",
  contains: "contains",
  not_contains: "does not contain",
  matches: "matches",
  less_than: "is less than",
  greater_than: "is greater than",
  one_of: "is one of",
  exists: "exists",
  not_exists: "does not exist",
  is_type: "is of type",
  has_length: "has length",
};
const hints: Partial<Record<Op, string>> = { one_of: "200, 201, 204", is_type: "string, number, boolean, array, object or null", matches: "Regular expression" };

export function TestsEditor({ tests, onChange, known, inherited }: { tests: Assertion[]; onChange: (t: Assertion[]) => void; known: Map<string, Known>; inherited: number }) {
  const set = (i: number, c: Partial<Assertion>) => onChange(tests.map((t, n) => (n === i ? { ...t, ...c } : t)));
  return (
    <div className="flex flex-col gap-2 p-3">
      {inherited > 0 && <p className="text-xs text-muted">{inherited === 1 ? "One more test runs" : `${inherited} more tests run`} from the folders above.</p>}
      {tests.map((t, i) => {
        const s = SUBJECTS.find((s) => s.value === t.subject) ?? SUBJECTS[0]!;
        const value = !["exists", "not_exists"].includes(t.op);
        return (
          <div key={i} className={cn("flex flex-wrap items-start gap-1.5", !t.enabled && "opacity-50")}>
            <Checkbox className="mt-1.5" checked={t.enabled} onCheckedChange={(c) => set(i, { enabled: c === true })} aria-label={`Use test ${i + 1}`} />
            <Select label="What is checked" className="w-40" value={t.subject} onChange={(v) => onChange(tests.map((x, n) => (n === i ? assertion({ subject: v, ...SUBJECTS.find((s) => s.value === v)?.initial, enabled: x.enabled }) : x)))} options={SUBJECTS} />
            {s.path && <div className="w-44">{<VarInput label="Name or path" value={t.path} onChange={(path) => set(i, { path })} known={known} placeholder={s.path} />}</div>}
            {t.subject !== "schema" && <Select label="Condition" className="w-36" value={t.op} onChange={(op) => set(i, { op: op as Op })} options={s.ops.map((o) => ({ value: o, label: OPS[o] }))} />}
            {t.subject === "schema" ? (
              <div className="h-40 w-full min-w-64 flex-1 rounded border border-border">
                <Code label="JSON schema" language="json" value={t.expected} onChange={(expected) => set(i, { expected })} known={known} />
              </div>
            ) : (
              value && <VarInput className="min-w-40" label="Expected value" value={t.expected} onChange={(expected) => set(i, { expected })} known={known} placeholder={hints[t.op] ?? "Value"} />
            )}
            <IconButton label="Remove test" onClick={() => onChange(tests.filter((_, n) => n !== i))}>
              <Trash2 />
            </IconButton>
          </div>
        );
      })}
      <div className="flex flex-wrap gap-1.5">
        {SUBJECTS.map((s) => (
          <Button key={s.value} size="sm" onClick={() => onChange([...tests, assertion({ subject: s.value, ...s.initial })])}>
            + {s.label}
          </Button>
        ))}
      </div>
    </div>
  );
}

export function ScriptsEditor({ scripts, onChange, tab, folder }: { scripts: Scripts; onChange: (s: Scripts) => void; tab: string; folder?: boolean }) {
  const [part, setPart] = useState<"before" | "after">(scripts.after && !scripts.before ? "after" : "before");
  return (
    <div className="flex h-full min-h-64 flex-col">
      <div className="flex items-center gap-1 border-b px-2 py-1">
        {(["before", "after"] as const).map((p) => (
          <Button key={p} size="sm" variant={part === p ? "default" : "ghost"} aria-pressed={part === p} onClick={() => setPart(p)}>
            {p === "before" ? "Before the request" : "After the response"}
            {scripts[p].trim() && <span className="size-1.5 rounded-full bg-accent" />}
          </Button>
        ))}
        <span className="ml-auto truncate text-xs text-faint">JavaScript without access to files, programs or the network{folder && ". Runs for every request below"}</span>
      </div>
      <div className="min-h-0 flex-1">
        <Code
          key={part}
          label={part === "before" ? "Script before the request" : "Script after the response"}
          language="javascript"
          script
          value={scripts[part]}
          placeholder={part === "before" ? 'baku.variables.set("requestId", baku.uuid());' : 'baku.test("has an id", () => baku.expect(baku.response.json().id).toBeDefined());'}
          onChange={(v) => {
            typedScript(tab);
            onChange({ ...scripts, [part]: v });
          }}
        />
      </div>
    </div>
  );
}
export async function pickFile(): Promise<string | null> {
  const w = useApp.getState().workspace;
  return (await attempt(() => call<string | null>("pick_file", { workspace: w?.id }))) ?? null;
}
