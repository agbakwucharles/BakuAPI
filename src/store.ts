import type { ReactNode } from "react";
import { create } from "zustand";
import { call, on, toAppError } from "./lib/api";
import { changesData, isStream, newRequest, toChanged, toEnvironment, toFolder, toManifest, toMock, toRequest, toWorkspace, variable } from "./lib/model";
import type { AppError, Changed, Draft, Environment, Folder, GrpcService, Info, Item, Manifest, Mock, MockEntry, Plan, Request, RequestKind, RunResult, Sent, Settings, StreamEvent, StreamItem, StreamState, Variable, Workspace } from "./lib/types";

export type Section = "workspaces" | "collections" | "environments" | "history" | "mocks" | "docs" | "monitors";

interface DocTab<T extends string, D> {
  id: string;
  type: T;
  /** Null while it has never been saved */
  item: string | null;
  draft: D;
  /** JSON of the saved state, to see whether something changed */
  base: string;
  revision: string | null;
}
export type RequestTab = DocTab<"request", Request> & { parent: string | null };
export type FolderTab = DocTab<"folder", Folder> & { parent: string | null };
export type EnvironmentTab = DocTab<"environment", Environment>;
export type MockTab = DocTab<"mock", Mock>;
export type GlobalsTab = DocTab<"globals", Variable[]>;
export type WorkspaceTab = DocTab<"workspace", Manifest>;
export type EditTab = RequestTab | FolderTab | EnvironmentTab | MockTab | GlobalsTab | WorkspaceTab;
/** Views without anything to save. `item` says what they show. */
export interface ViewTab {
  id: string;
  type: "spec" | "observed" | "runner" | "report" | "monitors" | "settings";
  item: string;
}
export type Tab = EditTab | ViewTab;

export interface LiveStream {
  state: StreamState;
  detail: string;
  running: boolean;
  items: StreamItem[];
  /** Older items that were removed to keep the list bounded */
  dropped: number;
}
export interface Live {
  /** Id of the running request, schema query or run */
  busy?: string;
  startedAt?: number;
  sent?: Sent;
  error?: AppError;
  stream?: LiveStream;
  services?: GrpcService[];
  schema?: unknown;
  results?: RunResult[];
  planned?: number;
  log?: MockEntry[];
}

export type Dialog =
  | { type: "confirm"; title: string; text: ReactNode; action: string; danger?: boolean; done: (ok: boolean) => void }
  | { type: "prompt"; title: string; label: string; value: string; action: string; done: (v: string | null) => void }
  | { type: "scripts"; scripts: [string, string][]; done: (choice: "allow" | "skip" | null) => void }
  | { type: "save"; tab: string; name: string; done: (v: { name: string; parent: string } | null) => void }
  | { type: "import"; text?: string }
  | { type: "code"; tab: string }
  | { type: "preview"; tab: string }
  | { type: "workspace" };

/** Unchanged tabs are read from their files again, so only changes are kept. */
export interface SavedTab {
  id: string;
  type: Tab["type"];
  item: string | null;
  parent?: string | null;
  revision?: string | null;
  draft?: unknown;
}
export interface Layout {
  section: Section;
  sidebar: boolean;
  /** Side by side or below each other */
  split: "horizontal" | "vertical";
  sizes: Record<string, Record<string, number>>;
  workspace: string | null;
  open: Record<string, { tabs: SavedTab[]; active: string | null; environment: string | null; collapsed: string[] }>;
}

interface State {
  info: Info | null;
  failed: AppError | null;
  settings: Settings | null;
  workspace: Workspace | null;
  environment: string | null;
  globals: Variable[];
  scriptVariables: Record<string, string>;
  tabs: Tab[];
  active: string | null;
  collapsed: string[];
  layout: Layout;
  live: Record<string, Live>;
  /** Id → address */
  mocks: Record<string, string>;
  dialog: Dialog | null;
  toasts: { id: number; tone: "ok" | "bad"; text: string; hint?: string | null }[];
  /** Raised when something else than the visible page changes these lists */
  historyVersion: number;
  runsVersion: number;
  monitorsVersion: number;
}
const layout: Layout = { section: "collections", sidebar: true, split: "vertical", sizes: {}, workspace: null, open: {} };
export const useApp = create<State>()(() => ({
  info: null,
  failed: null,
  settings: null,
  workspace: null,
  environment: null,
  globals: [],
  scriptVariables: {},
  tabs: [],
  active: null,
  collapsed: [],
  layout,
  live: {},
  mocks: {},
  dialog: null,
  toasts: [],
  historyVersion: 0,
  runsVersion: 0,
  monitorsVersion: 0,
}));
const set = useApp.setState;
const get = useApp.getState;
const uid = () => crypto.randomUUID();
export const MAX_ITEMS = 2000;

// ---- Messages and dialogs

let toastId = 0;
export function toast(text: string, tone: "ok" | "bad" = "ok", hint?: string | null) {
  const id = ++toastId;
  set((s) => ({ toasts: [...s.toasts.slice(-3), { id, tone, text, hint }] }));
  setTimeout(() => dismiss(id), tone === "bad" ? 9000 : 3500);
}
export const dismiss = (id: number) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
export function report(e: unknown) {
  const x = toAppError(e);
  if (x.kind !== "cancelled") toast(x.message, "bad", x.hint);
}
/** Runs something and shows what went wrong. Returns undefined then. */
export async function attempt<T>(f: () => Promise<T>): Promise<T | undefined> {
  try {
    return await f();
  } catch (e) {
    report(e);
    return undefined;
  }
}
function ask<T>(make: (done: (v: T) => void) => Dialog): Promise<T> {
  return new Promise((resolve) =>
    set({
      dialog: make((v) => {
        set({ dialog: null });
        resolve(v);
      }),
    }),
  );
}
export const confirm = (title: string, text: ReactNode, action: string, danger = true) => ask<boolean>((done) => ({ type: "confirm", title, text, action, danger, done }));
export const prompt = (title: string, label: string, value = "", action = "Save") => ask<string | null>((done) => ({ type: "prompt", title, label, value, action, done }));
export const openDialog = (dialog: Dialog | null) => set({ dialog });

// ---- Layout

const keep = (t: Tab): SavedTab => (isEdit(t) && (t.item === null || isDirty(t)) ? { id: t.id, type: t.type, item: t.item, parent: "parent" in t ? t.parent : null, revision: t.revision, draft: t.draft } : { id: t.id, type: t.type, item: t.item });
function restore(w: Workspace, s: SavedTab): Tab | null {
  if (s.type === "spec" || s.type === "observed" || s.type === "runner" || s.type === "report" || s.type === "monitors" || s.type === "settings") return { id: s.id, type: s.type, item: s.item ?? "" };
  const disk = s.item === null ? null : docTab(w, s.type, s.item);
  if (!s.draft) return disk && { ...disk, id: s.id };
  const read = { request: toRequest, folder: toFolder, environment: toEnvironment, mock: toMock, workspace: toManifest, globals: (v: unknown) => (v as unknown[]).map(variable) }[s.type];
  const draft = read(s.draft);
  // The old revision stays, so a file that changed in the meantime is noticed when saving.
  return (disk ? { ...disk, id: s.id, draft, revision: s.revision ?? null } : { id: s.id, type: s.type, item: null, parent: s.parent ?? null, draft, base: "", revision: null }) as Tab;
}

let saving: ReturnType<typeof setTimeout> | undefined;
function currentLayout(): Layout {
  const s = get();
  if (!s.workspace) return s.layout;
  return { ...s.layout, workspace: s.workspace.id, open: { ...s.layout.open, [s.workspace.id]: { tabs: s.tabs.map(keep), active: s.active, environment: s.environment, collapsed: s.collapsed } } };
}
export async function saveLayout() {
  clearTimeout(saving);
  saving = undefined;
  // The backend removes credentials from unsaved tabs before it stores them.
  await call("layout_save", { layout: currentLayout() }).catch(() => undefined);
}
useApp.subscribe((s, p) => {
  if (!s.info || (s.tabs === p.tabs && s.active === p.active && s.environment === p.environment && s.layout === p.layout && s.collapsed === p.collapsed)) return;
  clearTimeout(saving);
  saving = setTimeout(() => void saveLayout(), 800);
});
export const setLayout = (l: Partial<Layout>) => set((s) => ({ layout: { ...s.layout, ...l } }));
export const setSize = (id: string, sizes: Record<string, number>) => setLayout({ sizes: { ...get().layout.sizes, [id]: sizes } });
export const openSection = (section: Section) => setLayout(get().layout.section === section && get().layout.sidebar ? { sidebar: false } : { section, sidebar: true });

// ---- Tabs

export const isEdit = (t: Tab): t is EditTab => "draft" in t;
export const isDirty = (t: Tab) => isEdit(t) && t.base !== JSON.stringify(t.draft);
export const setActive = (active: string) => set({ active });
export const setLive = (id: string, l: Partial<Live>) => set((s) => ({ live: { ...s.live, [id]: { ...s.live[id], ...l } } }));

export function addTab(t: Tab) {
  set((s) => {
    const at = s.tabs.findIndex((x) => x.id === s.active);
    const tabs = [...s.tabs];
    tabs.splice(at < 0 ? tabs.length : at + 1, 0, t);
    return { tabs, active: t.id };
  });
}
/** Changes the draft of a tab. */
export function edit<T extends EditTab>(id: string, change: (d: T["draft"]) => T["draft"]) {
  set((s) => ({ tabs: s.tabs.map((t) => (t.id === id && isEdit(t) ? ({ ...t, draft: change(t.draft) } as Tab) : t)) }));
}
function focus(type: Tab["type"], item: string): boolean {
  const t = get().tabs.find((t) => t.type === type && t.item === item);
  if (t) set({ active: t.id });
  return Boolean(t);
}
export function openView(type: ViewTab["type"], item = "") {
  if (!focus(type, item)) addTab({ id: uid(), type, item });
}
function docTab(w: Workspace, type: EditTab["type"], item: string): EditTab | null {
  const make = (draft: unknown, revision: string, parent: string | null = null) => ({ id: uid(), type, item, draft, base: JSON.stringify(draft), revision, parent }) as EditTab;
  if (type === "globals") return make(get().globals, "");
  if (type === "workspace") return make(w.manifest.item, w.manifest.revision);
  if (type === "environment" || type === "mock") {
    const d = (type === "mock" ? w.mocks : w.environments).find((d) => d.item.id === item);
    return d ? make(d.item, d.revision) : null;
  }
  const n = w.nodes.find((n) => n.item.id === item);
  if (n?.item.node !== type) return null;
  const { node: _, ...draft } = n.item;
  return make(draft, n.revision, n.parent);
}
export function openDoc(type: EditTab["type"], item: string) {
  const w = get().workspace;
  if (!w || focus(type, item)) return;
  const t = docTab(w, type, item);
  if (t) addTab(t);
}
export const openItem = (i: Item) => openDoc(i.node, i.id);
/** `fresh` requests can be closed without a question until they are changed. */
export function openRequest(draft: Request, parent: string | null = null, fresh = false) {
  const r = { ...draft, id: draft.id || uid().replaceAll("-", "").slice(0, 16) };
  addTab({ id: uid(), type: "request", item: null, parent, draft: r, base: fresh ? JSON.stringify(r) : "", revision: null });
}
export const createRequest = (kind: RequestKind = "http", parent: string | null = null) => openRequest(newRequest(kind), parent, true);
export function openEnvironment(draft: Environment) {
  addTab({ id: uid(), type: "environment", item: null, draft, base: "", revision: null });
}
export function openMock(draft: Mock) {
  addTab({ id: uid(), type: "mock", item: null, draft, base: "", revision: null });
}
export async function closeTabs(ids: string[]) {
  for (const id of ids) {
    const t = get().tabs.find((t) => t.id === id);
    if (!t) continue;
    if (isDirty(t)) {
      set({ active: id });
      if (!(await confirm("Close without saving?", `The changes in "${tabTitle(t)}" are lost.`, "Discard changes"))) return;
    }
    const live = get().live[id];
    if (live?.busy) void call("cancel", { id: live.busy }).catch(() => undefined);
    if (live?.stream?.running) void call("stream_close", { id }).catch(() => undefined);
    set((s) => {
      const at = s.tabs.findIndex((t) => t.id === id);
      const tabs = s.tabs.filter((t) => t.id !== id);
      const { [id]: _, ...rest } = s.live;
      return { tabs, live: rest, active: s.active === id ? (tabs[Math.min(at, tabs.length - 1)]?.id ?? null) : s.active };
    });
  }
}
export function stepTab(by: number) {
  const { tabs, active } = get();
  const next = tabs[(tabs.findIndex((t) => t.id === active) + by + tabs.length) % tabs.length];
  if (next) set({ active: next.id });
}
export function moveTab(id: string, before: string | null) {
  set((s) => {
    const t = s.tabs.find((t) => t.id === id);
    if (!t || id === before) return s;
    const tabs = s.tabs.filter((t) => t.id !== id);
    tabs.splice(before ? tabs.findIndex((t) => t.id === before) : tabs.length, 0, t);
    return { tabs };
  });
}
export function itemLabel(w: Workspace | null, id: string): string {
  const names: string[] = [];
  for (let n = w?.nodes.find((n) => n.item.id === id); n; n = w?.nodes.find((x) => x.item.id === n?.parent)) names.unshift(n.item.name);
  return names.join(" / ");
}
export function tabTitle(t: Tab): string {
  switch (t.type) {
    case "request":
    case "folder":
    case "environment":
    case "mock":
      return t.draft.name || "Untitled";
    case "globals":
      return "Global variables";
    case "workspace":
      return "Workspace settings";
    case "spec":
      return t.item;
    case "observed":
      return `${itemLabel(get().workspace, t.item)} (docs)`;
    case "runner":
      return `Run ${itemLabel(get().workspace, t.item)}`;
    case "report":
      return "Run report";
    case "monitors":
      return "Monitoring";
    case "settings":
      return "Settings";
  }
}

// ---- Workspaces

const without = (json: string) => {
  const o = JSON.parse(json) as { order?: number };
  return JSON.stringify({ ...o, order: 0 });
};
/** Takes over new file contents. Tabs with changes of the user keep them, `saved` is up to date. */
function apply(w: Workspace, saved?: { tab: string; id: string; sent: string }) {
  set((s) => {
    if (s.workspace && s.workspace.id !== w.id) return s;
    const tabs = s.tabs.flatMap((t): Tab[] => {
      if (saved?.tab === t.id && isEdit(t)) {
        const disk = docTab(w, t.type, saved.id);
        if (!disk) return [t];
        // Typing may have gone on while the file was written.
        const typed = JSON.stringify(t.draft) !== saved.sent;
        return [{ ...disk, id: t.id, ...(typed ? { draft: { ...t.draft, id: saved.id } } : {}) } as Tab];
      }
      if (!isEdit(t) || t.item === null || t.type === "globals") return t.type === "observed" || t.type === "runner" ? (w.nodes.some((n) => n.item.id === t.item) ? [t] : []) : [t];
      const disk = docTab(w, t.type, t.item);
      if (!disk) return isDirty(t) ? [{ ...t, item: null, base: "", revision: null } as Tab] : [];
      if (!isDirty(t)) return disk.revision === t.revision && (disk as RequestTab).parent === (t as RequestTab).parent ? [t] : [{ ...disk, id: t.id } as Tab];
      const place = "parent" in disk ? { parent: disk.parent } : {};
      // Moving an item only changes its position, which is no conflict with the user's changes.
      if (disk.revision !== t.revision && without(disk.base) === without(t.base)) return [{ ...t, ...place, base: disk.base, revision: disk.revision, draft: { ...t.draft, order: (disk.draft as Request).order } } as Tab];
      return [{ ...t, ...place } as Tab];
    });
    return { workspace: w, tabs, active: tabs.some((t) => t.id === s.active) ? s.active : (tabs.at(-1)?.id ?? null), environment: w.environments.some((e) => e.item.id === s.environment) ? s.environment : null };
  });
}
function show(w: Workspace) {
  const old = currentLayout();
  const mine = old.open[w.id];
  set({ layout: { ...old, workspace: w.id }, workspace: null, tabs: [], active: null, live: {}, environment: null, collapsed: [] });
  const tabs = (mine?.tabs ?? []).flatMap((t) => {
    try {
      return restore(w, t) ?? [];
    } catch {
      return []; // Written by another version
    }
  });
  set({ tabs, active: mine?.active ?? null, environment: mine?.environment ?? null, collapsed: mine?.collapsed ?? [] });
  apply(w);
  void refreshSession();
}
async function closeStreams() {
  const { live } = get();
  for (const [id, l] of Object.entries(live)) {
    if (l.busy) await call("cancel", { id: l.busy }).catch(() => undefined);
    if (l.stream?.running) await call("stream_close", { id }).catch(() => undefined);
  }
}
async function enter(load: () => Promise<Workspace>): Promise<boolean> {
  const w = await attempt(load);
  if (!w) return false;
  if (get().workspace?.id !== w.id) await closeStreams();
  show(toWorkspace(w));
  await listWorkspaces();
  return true;
}
export const loadWorkspace = (id: string) => enter(() => call<Workspace>("workspace_load", { id }));
export const openFolder = (folder: string) => enter(() => call<Workspace>("workspace_open", { folder }));
export const createWorkspace = (name: string, folder: string | null) => enter(() => call<Workspace>("workspace_create", { name, folder }));
export async function listWorkspaces() {
  const workspaces = await attempt(() => call<Info["workspaces"]>("workspaces_list"));
  if (workspaces) set((s) => ({ info: s.info && { ...s.info, workspaces } }));
}
export async function removeWorkspace(id: string, remove: boolean) {
  const ok = await attempt(async () => {
    await call("workspace_remove", { id, delete: remove });
    return true;
  });
  if (!ok) return;
  if (get().workspace?.id === id) {
    await closeStreams();
    const l = currentLayout();
    const { [id]: _, ...open } = l.open;
    set({ workspace: null, tabs: [], active: null, live: {}, environment: null, layout: { ...l, open, workspace: null } });
  }
  await listWorkspaces();
}
let reloading = false;
/** Picks up changes by Git or an editor. */
export async function reload(quiet = false) {
  const w = get().workspace;
  if (!w || reloading) return;
  reloading = true;
  try {
    apply(toWorkspace(await call<Workspace>("workspace_load", { id: w.id })));
  } catch (e) {
    if (!quiet) report(e);
  } finally {
    reloading = false;
  }
}
/** Runs a command that changes files and shows the result. */
export async function change(cmd: string, args: Record<string, unknown>): Promise<string | undefined> {
  const w = get().workspace;
  if (!w) return undefined;
  return attempt(async () => {
    const c = toChanged(await call<Changed>(cmd, { workspace: w.id, ...args }));
    apply(c.workspace);
    return c.id;
  });
}
export async function setFavorite(id: string, on: boolean) {
  const w = get().workspace;
  if (!w) return;
  set({ workspace: { ...w, favorites: on ? [...w.favorites, id] : w.favorites.filter((f) => f !== id) } });
  await attempt(() => call("favorite_set", { workspace: w.id, id, on }));
}
export async function refreshSession() {
  const { workspace, environment } = get();
  if (!workspace) return;
  const s = await call<{ variables: Record<string, string> }>("session_get", { workspace: workspace.id, environment }).catch(() => null);
  if (s) set({ scriptVariables: s.variables ?? {} });
}
export function setEnvironment(environment: string | null) {
  set({ environment });
  void refreshSession();
}

// ---- Saving

/** Tabs whose scripts were typed here. Typing a script is a decision to run it, importing one is not. */
const typed = new Set<string>();
export const typedScript = (tab: string) => void typed.add(tab);
async function approveTyped(t: EditTab) {
  if (!typed.has(t.id) || !("scripts" in t.draft)) return;
  const codes = [t.draft.scripts.before, t.draft.scripts.after].filter((c) => c.trim());
  if (codes.length) await call("scripts_approve", { codes });
}

export async function save(id: string): Promise<boolean> {
  const { tabs, workspace: w } = get();
  const t = tabs.find((t) => t.id === id);
  if (!w || !t || !isEdit(t)) return false;
  if (t.item !== null && !isDirty(t)) return true;
  const sent = JSON.stringify(t.draft);
  const send = async (revision: string | null) => {
    if (t.type === "globals") {
      await call("globals_save", { variables: t.draft });
      const globals = (await call<Variable[]>("globals_get")).map(variable);
      set((s) => ({ globals, tabs: s.tabs.map((x) => (x.id === id ? { ...t, draft: globals, base: JSON.stringify(globals) } : x)) }));
      return;
    }
    if (t.type === "workspace") {
      const next = toWorkspace(await call<Workspace>("workspace_save", { id: w.id, manifest: t.draft, revision }));
      apply(next, { tab: id, id: "workspace", sent });
      await listWorkspaces();
      return;
    }
    let c: Changed;
    if (t.type === "environment") c = await call("environment_save", { workspace: w.id, environment: t.draft, revision });
    else if (t.type === "mock") c = await call("mock_save", { workspace: w.id, mock: t.draft, revision });
    else c = await call("item_save", { workspace: w.id, item: { node: t.type, ...t.draft }, revision });
    apply(toChanged(c).workspace, { tab: id, id: c.id, sent });
  };
  try {
    await approveTyped(t);
    if (t.type === "request" && t.item === null) {
      const place = await ask<{ name: string; parent: string } | null>((done) => ({ type: "save", tab: id, name: t.draft.name, done }));
      if (!place) return false;
      // The id of the draft is only for this session, so the backend gives it a new one.
      const c = toChanged(await call<Changed>("item_add", { workspace: w.id, parent: place.parent, item: { node: "request", ...t.draft, id: "", name: place.name } }));
      apply(c.workspace, { tab: id, id: c.id, sent });
      return true;
    }
    await send(t.item === null ? null : t.revision);
    return true;
  } catch (e) {
    const x = toAppError(e);
    if (x.kind !== "conflict") {
      report(x);
      return false;
    }
    if (!(await confirm("The file was changed elsewhere", `"${tabTitle(t)}" was changed outside of this tab since you opened it, for example by Git. Saving replaces that version with yours.`, "Overwrite"))) return false;
    return (await attempt(async () => {
      await send(null);
      return true;
    })) ?? false;
  }
}
export async function saveGlobalsQuietly(): Promise<void> {
  const globals = await attempt(() => call<Variable[]>("globals_get"));
  if (globals) set({ globals: globals.map(variable) });
}

// ---- Sending

export function draftOf(t: RequestTab, skip = false): Draft {
  const { workspace, environment } = get();
  return { workspace: workspace?.id ?? "", request: t.draft, parent: t.parent, environment, skip_scripts: skip };
}
export function isProduction(): Environment | null {
  const { workspace, environment } = get();
  const e = workspace?.environments.find((e) => e.item.id === environment)?.item;
  return e?.kind === "production" ? e : null;
}
/** Asks about scripts that nobody on this computer has read yet. Null means the user stopped. */
export async function decideScripts(d: Draft): Promise<"run" | "skip" | null> {
  const scripts = await call<[string, string][]>("scripts_pending", { draft: d });
  if (!scripts.length) return "run";
  const choice = await ask<"allow" | "skip" | null>((done) => ({ type: "scripts", scripts, done }));
  if (choice === "allow") await call("scripts_approve", { codes: scripts.map((s) => s[1]) });
  return choice === "allow" ? "run" : choice;
}
const tabById = (id: string) => get().tabs.find((t): t is RequestTab => t.id === id && t.type === "request");

export async function send(id: string) {
  const t = tabById(id);
  const live = get().live[id];
  if (!t || !get().workspace || live?.busy || live?.stream?.running) return;
  const production = isProduction();
  if (production && get().settings?.confirm_production && changesData(t.draft) && !(await confirm(`Send to production?`, `"${production.name}" is marked as production, and this ${t.draft.kind === "http" ? t.draft.method : t.draft.kind} request can change data there.`, "Send"))) return;
  if (isStream(t.draft)) return connect(id, t);
  const run = uid();
  setLive(id, { busy: run, startedAt: Date.now(), error: undefined });
  try {
    await approveTyped(t);
    const choice = await decideScripts(draftOf(t));
    if (!choice) return;
    const sent = await call<Sent>("send", { id: run, draft: draftOf(t, choice === "skip") });
    if (tabById(id)) setLive(id, { sent, error: undefined, stream: undefined });
  } catch (e) {
    if (tabById(id)) setLive(id, { error: toAppError(e), sent: undefined, stream: undefined });
  } finally {
    if (tabById(id)) setLive(id, { busy: undefined });
    set((s) => ({ historyVersion: s.historyVersion + 1 }));
    void refreshSession();
  }
}
async function connect(id: string, t: RequestTab) {
  const stream: LiveStream = { state: "connecting", detail: "", running: true, items: [], dropped: 0 };
  setLive(id, { stream, error: undefined, sent: undefined });
  try {
    await call("stream_open", { id, draft: draftOf(t) });
  } catch (e) {
    setLive(id, { stream: undefined, error: toAppError(e) });
  }
}
export function stop(id: string) {
  const l = get().live[id];
  if (l?.busy) void call("cancel", { id: l.busy }).catch(() => undefined);
  if (l?.stream?.running) void call("stream_close", { id }).catch(() => undefined);
}
/** Runs a command that can be stopped with the tab's Cancel button. */
export async function busy<T>(id: string, f: (run: string) => Promise<T>): Promise<T | undefined> {
  if (get().live[id]?.busy) return undefined;
  const run = uid();
  setLive(id, { busy: run, startedAt: Date.now() });
  try {
    return await f(run);
  } catch (e) {
    report(e);
    return undefined;
  } finally {
    if (get().tabs.some((t) => t.id === id)) setLive(id, { busy: undefined });
  }
}
export const clearStream = (id: string) => {
  const s = get().live[id]?.stream;
  if (s) setLive(id, { stream: { ...s, items: [], dropped: 0 } });
};
/** Adds events to a list that never grows beyond MAX_ITEMS. */
export function addEvents(s: LiveStream, events: StreamEvent[]): LiveStream {
  const next = { ...s, items: [...s.items] };
  for (const e of events) {
    if (e.type === "state") {
      next.state = e.state;
      next.detail = e.detail;
    } else next.items.push(e);
  }
  const over = next.items.length - MAX_ITEMS;
  if (over > 0) {
    next.items.splice(0, over);
    next.dropped += over;
  }
  return next;
}

// ---- Runs and mock servers

export async function startRun(id: string, root: string, environment: string | null, plan: Plan): Promise<void> {
  const w = get().workspace;
  if (!w) return;
  setLive(id, { results: [], planned: plan.requests.length * Math.max(plan.iterations, plan.data.length, 1) });
  const run = await busy(id, (run) => {
    runs.set(run, id);
    return call<number>("run_start", { id: run, workspace: w.id, root, environment, plan }).finally(() => runs.delete(run));
  });
  set((s) => ({ runsVersion: s.runsVersion + 1 }));
  if (run !== undefined) openView("report", String(run));
}
/** Run → tab */
const runs = new Map<string, string>();

export async function refreshMocks() {
  const list = await call<[string, string][]>("mocks_running").catch(() => null);
  if (list) set({ mocks: Object.fromEntries(list) });
}
export async function startMock(m: Mock): Promise<void> {
  const w = get().workspace;
  if (!w) return;
  let lan = false;
  if (m.lan) {
    lan = await confirm("Open this mock server to the network?", `"${m.name}" is configured to listen on every network interface. Everyone in your network can then reach it and see its responses.`, "Start for the network");
    if (!lan) return;
  }
  await attempt(() => call("mock_start", { workspace: w.id, id: m.id, lanConfirmed: lan }));
  await refreshMocks();
}
export async function stopMock(id: string) {
  await attempt(() => call("mock_stop", { id }));
  await refreshMocks();
}

// ---- Settings and start

const media = () => window.matchMedia("(prefers-color-scheme: dark)");
export const isDark = (s: Settings | null) => (s?.theme === "light" ? false : s?.theme === "dark" ? true : media().matches);
function theme() {
  document.documentElement.classList.toggle("dark", isDark(get().settings));
}
export async function saveSettings(change: Partial<Settings>, proxyPassword?: string): Promise<boolean> {
  const old = get().settings;
  if (!old) return false;
  const settings = { ...old, ...change };
  set({ settings });
  theme();
  try {
    await call("settings_save", { settings, proxyPassword: proxyPassword ?? null });
    return true;
  } catch (e) {
    set({ settings: old });
    theme();
    report(e);
    return false;
  }
}

export async function start() {
  on<{ id: string; events?: StreamEvent[]; ended?: boolean }>("stream", ({ id, events, ended }) => {
    const s = get().live[id]?.stream;
    if (!s) return;
    const next = events ? addEvents(s, events) : s;
    setLive(id, { stream: ended ? { ...next, running: false, state: next.state === "failed" ? "failed" : "closed" } : next });
    if (ended) set((s) => ({ historyVersion: s.historyVersion + 1 }));
  });
  on<{ id: string; results: RunResult[] }>("run", ({ id, results }) => {
    const tab = runs.get(id);
    if (tab) setLive(tab, { results: [...(get().live[tab]?.results ?? []), ...results] });
  });
  on<{ id: string; entries: MockEntry[] }>("mock", ({ id, entries }) => setLive(`mock-${id}`, { log: [...(get().live[`mock-${id}`]?.log ?? []), ...entries].slice(-500) }));
  on("monitor", () => set((s) => ({ monitorsVersion: s.monitorsVersion + 1 })));
  try {
    const info = await call<Info>("app_state");
    const saved = (info.layout ?? {}) as Partial<Layout>;
    set({ info, settings: info.settings, layout: { ...layout, ...saved } });
    theme();
    media().addEventListener("change", theme);
    await Promise.all([saveGlobalsQuietly(), refreshMocks()]);
    const last = info.workspaces.find((w) => w.id === saved.workspace) ?? info.workspaces[0];
    if (last) await loadWorkspace(last.id);
  } catch (e) {
    set({ failed: toAppError(e) });
  }
  window.addEventListener("focus", () => void reload(true));
  window.addEventListener("beforeunload", () => void saveLayout());
}
