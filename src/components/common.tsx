import { ChevronDown, ChevronRight, Copy, Eye, EyeOff, GripVertical, KeyRound, Plus, Trash2, TriangleAlert } from "lucide-react";
import { lazy, Suspense, useId, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type ReactNode, type RefObject } from "react";
import { Group, Panel, Separator } from "react-resizable-panels";
import { describe } from "@/lib/describe";
import { isSensitive, pair, variable } from "@/lib/model";
import type { AppError, Pair, SecretField, Variable } from "@/lib/types";
import { cn } from "@/lib/utils";
import { pieces, type Known } from "@/lib/vars";
import { attempt, setSize, toast, useApp } from "@/store";
import type { EditorProps } from "./Editor";
import { Badge, Button, Checkbox, IconButton, Input } from "./ui";

export const Empty = ({ icon, title, children }: { icon?: ReactNode; title: string; children?: ReactNode }) => (
  <div className="flex h-full min-h-0 flex-col items-center justify-center gap-2 p-6 text-center text-muted [&>svg]:size-7 [&>svg]:text-faint">
    {icon}
    <p className="font-medium text-foreground">{title}</p>
    {children && <div className="flex max-w-md flex-col items-center gap-3 text-xs">{children}</div>}
  </div>
);
export const ErrorBox = ({ error, children }: { error: AppError; children?: ReactNode }) => (
  <div role="alert" className="selectable m-3 flex gap-2.5 rounded border border-bad/50 bg-bad/8 p-3">
    <TriangleAlert className="mt-0.5 size-4 shrink-0 text-bad" aria-hidden />
    <div className="min-w-0">
      <p className="font-medium break-words">{error.message}</p>
      {error.hint && <p className="mt-1 text-xs break-words text-muted">{error.hint}</p>}
      {children}
    </div>
  </div>
);
export const Note = ({ children, tone = "warn" }: { children: ReactNode; tone?: "warn" | "info" }) => (
  <div className={cn("flex gap-2 rounded border px-2.5 py-1.5 text-xs", tone === "warn" ? "border-warn/40 bg-warn/8" : "border-border bg-raised/60 text-muted")}>
    {tone === "warn" && <TriangleAlert className="mt-0.5 size-3.5 shrink-0 text-warn" aria-hidden />}
    <div className="selectable min-w-0">{children}</div>
  </div>
);
export async function copy(text: string, what = "Copied") {
  await attempt(async () => {
    await navigator.clipboard.writeText(text);
    toast(what);
  });
}
export const CopyButton = ({ text, label = "Copy" }: { text: string | (() => string); label?: string }) => (
  <IconButton label={label} onClick={() => void copy(typeof text === "string" ? text : text())}>
    <Copy />
  </IconButton>
);

const LazyEditor = lazy(() => import("./Editor"));
export const Code = (p: EditorProps) => (
  <Suspense fallback={<div className="p-3 text-xs text-faint">Loading the editor…</div>}>
    <LazyEditor {...p} />
  </Suspense>
);

/** Two resizable areas whose sizes are remembered under `id`. */
export function Split({ id, direction, first, second, initial = 50, min = 15 }: { id: string; direction: "horizontal" | "vertical"; first: ReactNode; second: ReactNode; initial?: number; min?: number }) {
  const key = `${id}-${direction}`;
  const [saved] = useState(() => useApp.getState().layout.sizes[key]);
  return (
    <Group key={key} orientation={direction} defaultLayout={saved ?? { a: initial, b: 100 - initial }} onLayoutChanged={(l) => setSize(key, l)} className="min-h-0 min-w-0 flex-1">
      <Panel id="a" minSize={`${min}%`} className="flex min-h-0 min-w-0 flex-col">
        {first}
      </Panel>
      <Handle direction={direction} />
      <Panel id="b" minSize={`${min}%`} className="flex min-h-0 min-w-0 flex-col">
        {second}
      </Panel>
    </Group>
  );
}
export const Handle = ({ direction }: { direction: "horizontal" | "vertical" }) => (
  <Separator className={cn("relative shrink-0 bg-border transition-colors hover:bg-accent-solid data-[separator=active]:bg-accent-solid", direction === "horizontal" ? "w-px" : "h-px")} />
);

/** Only the visible rows exist. Every row has the same height. */
export function Rows<T>({ items, height, render, className, stick, label }: { items: T[]; height: number; render: (item: T, index: number) => ReactNode; className?: string; stick?: boolean; label: string }) {
  const box = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, size: 600 });
  const atEnd = useRef(true);
  useLayoutEffect(() => {
    const e = box.current;
    if (!e) return;
    const o = new ResizeObserver(() => setView((v) => ({ ...v, size: e.clientHeight || 600 })));
    o.observe(e);
    return () => o.disconnect();
  }, []);
  useLayoutEffect(() => {
    if (stick && atEnd.current && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [items, stick]);
  const from = Math.max(0, Math.floor(view.top / height) - 8);
  const to = Math.min(items.length, Math.ceil((view.top + view.size) / height) + 8);
  return (
    <div
      ref={box}
      role="list"
      aria-label={label}
      className={cn("min-h-0 flex-1 overflow-auto", className)}
      onScroll={(e) => {
        const t = e.currentTarget;
        atEnd.current = t.scrollHeight - t.scrollTop - t.clientHeight < height * 2;
        setView({ top: t.scrollTop, size: t.clientHeight });
      }}
    >
      <div style={{ height: items.length * height, position: "relative" }}>
        <div style={{ transform: `translateY(${from * height}px)` }}>
          {items.slice(from, to).map((x, i) => (
            <div role="listitem" key={from + i} style={{ height }}>
              {render(x, from + i)}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}

const cell = "h-7 w-full min-w-0 bg-transparent px-2 font-mono text-[12px] leading-7 whitespace-pre";
/** Text field that marks {{variables}} and offers their names. */
export function VarInput({ value, onChange, known, label, className, inputRef, bare, onKeyDown, ...props }: { value: string; onChange: (v: string) => void; known?: Map<string, Known>; label: string; bare?: boolean; inputRef?: RefObject<HTMLInputElement | null> } & Omit<ComponentProps<"input">, "value" | "onChange" | "ref">) {
  const own = useRef<HTMLInputElement>(null);
  const input = inputRef ?? own;
  const mirror = useRef<HTMLDivElement>(null);
  /** Where the caret goes with the next value; set in the same render so that fast typing is not misplaced. */
  const caretAt = useRef<number>(undefined);
  const [menu, setMenu] = useState<{ start: number; end: number; query: string; at: number } | null>(null);
  const list = useId();
  const parts = useMemo(() => pieces(value), [value]);
  const options = useMemo(() => (menu && known ? [...known.values()].filter((k) => k.name.toLowerCase().includes(menu.query.toLowerCase())).slice(0, 12) : []), [menu, known]);
  const used = parts.filter((p) => p.variable);
  const look = () => {
    const e = input.current;
    if (!e || !known) return;
    const caret = e.selectionStart ?? 0;
    const m = /\{\{\s*([\w$.-]*)$/.exec(e.value.slice(0, caret));
    const rest = /^[\w$.-]*(\s*\}\})?/.exec(e.value.slice(caret))![0].length;
    setMenu(m ? { start: caret - m[1]!.length, end: caret + rest, query: m[1]!, at: 0 } : null);
  };
  const pick = (k: Known) => {
    if (!menu) return;
    onChange(`${value.slice(0, menu.start)}${k.name}}}${value.slice(menu.end)}`);
    setMenu(null);
    caretAt.current = menu.start + k.name.length + 2;
  };
  const sync = () => {
    if (mirror.current && input.current) mirror.current.scrollLeft = input.current.scrollLeft;
  };
  useLayoutEffect(() => {
    if (caretAt.current !== undefined) input.current?.setSelectionRange(caretAt.current, caretAt.current);
    caretAt.current = undefined;
    sync();
  });
  return (
    <div className={cn("relative min-w-0 flex-1", !bare && "rounded border border-border bg-background focus-within:border-strong", className)} title={used.length && known ? used.map((p) => `${p.variable!}: ${describe(known.get(p.variable!))}`).join("\n") : undefined}>
      <div ref={mirror} aria-hidden className={cn(cell, "pointer-events-none absolute inset-0 overflow-hidden")}>
        {parts.map((p, i) => (
          <span key={i} className={p.variable ? (!known || known.has(p.variable) ? "var-known" : "var-unknown") : undefined}>
            {p.text}
          </span>
        ))}
      </div>
      <input
        ref={input}
        value={value}
        aria-label={label}
        role={known ? "combobox" : undefined}
        aria-expanded={known ? options.length > 0 : undefined}
        aria-controls={known ? list : undefined}
        aria-autocomplete={known ? "list" : undefined}
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        className={cn(cell, "relative text-transparent caret-foreground outline-none placeholder:text-faint")}
        onChange={(e) => {
          onChange(e.target.value);
          look();
        }}
        onScroll={sync}
        onSelect={sync}
        onKeyDown={(e) => {
          if (menu && options.length) {
            const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
            if (step) {
              e.preventDefault();
              setMenu({ ...menu, at: (menu.at + step + options.length) % options.length });
              return;
            }
            if ((e.key === "Enter" && !e.metaKey && !e.ctrlKey) || e.key === "Tab") {
              e.preventDefault();
              pick(options[menu.at] ?? options[0]!);
              return;
            }
            if (e.key === "Escape") {
              e.stopPropagation();
              setMenu(null);
              return;
            }
          }
          onKeyDown?.(e);
        }}
        {...props}
        onBlur={(e) => {
          setMenu(null);
          props.onBlur?.(e);
        }}
      />
      <ul id={list} role="listbox" hidden={!options.length} className="absolute top-full left-0 z-40 mt-1 max-h-64 w-80 max-w-[90vw] overflow-auto rounded border border-border bg-surface p-1 shadow-lg">
        {options.map((k, i) => (
          <li key={k.name} role="option" aria-selected={i === menu?.at} className={cn("flex h-7 items-center gap-2 rounded px-2", i === menu?.at && "bg-raised")} onMouseDown={(e) => (e.preventDefault(), pick(k))}>
            <span className="font-mono text-xs">{k.name}</span>
            <span className="truncate text-xs text-faint">{k.source}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** A value that is kept in the credential store of the operating system. */
export function SecretInput({ value, onChange, known, label, multiline }: { value: SecretField; onChange: (v: SecretField) => void; known?: Map<string, Known>; label: string; multiline?: boolean }) {
  const [visible, setVisible] = useState(false);
  if (typeof value !== "string")
    return (
      <div className="flex h-7 items-center gap-2 rounded border border-border bg-raised/60 pr-0.5 pl-2">
        <KeyRound className="size-3.5 text-ok" aria-hidden />
        <span className="flex-1 truncate text-xs text-muted">Stored in the credential store</span>
        <Button size="sm" variant="ghost" onClick={() => onChange("")} aria-label={`Replace ${label}`}>
          Replace
        </Button>
      </div>
    );
  if (multiline) return <textarea aria-label={label} value={value} onChange={(e) => onChange(e.target.value)} spellCheck={false} className="min-h-28 w-full rounded border border-border bg-background px-2 py-1.5 font-mono text-xs" />;
  const reference = value.includes("{{");
  return (
    <div className="flex min-w-0 items-center gap-1">
      {visible || reference ? <VarInput value={value} onChange={onChange} known={known} label={label} /> : <Input type="password" value={value} onChange={(e) => onChange(e.target.value)} aria-label={label} placeholder="Value or {{variable}}" className="font-mono text-xs" />}
      {!reference && (
        <IconButton label={visible ? "Hide" : "Show"} onClick={() => setVisible(!visible)}>
          {visible ? <EyeOff /> : <Eye />}
        </IconButton>
      )}
    </div>
  );
}

const row = "group flex items-center border-b border-border/70";
/** Editable name and value pairs with an empty row at the end. */
export function PairTable({ pairs, onChange, known, names, label, fixed, warnSecrets }: { pairs: Pair[]; onChange: (p: Pair[]) => void; known?: Map<string, Known>; names?: string[]; label: string; /** Names come from elsewhere */ fixed?: boolean; warnSecrets?: boolean }) {
  const [drag, setDrag] = useState<number | null>(null);
  const suggestions = useId();
  const all = fixed ? pairs : [...pairs, pair()];
  const set = (i: number, c: Partial<Pair>) => onChange(i < pairs.length ? pairs.map((p, n) => (n === i ? { ...p, ...c } : p)) : [...pairs, pair(c)]);
  const leaky = warnSecrets ? pairs.filter((p) => p.enabled && isSensitive(p.name) && p.value && !p.value.includes("{{")) : [];
  return (
    <div>
      {names && (
        <datalist id={suggestions}>
          {names.map((n) => (
            <option key={n} value={n} />
          ))}
        </datalist>
      )}
      <div role="table" aria-label={label}>
        {all.map((p, i) => {
          const extra = i >= pairs.length;
          return (
            <div
              role="row"
              key={i}
              className={cn(row, !p.enabled && "opacity-50")}
              onDragOver={(e) => drag !== null && !extra && e.preventDefault()}
              onDrop={() => {
                if (drag === null || extra) return;
                const next = [...pairs];
                next.splice(i, 0, ...next.splice(drag, 1));
                onChange(next);
              }}
            >
              {!fixed && (
                <span draggable={!extra} onDragStart={() => setDrag(i)} onDragEnd={() => setDrag(null)} className={cn("flex w-5 cursor-grab justify-center text-faint opacity-0", !extra && "group-hover:opacity-100")}>
                  <GripVertical className="size-3" aria-hidden />
                </span>
              )}
              {!fixed && <div className="w-6">{!extra && <Checkbox checked={p.enabled} onCheckedChange={(c) => set(i, { enabled: c === true })} aria-label={`Use ${p.name || "this row"}`} />}</div>}
              <div role="cell" className="w-[32%] border-l border-border/70">
                {fixed ? (
                  <span className="block truncate px-2 font-mono text-xs leading-7">{p.name}</span>
                ) : (
                  <input value={p.name} list={names ? suggestions : undefined} onChange={(e) => set(i, { name: e.target.value })} placeholder={extra ? "Name" : ""} aria-label={`Name ${i + 1}`} autoComplete="off" autoCapitalize="off" spellCheck={false} className={cn(cell, "outline-none placeholder:text-faint focus:bg-raised/50")} />
                )}
              </div>
              <div role="cell" className="flex min-w-0 flex-1 border-l border-border/70">
                <VarInput bare value={p.value} onChange={(value) => set(i, { value })} known={known} label={`Value of ${p.name || `row ${i + 1}`}`} placeholder={extra ? "Value" : ""} />
              </div>
              <div role="cell" className="w-[24%] border-l border-border/70">
                <input value={p.description} onChange={(e) => set(i, { description: e.target.value })} placeholder={extra ? "Description" : ""} aria-label={`Description of ${p.name || `row ${i + 1}`}`} className={cn(cell, "font-sans text-muted outline-none placeholder:text-faint focus:bg-raised/50")} />
              </div>
              {!fixed && (
                <div className="w-7">
                  {!extra && (
                    <Button variant="ghost" size="icon" aria-label={`Remove ${p.name || "row"}`} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100" onClick={() => onChange(pairs.filter((_, n) => n !== i))}>
                      <Trash2 />
                    </Button>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
      {leaky.length > 0 && (
        <div className="p-2.5">
          <Note>
            {leaky.map((p) => p.name).join(", ")} {leaky.length === 1 ? "looks" : "look"} like a credential and would be saved as readable text in the workspace file. Use a secret variable or the Authorization settings to keep it in the credential store.
          </Note>
        </div>
      )}
    </div>
  );
}

export function VariableTable({ variables, onChange, known, label }: { variables: Variable[]; onChange: (v: Variable[]) => void; known?: Map<string, Known>; label: string }) {
  const all = [...variables, variable()];
  const set = (i: number, c: Partial<Variable>) => onChange(i < variables.length ? variables.map((v, n) => (n === i ? { ...v, ...c } : v)) : [...variables, variable(c)]);
  const names = variables.map((v) => v.name).filter(Boolean);
  return (
    <div>
      <div role="table" aria-label={label}>
        {all.map((v, i) => {
          const extra = i >= variables.length;
          const bad = Boolean(v.name) && !/^\w[\w.-]*$/.test(v.name);
          return (
            <div role="row" key={i} className={cn(row, !v.enabled && "opacity-50")}>
              <div className="w-8 pl-2">{!extra && <Checkbox checked={v.enabled} onCheckedChange={(c) => set(i, { enabled: c === true })} aria-label={`Use ${v.name || "this variable"}`} />}</div>
              <div role="cell" className="w-[28%] border-l border-border/70">
                <input value={v.name} aria-invalid={bad || names.filter((n) => n === v.name).length > 1} onChange={(e) => set(i, { name: e.target.value })} placeholder={extra ? "Name" : ""} aria-label={`Name ${i + 1}`} autoComplete="off" autoCapitalize="off" spellCheck={false} className={cn(cell, "outline-none placeholder:text-faint focus:bg-raised/50 aria-invalid:text-bad")} />
              </div>
              <div role="cell" className="flex min-w-0 flex-1 border-l border-border/70">
                {v.secret ? (
                  <input type="password" value={v.value} onChange={(e) => set(i, { value: e.target.value })} aria-label={`Secret value of ${v.name}`} placeholder="Kept in the credential store. Type to set or replace" autoComplete="off" className={cn(cell, "outline-none placeholder:text-faint focus:bg-raised/50")} />
                ) : (
                  <VarInput bare value={v.value} onChange={(value) => set(i, { value })} known={known} label={`Value of ${v.name || `row ${i + 1}`}`} placeholder={extra ? "Value" : ""} />
                )}
              </div>
              <div role="cell" className="w-[20%] border-l border-border/70">
                <input value={v.description} onChange={(e) => set(i, { description: e.target.value })} placeholder={extra ? "Description" : ""} aria-label={`Description of ${v.name || `row ${i + 1}`}`} className={cn(cell, "font-sans text-muted outline-none placeholder:text-faint focus:bg-raised/50")} />
              </div>
              <div className="flex w-28 shrink-0 items-center justify-end border-l border-border/70 pr-1 pl-2">
                {!extra && (
                  <>
                    <Checkbox checked={v.secret} onCheckedChange={(c) => set(i, { secret: c === true, value: c === true ? v.value : "" })}>
                      <span className="text-xs text-muted">Secret</span>
                    </Checkbox>
                    <Button variant="ghost" size="icon" aria-label={`Remove ${v.name || "variable"}`} className="-mr-0.5 opacity-0 group-hover:opacity-100 focus-visible:opacity-100" onClick={() => onChange(variables.filter((_, n) => n !== i))}>
                      <Trash2 />
                    </Button>
                  </>
                )}
              </div>
            </div>
          );
        })}
      </div>
      <p className="px-3 py-2 text-xs text-faint">Use a variable as {"{{name}}"}. Secret values are kept in the credential store of this computer and never in workspace files, so everybody who uses the workspace enters their own.</p>
    </div>
  );
}

export function Section({ title, children, actions, open: initial = true }: { title: ReactNode; children: ReactNode; actions?: ReactNode; open?: boolean }) {
  const [open, setOpen] = useState(initial);
  return (
    <section className="border-b">
      <header className="flex h-8 items-center gap-1 px-2">
        <button type="button" className="flex min-w-0 flex-1 items-center gap-1 text-left font-medium" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown className="size-3.5 text-faint" aria-hidden /> : <ChevronRight className="size-3.5 text-faint" aria-hidden />}
          <span className="truncate">{title}</span>
        </button>
        {actions}
      </header>
      {open && children}
    </section>
  );
}
export const AddButton = ({ children, onClick }: { children: ReactNode; onClick: () => void }) => (
  <Button size="sm" variant="ghost" onClick={onClick}>
    <Plus aria-hidden />
    {children}
  </Button>
);
export const Method = ({ children }: { children: string }) => <Badge className="font-mono">{children}</Badge>;
/** Header row of a tab: a title that can be edited, and actions. */
export function TabHeader({ title, onTitle, icon, children }: { title: string; onTitle?: (v: string) => void; icon?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex shrink-0 items-center gap-2 border-b px-3 py-2 [&>svg]:size-4 [&>svg]:shrink-0 [&>svg]:text-faint">
      {icon}
      {onTitle ? <input value={title} onChange={(e) => onTitle(e.target.value)} aria-label="Name" placeholder="Name" className="h-7 min-w-0 flex-1 rounded border border-transparent bg-transparent px-1.5 text-sm font-semibold hover:border-border focus:border-border focus:bg-background" /> : <h1 className="min-w-0 flex-1 truncate text-sm font-semibold">{title}</h1>}
      {children}
    </div>
  );
}
