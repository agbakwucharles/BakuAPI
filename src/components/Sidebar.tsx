import { Activity, BookOpen, Boxes, CircleStop, Clock, FolderOpen, FolderTree, Globe, Layers, MoreHorizontal, Play, Plus, Search, Server, Settings2, Trash2, Upload } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { call } from "@/lib/api";
import { duration, statusTone, when } from "@/lib/format";
import { toRequest } from "@/lib/model";
import type { EnvironmentKind, HistoryEntry, RunSummary } from "@/lib/types";
import { cn } from "@/lib/utils";
import { attempt, change, confirm, loadWorkspace, openDialog, openDoc, openEnvironment, openFolder, openMock, openRequest, openSection, openView, removeWorkspace, setEnvironment, startMock, stopMock, useApp, type Section } from "@/store";
import { Empty, Rows } from "./common";
import { Collections, exportBundle, KindTag } from "./Tree";
import { Badge, Button, IconButton, Menu, Tip } from "./ui";

export const SECTIONS: { id: Section; label: string; icon: ReactNode }[] = [
  { id: "workspaces", label: "Workspaces", icon: <Boxes /> },
  { id: "collections", label: "Collections", icon: <FolderTree /> },
  { id: "environments", label: "Environments", icon: <Layers /> },
  { id: "history", label: "History", icon: <Clock /> },
  { id: "mocks", label: "Mock servers", icon: <Server /> },
  { id: "docs", label: "API documentation", icon: <BookOpen /> },
  { id: "monitors", label: "Runs and monitoring", icon: <Activity /> },
];

export function Rail() {
  const { section, sidebar } = useApp((s) => s.layout);
  const settings = useApp((s) => s.tabs.find((t) => t.id === s.active)?.type === "settings");
  const item = (label: string, icon: ReactNode, on: boolean, click: () => void) => (
    <Tip key={label} text={label} side="right">
      <button type="button" aria-label={label} aria-pressed={on} onClick={click} className={cn("relative flex h-10 w-full items-center justify-center text-faint hover:text-foreground [&_svg]:size-[18px]", on && "text-foreground")}>
        {on && <span className="absolute inset-y-1.5 left-0 w-0.5 bg-accent" />}
        {icon}
      </button>
    </Tip>
  );
  return (
    <nav aria-label="Main" className="flex w-12 shrink-0 flex-col border-r bg-surface py-1">
      {SECTIONS.map((s) => item(s.label, s.icon, sidebar && section === s.id, () => openSection(s.id)))}
      <span className="flex-1" />
      {item("Settings", <Settings2 />, settings, () => openView("settings"))}
    </nav>
  );
}

const Head = ({ children, actions }: { children: ReactNode; actions?: ReactNode }) => (
  <div className="flex h-9 shrink-0 items-center gap-1 border-b pr-1.5 pl-3">
    <h2 className="flex-1 truncate font-semibold">{children}</h2>
    {actions}
  </div>
);
const Line = ({ active, onClick, children, actions }: { active?: boolean; onClick: () => void; children: ReactNode; actions?: ReactNode }) => (
  <div className={cn("group relative flex min-h-8 items-center hover:bg-raised", active && "bg-raised")}>
    <button type="button" onClick={onClick} className="flex min-w-0 flex-1 items-center gap-2 py-1.5 pr-3 pl-3 text-left">
      {children}
    </button>
    {actions && <span className="absolute inset-y-0 right-0 flex items-center bg-raised pr-1.5 pl-2 opacity-0 group-hover:opacity-100 focus-within:opacity-100 has-[[data-state=open]]:opacity-100">{actions}</span>}
  </div>
);
const More = ({ label }: { label: string }) => (
  <Button variant="ghost" size="sm" className="px-1" aria-label={label}>
    <MoreHorizontal />
  </Button>
);

export async function pickWorkspace() {
  const folder = await attempt(() => call<string | null>("pick_folder"));
  if (folder) await openFolder(folder);
}
function Workspaces() {
  const list = useApp((s) => s.info?.workspaces ?? []);
  const current = useApp((s) => s.workspace?.id);
  return (
    <>
      <Head
        actions={
          <>
            <IconButton label="Open a workspace folder" onClick={() => void pickWorkspace()}>
              <FolderOpen />
            </IconButton>
            <IconButton label="New workspace" onClick={() => openDialog({ type: "workspace" })}>
              <Plus />
            </IconButton>
          </>
        }
      >
        Workspaces
      </Head>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        {list.map((w) => (
          <Line
            key={w.id}
            active={w.id === current}
            onClick={() => void (w.id !== current && loadWorkspace(w.id))}
            actions={
              <Menu
                trigger={More({ label: `Actions for ${w.name}` })}
                items={[
                  ...(w.id === current
                    ? [
                        { label: "Settings", icon: <Settings2 />, onSelect: () => openDoc("workspace", "workspace") },
                        { label: "Export", icon: <Upload />, onSelect: () => void exportBundle(null) },
                      ]
                    : []),
                  {
                    label: "Remove from the list",
                    onSelect: () => void removeWorkspace(w.id, false),
                  },
                  {
                    label: "Delete",
                    icon: <Trash2 />,
                    danger: true,
                    separated: true,
                    onSelect: () =>
                      void confirm(`Delete "${w.name}"?`, `All BakuAPI files in ${w.path} are deleted, together with the stored credentials, history and runs. Other files in the folder stay.`, "Delete workspace").then((ok) => {
                        if (ok) void removeWorkspace(w.id, true);
                      }),
                  },
                ]}
              />
            }
          >
            <span className="min-w-0">
              <span className="block truncate font-medium">{w.name}</span>
              <span className="block truncate text-xs text-faint" title={w.path}>
                {w.path}
              </span>
            </span>
          </Line>
        ))}
      </div>
    </>
  );
}

export const kindTone = (k: EnvironmentKind) => ({ production: "bad", staging: "warn", testing: "neutral", local: "ok", custom: "neutral" })[k] as "bad" | "warn" | "neutral" | "ok";
function Environments() {
  const w = useApp((s) => s.workspace);
  const active = useApp((s) => s.environment);
  return (
    <>
      <Head
        actions={
          <IconButton label="New environment" disabled={!w} onClick={() => openEnvironment({ id: "", name: "New environment", kind: "local", variables: [] })}>
            <Plus />
          </IconButton>
        }
      >
        Environments
      </Head>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        <Line onClick={() => openDoc("globals", "globals")}>
          <Globe className="size-3.5 text-faint" aria-hidden />
          <span className="flex-1">Global variables</span>
          <span className="text-xs text-faint">this computer</span>
        </Line>
        {w && (
          <Line onClick={() => openDoc("workspace", "workspace")}>
            <Boxes className="size-3.5 text-faint" aria-hidden />
            <span>Workspace variables</span>
          </Line>
        )}
        <div className="mx-3 my-1 border-t" />
        {w?.environments.map(({ item: e }) => (
          <Line
            key={e.id}
            onClick={() => openDoc("environment", e.id)}
            actions={
              <>
                <Button size="sm" variant="ghost" onClick={() => setEnvironment(active === e.id ? null : e.id)}>
                  {active === e.id ? "Deactivate" : "Use"}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  className="px-1"
                  aria-label={`Delete ${e.name}`}
                  onClick={() =>
                    void confirm(`Delete "${e.name}"?`, "Its variables and their stored secret values are deleted.", "Delete").then((ok) => {
                      if (ok) void change("environment_delete", { id: e.id });
                    })
                  }
                >
                  <Trash2 />
                </Button>
              </>
            }
          >
            <span className={cn("size-2 shrink-0 rounded-full border border-strong", active === e.id && "border-ok bg-ok")} aria-label={active === e.id ? "Active" : undefined} />
            <span className="min-w-0 flex-1 truncate">{e.name}</span>
            {e.kind !== "custom" && <Badge tone={kindTone(e.kind)}>{e.kind}</Badge>}
          </Line>
        ))}
        {w && !w.environments.length && <p className="px-3 py-2 text-xs text-faint">An environment holds the values that differ between your computer, staging and production.</p>}
      </div>
    </>
  );
}

function History() {
  const w = useApp((s) => s.workspace);
  const version = useApp((s) => s.historyVersion);
  const [query, setQuery] = useState("");
  const [list, setList] = useState<HistoryEntry[]>([]);
  const [more, setMore] = useState(false);
  const id = w?.id;
  useEffect(() => {
    if (!id) return;
    let on = true;
    const t = setTimeout(() => {
      void attempt(() => call<HistoryEntry[]>("history_list", { workspace: id, search: query, before: null })).then((l) => {
        if (!on || !l) return;
        setList(l);
        setMore(l.length >= 200);
      });
    }, 120);
    return () => {
      on = false;
      clearTimeout(t);
    };
  }, [id, query, version]);
  const open = (e: HistoryEntry) =>
    attempt(async () => {
      const r = toRequest(await call("history_request", { id: e.id }));
      const n = w?.nodes.find((n) => n.item.id === e.item);
      // History has no credentials. If the request still exists, its settings are used again.
      const same = n?.item.node === "request" && n.item.auth.type === r.auth.type;
      openRequest({ ...r, id: "", name: r.name || e.url, ...(same && n.item.node === "request" ? { id: n.item.id, auth: n.item.auth } : {}) }, n?.parent ?? null);
    });
  return (
    <>
      <Head
        actions={
          <IconButton
            label="Clear history"
            disabled={!list.length}
            onClick={() =>
              void confirm("Clear the history of this workspace?", "All entries are deleted from this computer.", "Clear").then(async (ok) => {
                if (!ok || !id) return;
                await attempt(() => call("history_delete", { workspace: id, id: null }));
                setList([]);
              })
            }
          >
            <Trash2 />
          </IconButton>
        }
      >
        History
      </Head>
      <div className="border-b px-2 py-1.5">
        <div className="flex h-7 items-center gap-1.5 rounded border border-border bg-background px-2">
          <Search className="size-3.5 text-faint" aria-hidden />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="URL or name" aria-label="Search history" className="w-full bg-transparent outline-none placeholder:text-faint" />
        </div>
      </div>
      {list.length === 0 ? (
        <Empty icon={<Clock />} title={query ? "Nothing found" : "No requests sent yet"} />
      ) : (
        <Rows
          label="History"
          items={list}
          height={44}
          render={(e) => (
            <button type="button" onClick={() => void open(e)} className="flex h-11 w-full items-center gap-2 px-2 text-left hover:bg-raised" title={e.error ?? e.url}>
              <KindTag item={{ kind: "http", method: e.method }} />
              <span className="min-w-0 flex-1">
                <span className="block truncate">{e.url}</span>
                <span className="block truncate text-xs text-faint">
                  {when(e.at)}
                  {e.environment && ` · ${e.environment}`}
                  {e.ms !== null && ` · ${duration(e.ms)}`}
                </span>
              </span>
              <span className={cn("font-mono text-xs", e.status ? statusTone(e.status) : "text-bad")}>{e.status ?? "failed"}</span>
            </button>
          )}
        />
      )}
      {more && (
        <Button
          variant="ghost"
          className="m-1"
          onClick={() =>
            void attempt(async () => {
              const l = await call<HistoryEntry[]>("history_list", { workspace: id, search: query, before: list.at(-1)?.id });
              setList([...list, ...l]);
              setMore(l.length >= 200);
            })
          }
        >
          Show older entries
        </Button>
      )}
    </>
  );
}

function Mocks() {
  const w = useApp((s) => s.workspace);
  const running = useApp((s) => s.mocks);
  return (
    <>
      <Head
        actions={
          <IconButton label="New mock server" disabled={!w} onClick={() => openMock({ id: "", name: "New mock server", port: 0, lan: false, cors: false, routes: [] })}>
            <Plus />
          </IconButton>
        }
      >
        Mock servers
      </Head>
      {w?.mocks.length ? (
        <div className="min-h-0 flex-1 overflow-y-auto py-1">
          {w.mocks.map(({ item: m }) => (
            <Line
              key={m.id}
              onClick={() => openDoc("mock", m.id)}
              actions={
                <Button variant="ghost" size="sm" className="px-1" aria-label={running[m.id] ? `Stop ${m.name}` : `Start ${m.name}`} onClick={() => void (running[m.id] ? stopMock(m.id) : startMock(m))}>
                  {running[m.id] ? <CircleStop /> : <Play />}
                </Button>
              }
            >
              <span className={cn("size-2 shrink-0 rounded-full border border-strong", running[m.id] && "border-ok bg-ok")} />
              <span className="min-w-0 flex-1">
                <span className="block truncate">{m.name}</span>
                {running[m.id] && <span className="block truncate font-mono text-xs text-faint">http://{running[m.id]}</span>}
              </span>
            </Line>
          ))}
        </div>
      ) : (
        <Empty icon={<Server />} title="No mock servers yet">
          <p>A mock server answers on this computer with responses you define or saved as examples.</p>
        </Empty>
      )}
    </>
  );
}

function Docs() {
  const w = useApp((s) => s.workspace);
  const collections = w?.nodes.filter((n) => n.parent === null) ?? [];
  return (
    <>
      <Head
        actions={
          <IconButton label="Import a specification" disabled={!w} onClick={() => openDialog({ type: "import" })}>
            <Plus />
          </IconButton>
        }
      >
        API documentation
      </Head>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        <h3 className="px-3 pt-1 pb-0.5 text-xs font-medium text-faint">Specifications</h3>
        {w?.specs.map((s) => (
          <Line
            key={s}
            onClick={() => openView("spec", s)}
            actions={
              <Button
                variant="ghost"
                size="sm"
                className="px-1"
                aria-label={`Delete ${s}`}
                onClick={() =>
                  void confirm(`Delete "${s}"?`, "The specification file is deleted from the workspace folder. Collections created from it stay.", "Delete").then((ok) => {
                    if (ok)
                      void attempt(async () => {
                        await call("spec_delete", { workspace: w.id, name: s });
                        useApp.setState((x) => ({ workspace: x.workspace && { ...x.workspace, specs: x.workspace.specs.filter((n) => n !== s) }, tabs: x.tabs.filter((t) => !(t.type === "spec" && t.item === s)) }));
                      });
                  })
                }
              >
                <Trash2 />
              </Button>
            }
          >
            <BookOpen className="size-3.5 text-faint" aria-hidden />
            <span className="truncate">{s}</span>
          </Line>
        ))}
        {!w?.specs.length && <p className="px-3 py-1 text-xs text-faint">Import an OpenAPI or Swagger file to read it here and to create requests from it.</p>}
        <h3 className="px-3 pt-3 pb-0.5 text-xs font-medium text-faint">From collections</h3>
        {collections.map((c) => (
          <Line key={c.item.id} onClick={() => openView("observed", c.item.id)}>
            <FolderTree className="size-3.5 text-faint" aria-hidden />
            <span className="truncate">{c.item.name}</span>
          </Line>
        ))}
      </div>
    </>
  );
}

function Runs() {
  const id = useApp((s) => s.workspace?.id);
  const version = useApp((s) => s.runsVersion);
  const [list, setList] = useState<RunSummary[]>([]);
  useEffect(() => {
    let on = true;
    if (id) void attempt(() => call<RunSummary[]>("runs_list", { workspace: id })).then((l) => on && l && setList(l));
    return () => {
      on = false;
    };
  }, [id, version]);
  return (
    <>
      <Head>Runs and monitoring</Head>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        <Line onClick={() => openView("monitors")}>
          <Activity className="size-3.5 text-faint" aria-hidden />
          <span>Monitoring</span>
        </Line>
        <h3 className="px-3 pt-3 pb-0.5 text-xs font-medium text-faint">Collection runs</h3>
        {list.map((r) => (
          <Line key={r.id} onClick={() => openView("report", String(r.id))}>
            <span className="min-w-0 flex-1">
              <span className="block truncate">{r.name}</span>
              <span className="block truncate text-xs text-faint">
                {when(r.at)}
                {r.environment && ` · ${r.environment}`}
              </span>
            </span>
            <span className={cn("text-xs tabular-nums", r.failed || r.stopped ? "text-bad" : "text-ok")}>{r.failed ? `${r.failed} failed` : r.stopped ? "stopped" : `${r.passed} passed`}</span>
          </Line>
        ))}
        {!list.length && <p className="px-3 py-1 text-xs text-faint">Choose Run in the menu of a collection or folder.</p>}
      </div>
    </>
  );
}

export function SidebarPanel() {
  const section = useApp((s) => s.layout.section);
  const view = { workspaces: <Workspaces />, collections: <Collections />, environments: <Environments />, history: <History />, mocks: <Mocks />, docs: <Docs />, monitors: <Runs /> }[section];
  return (
    <aside aria-label={SECTIONS.find((s) => s.id === section)?.label} className="flex h-full min-h-0 flex-col bg-surface">
      {view}
    </aside>
  );
}
