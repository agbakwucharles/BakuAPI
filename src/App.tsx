import { Activity, BookOpen, Boxes, CircleAlert, CircleCheck, FileDown, FilePlus2, FileText, Folder, Globe, Layers, Library, Play, Plus, Server, Settings2, ShieldAlert, X } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Group, Panel } from "react-resizable-panels";
import { Empty, ErrorBox, Handle } from "@/components/common";
import { Dialogs } from "@/components/Dialogs";
import { EnvironmentTab, FolderTab, GlobalsTab, MockTab, WorkspaceTab } from "@/components/docs";
import { MonitorsTab } from "@/components/Monitors";
import { RequestTab } from "@/components/RequestTab";
import { Elapsed } from "@/components/Response";
import { ReportTab, RunnerTab } from "@/components/Runner";
import { SettingsTab } from "@/components/Settings";
import { pickWorkspace, Rail, SidebarPanel } from "@/components/Sidebar";
import { SpecTab } from "@/components/Spec";
import { KindTag } from "@/components/Tree";
import { Button, IconButton, Menu, Select, TipProvider } from "@/components/ui";
import { duration, statusTone } from "@/lib/format";
import { KINDS } from "@/lib/model";
import { combination, commandFor, keysOf, show, type CommandId } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { closeTabs, createRequest, dismiss, isDirty, isProduction, moveTab, openDialog, openView, save, send, setActive, setEnvironment, setLayout, setSize, stepTab, stop, tabTitle, useApp, type Tab } from "@/store";

const run: Record<CommandId, () => void> = {
  send: () => withActive((t) => t.type === "request" && void send(t.id)),
  save: () => withActive((t) => void save(t.id)),
  cancel: () => withActive((t) => stop(t.id)),
  closeTab: () => withActive((t) => void closeTabs([t.id])),
  newRequest: () => useApp.getState().workspace && createRequest(),
  nextTab: () => stepTab(1),
  previousTab: () => stepTab(-1),
  search: () => {
    setLayout({ section: "collections", sidebar: true });
    setTimeout(() => document.getElementById("collection-search")?.focus());
  },
  focusUrl: () => {
    const url = document.querySelector<HTMLInputElement>("[data-url]");
    url?.focus();
    url?.select();
  },
  sidebar: () => setLayout({ sidebar: !useApp.getState().layout.sidebar }),
  import: () => openDialog({ type: "import" }),
  settings: () => openView("settings"),
};
function withActive(f: (t: Tab) => unknown) {
  const { tabs, active } = useApp.getState();
  const t = tabs.find((t) => t.id === active);
  if (t) f(t);
}
function useShortcuts() {
  useEffect(() => {
    const press = (e: KeyboardEvent) => {
      const s = useApp.getState();
      if ((e.target as HTMLElement | null)?.closest?.("[data-recording]")) return;
      const combo = combination(e);
      const id = combo && commandFor(combo, s.settings?.shortcuts ?? {});
      if (!id) return;
      e.preventDefault();
      e.stopPropagation();
      // A dialog waits for an answer first.
      if (!s.dialog) run[id]();
    };
    // Before the editors, which have combinations of their own.
    window.addEventListener("keydown", press, true);
    return () => window.removeEventListener("keydown", press, true);
  }, []);
}

const icons: Partial<Record<Tab["type"], ReactNode>> = { folder: <Folder />, environment: <Layers />, mock: <Server />, globals: <Globe />, workspace: <Boxes />, spec: <BookOpen />, observed: <Library />, runner: <Play />, report: <FileText />, monitors: <Activity />, settings: <Settings2 /> };
function TabBar() {
  const tabs = useApp((s) => s.tabs);
  const active = useApp((s) => s.active);
  const live = useApp((s) => s.live);
  // The titles contain names of items.
  useApp((s) => s.workspace);
  const [drag, setDrag] = useState<string | null>(null);
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    bar.current?.querySelector("[aria-selected=true]")?.parentElement?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active, tabs.length]);
  return (
    <div className="flex h-9 shrink-0 items-stretch border-b bg-surface">
      <div ref={bar} role="tablist" aria-label="Open tabs" className="flex min-w-0 overflow-x-auto [scrollbar-width:none]">
        {tabs.map((t, i) => {
          const title = tabTitle(t);
          const on = t.id === active;
          const l = live[t.id];
          return (
            <div
              key={t.id}
              draggable
              onDragStart={(e) => (e.dataTransfer.setData("text/plain", title), setDrag(t.id))}
              onDragOver={(e) => drag && e.preventDefault()}
              onDrop={() => drag && moveTab(drag, tabs.findIndex((x) => x.id === drag) < i ? (tabs[i + 1]?.id ?? null) : t.id)}
              onDragEnd={() => setDrag(null)}
              onAuxClick={(e) => e.button === 1 && void closeTabs([t.id])}
              className={cn("group relative flex max-w-56 min-w-28 shrink-0 items-center border-r text-muted", on ? "bg-background text-foreground" : "hover:bg-raised")}
            >
              {on && <span className="absolute inset-x-0 top-0 h-0.5 bg-accent" />}
              <button type="button" role="tab" aria-selected={on} onClick={() => setActive(t.id)} title={title} className="flex h-full min-w-0 flex-1 items-center gap-1.5 pl-2.5 text-left [&>svg]:size-3.5 [&>svg]:shrink-0 [&>svg]:text-faint">
                {t.type === "request" ? <KindTag item={t.draft} /> : icons[t.type]}
                <span className="truncate">{title}</span>
                {(l?.busy || l?.stream?.running) && <span className="size-1.5 shrink-0 animate-pulse rounded-full bg-ok" aria-label="Running" />}
              </button>
              <button type="button" aria-label={`Close ${title}`} onClick={() => void closeTabs([t.id])} className="group/close mx-1 flex size-5 shrink-0 items-center justify-center rounded hover:bg-strong/40 [&_svg]:size-3.5">
                {isDirty(t) && <span className="size-2 rounded-full bg-accent group-hover/close:hidden" aria-label="Not saved" />}
                <X className={cn(isDirty(t) ? "hidden group-hover/close:block" : !on && "opacity-0 group-hover:opacity-100")} aria-hidden />
              </button>
            </div>
          );
        })}
      </div>
      <div className="flex items-center px-1">
        <Menu
          trigger={
            <Button variant="ghost" size="icon" aria-label="New request" title="New request">
              <Plus />
            </Button>
          }
          items={KINDS.map((k) => ({ label: k.label, onSelect: () => createRequest(k.value) }))}
        />
      </div>
      <span className="flex-1" />
      <Environment />
    </div>
  );
}
function Environment() {
  const w = useApp((s) => s.workspace);
  const environment = useApp((s) => s.environment);
  const production = isProduction();
  if (!w) return null;
  return (
    <div className="flex items-center gap-1 border-l px-2">
      {production && <ShieldAlert className="size-4 text-bad" aria-hidden />}
      <Select label="Active environment" className={cn("w-44", production && "border-bad text-bad")} value={environment ?? ""} onChange={(e) => setEnvironment(e || null)} options={[{ value: "", label: "No environment" }, ...w.environments.map((e) => ({ value: e.item.id, label: e.item.name }))]} />
    </div>
  );
}
function StatusBar() {
  const w = useApp((s) => s.workspace);
  const tab = useApp((s) => s.tabs.find((t) => t.id === s.active));
  const live = useApp((s) => (s.active ? s.live[s.active] : undefined));
  const environment = useApp((s) => s.workspace?.environments.find((e) => e.item.id === s.environment)?.item);
  const version = useApp((s) => s.info?.version);
  const mocks = useApp((s) => Object.keys(s.mocks).length);
  const production = environment?.kind === "production";
  const r = live?.sent?.response;
  return (
    <footer className={cn("flex h-6 shrink-0 items-center gap-4 border-t bg-surface px-3 text-xs text-muted", production && "border-t-bad bg-bad/12")}>
      <span className="truncate">{w?.manifest.item.name ?? "No workspace"}</span>
      {w && <span className={cn("truncate", production && "font-semibold text-bad")}>{environment ? `${environment.name}${production ? " (production)" : ""}` : "No environment"}</span>}
      <span role="status" className="flex-1 truncate">
        {live?.busy ? (
          <>
            {tab?.type === "runner" ? "Running" : "Waiting"} <Elapsed since={live.startedAt ?? 0} />
          </>
        ) : live?.stream ? (
          `${live.stream.state[0]!.toUpperCase()}${live.stream.state.slice(1)}, ${live.stream.items.length + live.stream.dropped} messages`
        ) : live?.error ? (
          <span className="text-bad">Failed</span>
        ) : r ? (
          <>
            <span className={statusTone(r.status)}>{r.status}</span> in {duration(r.timing.total)}
          </>
        ) : (
          "Ready"
        )}
      </span>
      {mocks > 0 && (
        <button type="button" onClick={() => setLayout({ section: "mocks", sidebar: true })} className="flex items-center gap-1.5 hover:text-foreground">
          <span className="size-1.5 rounded-full bg-ok" aria-hidden />
          {mocks} mock {mocks === 1 ? "server" : "servers"}
        </button>
      )}
      <span>BakuAPI {version}</span>
    </footer>
  );
}
function View({ t }: { t: Tab }) {
  switch (t.type) {
    case "request":
      return <RequestTab tab={t} />;
    case "folder":
      return <FolderTab tab={t} />;
    case "environment":
      return <EnvironmentTab tab={t} />;
    case "mock":
      return <MockTab tab={t} />;
    case "globals":
      return <GlobalsTab tab={t} />;
    case "workspace":
      return <WorkspaceTab tab={t} />;
    case "spec":
    case "observed":
      return <SpecTab tab={t} />;
    case "runner":
      return <RunnerTab tab={t} />;
    case "report":
      return <ReportTab tab={t} />;
    case "monitors":
      return <MonitorsTab />;
    case "settings":
      return <SettingsTab />;
  }
}
function Welcome() {
  const w = useApp((s) => s.workspace);
  const custom = useApp((s) => s.settings?.shortcuts ?? {});
  if (!w)
    return (
      <Empty icon={<Boxes />} title="Start with a workspace">
        <p>A workspace is a folder with your collections, environments and mock servers as readable files. It stays on your computer.</p>
        <div className="flex gap-2">
          <Button variant="primary" onClick={() => openDialog({ type: "workspace" })}>
            New workspace
          </Button>
          <Button onClick={() => void pickWorkspace()}>Open a folder</Button>
        </div>
      </Empty>
    );
  return (
    <Empty title="Nothing is open">
      <div className="flex gap-2">
        <Button variant="primary" onClick={() => createRequest()}>
          <FilePlus2 />
          New request
        </Button>
        <Button onClick={() => openDialog({ type: "import" })}>
          <FileDown />
          Import
        </Button>
      </div>
      <dl className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1">
        {(["newRequest", "search", "import"] as CommandId[]).map((id) => (
          <div key={id} className="contents">
            <dt className="text-right">{{ newRequest: "New request", search: "Search collections", import: "Import" }[id as "search"]}</dt>
            <dd className="text-left font-mono">{show(keysOf(id, custom))}</dd>
          </div>
        ))}
      </dl>
    </Empty>
  );
}
function Toasts() {
  const toasts = useApp((s) => s.toasts);
  return (
    <div aria-live="polite" className="pointer-events-none fixed right-4 bottom-9 z-80 flex w-96 max-w-[calc(100vw-2rem)] flex-col gap-2">
      {toasts.map((t) => (
        <div key={t.id} role={t.tone === "bad" ? "alert" : "status"} className="selectable pointer-events-auto flex items-start gap-2 rounded border border-border bg-raised p-2.5 shadow-lg">
          {t.tone === "ok" ? <CircleCheck className="mt-0.5 size-4 shrink-0 text-ok" aria-hidden /> : <CircleAlert className="mt-0.5 size-4 shrink-0 text-bad" aria-hidden />}
          <div className="min-w-0 flex-1">
            <p className="break-words">{t.text}</p>
            {t.hint && <p className="mt-0.5 text-xs break-words text-muted">{t.hint}</p>}
          </div>
          <IconButton label="Dismiss" className="-my-1 -mr-1" onClick={() => dismiss(t.id)}>
            <X />
          </IconButton>
        </div>
      ))}
    </div>
  );
}

export function App() {
  useShortcuts();
  const failed = useApp((s) => s.failed);
  const ready = useApp((s) => s.info !== null);
  const sidebar = useApp((s) => s.layout.sidebar);
  const workspace = useApp((s) => s.workspace?.id);
  const tab = useApp((s) => s.tabs.find((t) => t.id === s.active));
  if (failed) return <ErrorBox error={failed} />;
  if (!ready) return null;
  const main = (
    <main className="flex h-full min-w-0 flex-col">
      {(workspace || tab) && <TabBar />}
      <div className="min-h-0 flex-1">{tab ? <View key={tab.id} t={tab} /> : <Welcome />}</div>
    </main>
  );
  return (
    <TipProvider>
      <div className="flex h-full flex-col">
        <div className="flex min-h-0 flex-1">
          <Rail />
          <Group key={String(sidebar)} defaultLayout={sidebar ? (useApp.getState().layout.sizes.shell ?? { side: 21, main: 79 }) : { main: 100 }} onLayoutChanged={(l) => sidebar && setSize("shell", l)} className="min-w-0 flex-1">
            {sidebar && (
              <>
                <Panel id="side" minSize="200px" maxSize="50%">
                  <SidebarPanel />
                </Panel>
                <Handle direction="horizontal" />
              </>
            )}
            <Panel id="main" minSize="40%">
              {main}
            </Panel>
          </Group>
        </div>
        <StatusBar />
      </div>
      <Dialogs />
      <Toasts />
    </TipProvider>
  );
}
