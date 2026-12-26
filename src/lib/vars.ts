import type { Folder, Node, Variable, Workspace } from "./types";

export const TOKEN = /(\\?)\{\{\s*([$\w][\w.-]*)\s*\}\}/g;

export interface Known {
  name: string;
  source: string;
  value: string;
  secret: boolean;
}
/** The folders above an item, collection first. */
export function folders(w: Workspace, parent: string | null): Folder[] {
  const byId = new Map(w.nodes.map((n) => [n.item.id, n]));
  const out: Folder[] = [];
  for (let n: Node | undefined = parent ? byId.get(parent) : undefined; n && out.length < 100; n = n.parent ? byId.get(n.parent) : undefined) if (n.item.node === "folder") out.unshift(n.item);
  return out;
}
/** Everything a request at this place can use. Same order of strength as the engine, which decides in the end. */
export function known(w: Workspace, environment: string | null, parent: string | null, own: Variable[], globals: Variable[], script: Record<string, string>, dynamic: [string, string][]): Map<string, Known> {
  const out = new Map<string, Known>();
  const add = (source: string, list: Variable[]) => {
    for (const v of list) if (v.enabled && v.name && !out.has(v.name)) out.set(v.name, { name: v.name, source, value: v.secret ? "" : v.value, secret: v.secret });
  };
  for (const [name, value] of Object.entries(script)) out.set(name, { name, source: "Script", value, secret: false });
  const path = folders(w, parent);
  const env = w.environments.find((e) => e.item.id === environment)?.item;
  add("Request", own);
  for (const f of path.slice(1).reverse()) add(`Folder ${f.name}`, f.variables);
  if (env) add(`Environment ${env.name}`, env.variables);
  if (path[0]) add(`Collection ${path[0].name}`, path[0].variables);
  add("Workspace", w.manifest.item.variables);
  add("Global", globals);
  for (const [name, text] of dynamic) out.set(name, { name, source: "Dynamic", value: text, secret: false });
  return out;
}
export interface Piece {
  text: string;
  variable?: string;
}
export function pieces(text: string): Piece[] {
  const out: Piece[] = [];
  let at = 0;
  for (const m of text.matchAll(TOKEN)) {
    if (m[1]) continue;
    if (m.index > at) out.push({ text: text.slice(at, m.index) });
    out.push({ text: m[0], variable: m[2]! });
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push({ text: text.slice(at) });
  return out;
}
