import type { Info, Settings } from "@/lib/types";

export const settings: Settings = { theme: "dark", font_size: 13, word_wrap: true, timeout_ms: 30000, connect_timeout_ms: 10000, follow_redirects: true, max_redirects: 10, memory_limit_mb: 5, body_limit_mb: 1024, proxy: { mode: "system" }, insecure_hosts: [], authorities: [], history_limit: 1000, confirm_production: true, shortcuts: {} };
export const info: Info = { version: "0.1.0", os: "macos", data_dir: "/data", settings, layout: null, workspaces: [{ id: "w", path: "/ws", name: "Shop" }], dynamic: [["$uuid", "Random UUID"]], languages: [{ id: "curl", label: "cURL" }] };
/** In the form of the backend, without defaults. */
export const raw = () => ({
  id: "w",
  path: "/ws",
  manifest: { item: { format: "bakuapi/1", id: "w", name: "Shop" }, revision: "m1" },
  nodes: [
    { item: { node: "folder", id: "c", name: "Orders", order: 1 }, parent: null, revision: "c1" },
    { item: { node: "request", id: "r", name: "List orders", order: 1, kind: "http", method: "GET", url: "{{base}}/orders", params: [{ name: "page", value: "1" }] }, parent: "c", revision: "r1" },
    { item: { node: "request", id: "d", name: "Delete order", order: 2, kind: "http", method: "DELETE", url: "{{base}}/orders/1" }, parent: "c", revision: "d1" },
  ] as { item: Record<string, unknown>; parent: string | null; revision: string }[],
  environments: [{ item: { id: "e", name: "Live", kind: "production", variables: [{ name: "base", value: "https://h" }] }, revision: "e1" }],
  mocks: [],
  specs: [],
  problems: [],
  favorites: [],

});
export const response = (body = "{}") => ({
  id: "resp",
  response: { url: "https://h/orders", status: 200, status_text: "OK", version: "HTTP/2", headers: [["content-type", "application/json"]], cookies: [], hops: [], timing: { dns: 1, connect: 2, tls: null, first_byte: 10, download: 1, total: 14, connections: 1, notes: { tls: "The connection is not encrypted" } }, transferred: body.length, size: body.length, header_size: 30, kind: "json", content_type: "application/json", incomplete: null, remote: "1.2.3.4:443", tls: null, sent: { method: "GET", url: "https://h/orders", headers: [], body: "" }, warnings: [] },
  tests: [{ name: "Status equals 200", source: "Request", passed: true, message: "" }],
  logs: [],
  script_error: null,
  used: [],
});
