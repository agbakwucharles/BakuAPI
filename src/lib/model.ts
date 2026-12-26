import type { Assertion, Auth, Body, Changed, Environment, Folder, Item, Manifest, Mock, Pair, Part, Request, RequestKind, RequestOptions, SecretField, Variable, Workspace } from "./types";

type Loose = Record<string, unknown>;
const list = <T>(v: unknown, f: (x: Loose) => T): T[] => (Array.isArray(v) ? v.map((x) => f(x as Loose)) : []);
/** Files leave out everything that is at its default. */
const fill = <T extends object>(defaults: T, v: unknown): T => ({ ...defaults, ...(v && typeof v === "object" ? v : {}) });

export const pair = (v: unknown = {}): Pair => fill({ name: "", value: "", enabled: true, description: "" }, v);
export const variable = (v: unknown = {}): Variable => fill({ name: "", value: "", secret: false, enabled: true, description: "" }, v);
export const part = (v: unknown = {}): Part => fill({ name: "", value: "", file: "", content_type: "", enabled: true }, v);
export const assertion = (v: unknown = {}): Assertion => fill<Assertion>({ subject: "status", path: "", op: "equals", expected: "", enabled: true }, v);

const optionDefaults: RequestOptions = { timeout_ms: null, follow_redirects: null, max_redirects: null, http_version: "auto", no_cookies: false, no_default_headers: false };

export function newAuth(type: Auth["type"]): Auth {
  switch (type) {
    case "inherit":
    case "none":
      return { type };
    case "basic":
    case "digest":
      return { type, username: "", password: "" };
    case "bearer":
      return { type, token: "", prefix: "Bearer" };
    case "api_key":
      return { type, name: "X-Api-Key", value: "", location: "header" };
    case "oauth2":
      return { type, grant: "authorization_code", auth_url: "", token_url: "", client_id: "", client_secret: "", scope: "", audience: "", redirect_port: 0, client_auth: "basic" };
    case "mtls":
      return { type, certificate: "", private_key: "" };
  }
}
const auth = (v: unknown): Auth => {
  const type = ((v as Loose | undefined)?.type ?? "inherit") as Auth["type"];
  return fill(newAuth(type), v);
};

export function newBody(type: Body["type"], text = ""): Body {
  switch (type) {
    case "none":
      return { type };
    case "raw":
      return { type, text, content_type: "" };
    case "graphql":
      return { type, query: "", variables: "", operation: "" };
    case "form":
      return { type, fields: [] };
    case "multipart":
      return { type, parts: [] };
    case "binary":
      return { type, path: "", content_type: "" };
    default:
      return { type, text };
  }
}
const body = (v: unknown): Body => {
  const b = fill(newBody(((v as Loose | undefined)?.type ?? "none") as Body["type"]), v) as Body;
  if (b.type === "form") return { ...b, fields: b.fields.map(pair) };
  if (b.type === "multipart") return { ...b, parts: b.parts.map(part) };
  return b;
};
/** The text of the current body, so switching the type does not lose it. */
export const bodyText = (b: Body) => ("text" in b ? b.text : "");

export function toRequest(v: unknown): Request {
  const o = (v ?? {}) as Loose;
  return {
    id: (o.id as string) ?? "",
    name: (o.name as string) ?? "",
    description: (o.description as string) ?? "",
    order: (o.order as number) ?? 0,
    kind: (o.kind as RequestKind) ?? "http",
    method: (o.method as string) ?? "",
    url: (o.url as string) ?? "",
    params: list(o.params, pair),
    path_params: list(o.path_params, pair),
    headers: list(o.headers, pair),
    body: body(o.body),
    auth: auth(o.auth),
    variables: list(o.variables, variable),
    scripts: fill({ before: "", after: "" }, o.scripts),
    tests: list(o.tests, assertion),
    options: fill(optionDefaults, o.options),
    stream: fill({ subprotocols: [], reconnect: false, max_reconnects: null, last_event_id: "", messages: [], legacy_graphql: false, subscription_url: "" }, o.stream),
    grpc: fill({ protos: [], includes: [], method: "", message: "" }, o.grpc),
    examples: list(o.examples, (e) => ({ name: (e.name as string) ?? "", status: (e.status as number) ?? 200, headers: list(e.headers, pair), body: (e.body as string) ?? "" })),
  };
}
export function toFolder(v: unknown): Folder {
  const o = (v ?? {}) as Loose;
  return {
    id: (o.id as string) ?? "",
    name: (o.name as string) ?? "",
    description: (o.description as string) ?? "",
    order: (o.order as number) ?? 0,
    headers: list(o.headers, pair),
    auth: auth(o.auth),
    variables: list(o.variables, variable),
    scripts: fill({ before: "", after: "" }, o.scripts),
    tests: list(o.tests, assertion),
  };
}
const toItem = (v: unknown): Item => ((v as Loose).node === "folder" ? { node: "folder", ...toFolder(v) } : { node: "request", ...toRequest(v) });
export const toEnvironment = (v: unknown): Environment => {
  const e = fill<Environment>({ id: "", name: "", kind: "custom", variables: [] }, v);
  return { ...e, variables: e.variables.map(variable) };
};
export const toMock = (v: unknown): Mock => {
  const m = fill<Mock>({ id: "", name: "", port: 0, lan: false, cors: false, routes: [] }, v);
  return { ...m, routes: m.routes.map((r) => ({ ...fill({ method: "GET", path: "/", disabled: false, responses: [] }, r), responses: list(r.responses, mockResponse) })) };
};
export const mockResponse = (v: unknown = {}) => {
  const r = fill<Mock["routes"][number]["responses"][number]>({ when: [], status: 200, headers: [], body: "", delay_ms: 0 }, v);
  return { ...r, headers: r.headers.map(pair), when: r.when.map((w) => fill({ part: "query" as const, name: "", op: "equals" as const, value: "" }, w)) };
};
export const toManifest = (v: unknown): Manifest => {
  const m = fill<Manifest>({ format: "bakuapi/1", id: "", name: "", description: "", variables: [], options: optionDefaults }, v);
  return { ...m, variables: m.variables.map(variable), options: fill(optionDefaults, m.options) };
};
export function toWorkspace(v: Workspace): Workspace {
  return {
    ...v,
    manifest: { ...v.manifest, item: toManifest(v.manifest.item) },
    nodes: v.nodes.map((n) => ({ ...n, item: toItem(n.item) })),
    environments: v.environments.map((d) => ({ ...d, item: toEnvironment(d.item) })).sort((a, b) => a.item.name.localeCompare(b.item.name)),
    mocks: v.mocks.map((d) => ({ ...d, item: toMock(d.item) })).sort((a, b) => a.item.name.localeCompare(b.item.name)),
  };
}
export const toChanged = (c: Changed): Changed => ({ ...c, workspace: toWorkspace(c.workspace) });

export const KINDS: { value: RequestKind; label: string }[] = [
  { value: "http", label: "HTTP" },
  { value: "graphql", label: "GraphQL" },
  { value: "websocket", label: "WebSocket" },
  { value: "sse", label: "Server-Sent Events" },
  { value: "grpc", label: "gRPC" },
];
export const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

export function newRequest(kind: RequestKind = "http"): Request {
  const r = toRequest({ kind, name: `New ${KINDS.find((k) => k.value === kind)?.label ?? ""} request`.replace("Server-Sent Events", "SSE") });
  if (kind === "http" || kind === "sse") r.method = "GET";
  if (kind === "graphql") {
    r.method = "POST";
    r.body = newBody("graphql");
  }
  return r;
}

/** Whether the connection stays open instead of giving one response. */
export function isStream(r: Request): boolean {
  if (r.kind !== "graphql") return r.kind !== "http";
  if (r.body.type !== "graphql") return false;
  const text = r.body.query.replace(/#.*/g, "").replace(/"""[\s\S]*?"""/g, "");
  const ops = [...text.matchAll(/(?:^|[}\s])(query|mutation|subscription)\b\s*([_A-Za-z]\w*)?/g)];
  const chosen = r.body.operation ? ops.find((o) => o[2] === (r.body as { operation: string }).operation) : ops[0];
  return chosen?.[1] === "subscription";
}
/** Requests that usually change something on the server. */
export function changesData(r: Request): boolean {
  if (r.kind === "http") return !["GET", "HEAD", "OPTIONS", ""].includes(r.method.toUpperCase());
  if (r.kind === "graphql") return r.body.type === "graphql" && /(^|[}\s])mutation\b/.test(r.body.query);
  return r.kind === "grpc" || r.kind === "websocket";
}

// ---- The URL bar shows the address together with the enabled query parameters.

/** The position of the first `?` or `#` outside of `{{ }}`. */
function cutAt(url: string, chars: string): number {
  let inside = false;
  for (let i = 0; i < url.length; i++) {
    if (url.startsWith("{{", i)) inside = true;
    else if (url.startsWith("}}", i)) inside = false;
    else if (!inside && chars.includes(url[i]!)) return i;
  }
  return -1;
}
export function joinUrl(r: Pick<Request, "url" | "params">): string {
  const query = r.params
    .filter((p) => p.enabled && (p.name || p.value))
    .map((p) => (p.value ? `${p.name}=${p.value}` : p.name))
    .join("&");
  if (!query) return r.url;
  const hash = cutAt(r.url, "#");
  const [base, fragment] = hash < 0 ? [r.url, ""] : [r.url.slice(0, hash), r.url.slice(hash)];
  return `${base}${cutAt(base, "?") < 0 ? "?" : /[?&]$/.test(base) ? "" : "&"}${query}${fragment}`;
}
/** Takes the text of the URL bar apart. Disabled parameters and descriptions are kept. */
export function splitUrl(text: string, params: Pair[]): Pick<Request, "url" | "params"> {
  const hash = cutAt(text, "#");
  const fragment = hash < 0 ? "" : text.slice(hash);
  const main = hash < 0 ? text : text.slice(0, hash);
  const q = cutAt(main, "?");
  const typed =
    q < 0
      ? []
      : main
          .slice(q + 1)
          .split("&")
          .filter(Boolean)
          .map((p) => {
            const eq = cutAt(p, "=");
            return eq < 0 ? { name: p, value: "" } : { name: p.slice(0, eq), value: p.slice(eq + 1) };
          });
  const next: Pair[] = [];
  const shown = (p: Pair) => p.enabled && Boolean(p.name || p.value);
  let i = 0;
  for (const p of params) {
    if (!shown(p)) next.push(p);
    else if (i < typed.length) next.push({ ...p, ...typed[i++]! });
  }
  next.push(...typed.slice(i).map(pair));
  return { url: (q < 0 ? main : main.slice(0, q)) + fragment, params: next };
}

/** One row for each `:name` in the path. Values of names that are still there are kept. */
export function pathParams(url: string, old: Pair[]): Pair[] {
  const end = cutAt(url, "?#");
  const names = [...(end < 0 ? url : url.slice(0, end)).matchAll(/\/:([A-Za-z_][\w-]*)/g)].map((m) => m[1]!);
  const next = [...new Set(names)].map((name) => old.find((p) => p.name === name) ?? pair({ name }));
  return next.length === old.length && next.every((p, i) => p === old[i]) ? old : next;
}

export const isSecretSet = (f: SecretField) => typeof f !== "string" || f !== "";

/** Same rule as in the backend: names that usually carry a credential. */
export function isSensitive(name: string): boolean {
  const n = name.replace(/[^A-Za-z0-9]/g, "").toLowerCase();
  return n === "auth" || n === "xauth" || ["authorization", "cookie", "token", "secret", "password", "passwd", "apikey", "credential", "signature", "session", "privatekey"].some((k) => n.includes(k));
}
