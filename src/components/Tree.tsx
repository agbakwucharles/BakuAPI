import { ChevronDown, ChevronRight, CopyPlus, FilePlus2, FileDown, Folder as FolderIcon, FolderPlus, Library, MoreHorizontal, Pencil, Play, Plus, Search, Star, Trash2, Upload } from "lucide-react";
import { useMemo, useRef, useState, type DragEvent, type KeyboardEvent } from "react";
import { call } from "@/lib/api";
import { methodTone } from "@/lib/format";
import { KINDS, toFolder } from "@/lib/model";
import type { Item, Node, RequestKind } from "@/lib/types";
import { cn } from "@/lib/utils";
import { attempt, change, confirm, createRequest, openDialog, openItem, openView, prompt, setFavorite, toast, useApp } from "@/store";
import { Empty } from "./common";
import { Button, IconButton, Menu, type MenuItem } from "./ui";

const tags: Record<RequestKind, string> = { http: "", graphql: "GQL", websocket: "WS", sse: "SSE", grpc: "gRPC" };
export function KindTag({ item }: { item: { kind: RequestKind; method: string } }) {
  const text = tags[item.kind] || item.method.toUpperCase() || "GET";
  return <span className={cn("w-9 shrink-0 truncate text-right font-mono text-[10px] font-semibold", item.kind === "http" ? methodTone(item.method || "GET") : "text-info")}>{text.length > 6 ? text.slice(0, 5) : text}</span>;
}
export async function newCollection() {
  const name = await prompt("New collection", "Name", "", "Create");
  if (name?.trim()) await change("item_add", { parent: null, item: { node: "folder", ...toFolder({ name }) } });
}
export async function exportBundle(item: string | null) {
  await attempt(async () => {
    const r = await call<[string, number] | null>("export_bundle", { workspace: useApp.getState().workspace?.id, item });
    if (r) toast(`Exported to ${r[0]}`, "ok", r[1] ? `${r[1]} literal credentials were left out.` : null);
  });
}

type Drop = { id: string; place: "before" | "inside" | "after" };

export function Collections() {
  const w = useApp((s) => s.workspace);
  const collapsed = useApp((s) => s.collapsed);
  const tab = useApp((s) => s.tabs.find((t) => t.id === s.active));
  const [query, setQuery] = useState("");
  const [favorites, setFavorites] = useState(false);
  const [drag, setDrag] = useState<string | null>(null);
  const [drop, setDrop] = useState<Drop | null>(null);
  const box = useRef<HTMLDivElement>(null);

  const children = useMemo(() => {
    const m = new Map<string | null, Node[]>();
    for (const n of w?.nodes ?? []) m.set(n.parent, [...(m.get(n.parent) ?? []), n]);
    for (const l of m.values()) l.sort((a, b) => a.item.order - b.item.order || a.item.name.localeCompare(b.item.name));
    return m;
  }, [w]);
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const matches = (i: Item) => (!favorites || Boolean(w?.favorites.includes(i.id))) && words.every((q) => i.name.toLowerCase().includes(q) || (i.node === "request" && (i.url.toLowerCase().includes(q) || i.method.toLowerCase() === q || i.kind === q)));
  const filtering = words.length > 0 || favorites;

  const rows: { node: Node; depth: number; open: boolean }[] = [];
  const walk = (parent: string | null, depth: number, all: boolean): boolean => {
    let any = false;
    for (const node of children.get(parent) ?? []) {
      const hit = !filtering || all || matches(node.item);
      const folder = node.item.node === "folder";
      const at = rows.length;
      const open = folder && (filtering || !collapsed.includes(node.item.id));
      rows.push({ node, depth, open });
      const below = folder && (open || filtering) ? walk(node.item.id, depth + 1, filtering && hit) : false;
      if (hit || below) any = true;
      else rows.length = at;
    }
    return any;
  };
  if (w) walk(null, 0, false);

  const toggle = (id: string) => useApp.setState((s) => ({ collapsed: s.collapsed.includes(id) ? s.collapsed.filter((c) => c !== id) : [...s.collapsed, id] }));
  const sibling = (n: Node): string | null => {
    const l = children.get(n.parent) ?? [];
    return l[l.findIndex((x) => x.item.id === n.item.id) + 1]?.item.id ?? null;
  };
  const inside = (id: string, target: string | null): boolean => {
    for (let n = w?.nodes.find((n) => n.item.id === target); n; n = w?.nodes.find((x) => x.item.id === n?.parent)) if (n.item.id === id) return true;
    return false;
  };
  const target = (e: DragEvent, n: Node): Drop | null => {
    const moving = w?.nodes.find((x) => x.item.id === drag);
    if (!moving || inside(moving.item.id, n.item.id)) return null;
    const r = e.currentTarget.getBoundingClientRect();
    const y = (e.clientY - r.top) / r.height;
    const folder = n.item.node === "folder";
    const top = n.parent === null;
    // Requests can only be inside a collection.
    if (top && moving.item.node === "request") return { id: n.item.id, place: "inside" };
    if (folder && y > 0.28 && y < 0.72) return { id: n.item.id, place: "inside" };
    return { id: n.item.id, place: y < 0.5 ? "before" : "after" };
  };
  const finish = (n: Node) => {
    if (drag && drop) {
      const args = drop.place === "inside" ? { parent: n.item.id, before: null } : { parent: n.parent, before: drop.place === "before" ? n.item.id : sibling(n) };
      if (args.before !== drag) void change("item_move", { id: drag, ...args });
    }
    setDrag(null);
    setDrop(null);
  };

  const add = (parent: string): MenuItem[] => [
    ...KINDS.map((k) => ({ label: `New ${k.label} request`, icon: <FilePlus2 />, onSelect: () => createRequest(k.value, parent) })),
    {
      label: "New folder",
      icon: <FolderPlus />,
      separated: true,
      onSelect: () => void prompt("New folder", "Name", "", "Create").then((name) => name?.trim() && change("item_add", { parent, item: { node: "folder", ...toFolder({ name }) } })),
    },
  ];
  const menu = (n: Node): MenuItem[] => {
    const i = n.item;
    const favorite = Boolean(w?.favorites.includes(i.id));
    return [
      ...(i.node === "folder" ? [{ label: "Run", icon: <Play />, onSelect: () => openView("runner", i.id) }] : []),
      { label: favorite ? "Remove from favorites" : "Add to favorites", icon: <Star />, onSelect: () => void setFavorite(i.id, !favorite) },
      {
        label: "Rename",
        icon: <Pencil />,
        onSelect: () =>
          void prompt("Rename", "Name", i.name).then((name) => {
            if (name?.trim()) void change("item_save", { item: { ...i, name: name.trim() }, revision: n.revision });
          }),
      },
      { label: "Duplicate", icon: <CopyPlus />, onSelect: () => void change("item_duplicate", { id: i.id }) },
      ...(i.node === "folder"
        ? [
            { label: "Documentation", icon: <Library />, onSelect: () => openView("observed", i.id), separated: true },
            { label: "Export as BakuAPI file", icon: <Upload />, onSelect: () => void exportBundle(i.id) },
            {
              label: "Export as OpenAPI",
              icon: <Upload />,
              onSelect: () =>
                void attempt(async () => {
                  const p = await call<string | null>("export_openapi", { workspace: w?.id, item: i.id });
                  if (p) toast(`Exported to ${p}`);
                }),
            },
          ]
        : []),
      {
        label: "Delete",
        icon: <Trash2 />,
        danger: true,
        separated: true,
        onSelect: () =>
          void confirm(`Delete "${i.name}"?`, i.node === "folder" ? "Everything in it is deleted from the workspace folder, including stored credentials." : "The file is deleted from the workspace folder, including stored credentials.", "Delete").then((ok) => {
            if (ok) void change("item_delete", { id: i.id });
          }),
      },
    ];
  };
  const keys = (e: KeyboardEvent, r: (typeof rows)[number]) => {
    const move = (by: number) => {
      const all = [...(box.current?.querySelectorAll<HTMLElement>("[role=treeitem]") ?? [])];
      all[all.indexOf(e.currentTarget as HTMLElement) + by]?.focus();
    };
    const folder = r.node.item.node === "folder";
    if (e.key === "ArrowDown") move(1);
    else if (e.key === "ArrowUp") move(-1);
    else if (e.key === "ArrowRight" && folder && !r.open) toggle(r.node.item.id);
    else if (e.key === "ArrowLeft" && folder && r.open) toggle(r.node.item.id);
    else if (e.key === "Enter" && e.target === e.currentTarget && !e.metaKey && !e.ctrlKey) openItem(r.node.item);
    else return;
    e.preventDefault();
  };

  if (!w) return <Empty title="No workspace is open" />;
  return (
    <>
      <div className="flex items-center gap-1 border-b px-2 py-1.5">
        <div className="flex h-7 min-w-0 flex-1 items-center gap-1.5 rounded border border-border bg-background px-2 focus-within:border-strong">
          <Search className="size-3.5 shrink-0 text-faint" aria-hidden />
          <input id="collection-search" value={query} onChange={(e) => setQuery(e.target.value)} onKeyDown={(e) => e.key === "Escape" && setQuery("")} placeholder="Name, URL or method" aria-label="Search collections" spellCheck={false} className="w-full min-w-0 bg-transparent outline-none placeholder:text-faint" />
        </div>
        <IconButton label="Only favorites" aria-pressed={favorites} className={favorites ? "text-accent" : undefined} onClick={() => setFavorites(!favorites)}>
          <Star fill={favorites ? "currentColor" : "none"} />
        </IconButton>
        <IconButton label="New collection" onClick={() => void newCollection()}>
          <FolderPlus />
        </IconButton>
      </div>
      {rows.length === 0 ? (
        filtering ? (
          <Empty title="Nothing found" />
        ) : (
          <Empty icon={<FolderIcon />} title="No collections yet">
            <p>A collection groups requests and passes its authentication, headers and variables on to them.</p>
            <div className="flex gap-2">
              <Button variant="primary" onClick={() => void newCollection()}>
                New collection
              </Button>
              <Button onClick={() => openDialog({ type: "import" })}>
                <FileDown />
                Import
              </Button>
            </div>
          </Empty>
        )
      ) : (
        <div ref={box} role="tree" aria-label="Collections" className="min-h-0 flex-1 overflow-y-auto py-1">
          {rows.map(({ node, depth, open }) => {
            const i = node.item;
            const folder = i.node === "folder";
            const active = tab && "item" in tab && tab.item === i.id;
            const mark = drop?.id === i.id ? drop.place : null;
            return (
              <div
                key={i.id}
                role="treeitem"
                tabIndex={0}
                aria-expanded={folder ? open : undefined}
                aria-selected={Boolean(active)}
                aria-level={depth + 1}
                aria-label={i.name}
                draggable
                onDragStart={(e) => {
                  e.dataTransfer.effectAllowed = "move";
                  e.dataTransfer.setData("text/plain", i.name);
                  setDrag(i.id);
                }}
                onDragEnd={() => (setDrag(null), setDrop(null))}
                onDragOver={(e) => {
                  const t = target(e, node);
                  setDrop(t);
                  if (t) e.preventDefault();
                }}
                onDrop={(e) => (e.preventDefault(), finish(node))}
                onKeyDown={(e) => keys(e, { node, depth, open })}
                onClick={() => (folder ? toggle(i.id) : openItem(i))}
                onDoubleClick={() => folder && openItem(i)}
                style={{ paddingLeft: 6 + depth * 14 }}
                className={cn("group relative flex h-7 items-center gap-1.5 pr-1 hover:bg-raised", active && "bg-raised", drag === i.id && "opacity-50", mark === "inside" && "bg-accent-solid/20")}
              >
                {(mark === "before" || mark === "after") && <span className={cn("pointer-events-none absolute right-1 left-2 h-0.5 bg-accent", mark === "before" ? "top-0" : "bottom-0")} />}
                {active && <span className="absolute inset-y-0 left-0 w-0.5 bg-accent" />}
                {folder ? (
                  <>
                    {open ? <ChevronDown className="size-3.5 shrink-0 text-faint" aria-hidden /> : <ChevronRight className="size-3.5 shrink-0 text-faint" aria-hidden />}
                    {depth === 0 ? <Library className="size-3.5 shrink-0 text-muted" aria-hidden /> : <FolderIcon className="size-3.5 shrink-0 text-muted" aria-hidden />}
                  </>
                ) : (
                  <KindTag item={i} />
                )}
                <span className={cn("min-w-0 flex-1 truncate", depth === 0 && "font-medium")}>{i.name || "Untitled"}</span>
                {w.favorites.includes(i.id) && <Star className="size-3 shrink-0 text-warn" fill="currentColor" aria-label="Favorite" />}
                <span className="flex opacity-0 group-focus-within:opacity-100 group-hover:opacity-100 has-[[data-state=open]]:opacity-100" onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.stopPropagation()}>
                  {folder && (
                    <>
                      <Button variant="ghost" size="sm" className="px-1" aria-label={`Settings of ${i.name}`} title="Settings" onClick={() => openItem(i)}>
                        <Pencil />
                      </Button>
                      <Menu
                        trigger={
                          <Button variant="ghost" size="sm" className="px-1" aria-label={`Add to ${i.name}`} title="Add">
                            <Plus />
                          </Button>
                        }
                        items={add(i.id)}
                      />
                    </>
                  )}
                  <Menu
                    trigger={
                      <Button variant="ghost" size="sm" className="px-1" aria-label={`Actions for ${i.name}`} title="More">
                        <MoreHorizontal />
                      </Button>
                    }
                    items={menu(node)}
                  />
                </span>
              </div>
            );
          })}
        </div>
      )}
    </>
  );
}
