import { BookOpen, FolderPlus, Search, Upload } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { call, toAppError } from "@/lib/api";
import { methodTone, plural } from "@/lib/format";
import type { AppError, Media, Operation, Overview } from "@/lib/types";
import { cn } from "@/lib/utils";
import { attempt, change, itemLabel, setLayout, toast, useApp, type ViewTab } from "@/store";
import { CopyButton, Empty, ErrorBox, Note, Split, TabHeader } from "./common";
import { Badge, Button } from "./ui";

export function SpecTab({ tab }: { tab: ViewTab }) {
  const w = useApp((s) => s.workspace);
  const [doc, setDoc] = useState<Overview | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [query, setQuery] = useState("");
  const [at, setAt] = useState<string | null>(null);
  const observed = tab.type === "observed";
  // Documentation of a collection follows its requests.
  const version = observed ? w?.nodes : w?.id;
  useEffect(() => {
    let on = true;
    const id = useApp.getState().workspace?.id;
    call<Overview>(observed ? "spec_from_collection" : "spec_read", observed ? { workspace: id, item: tab.item } : { workspace: id, name: tab.item }).then(
      (d) => on && (setDoc(d), setError(null)),
      (e: unknown) => on && setError(toAppError(e)),
    );
    return () => {
      on = false;
    };
  }, [tab.item, observed, version]);
  const groups = useMemo(() => {
    const q = query.trim().toLowerCase();
    const m = new Map<string, Operation[]>();
    for (const o of doc?.operations ?? []) if (!q || `${o.method} ${o.path} ${o.summary} ${o.id}`.toLowerCase().includes(q)) m.set(o.tag || "Operations", [...(m.get(o.tag || "Operations") ?? []), o]);
    return [...m];
  }, [doc, query]);
  if (error) return <ErrorBox error={error} />;
  if (!doc) return null;
  const key = (o: Operation) => `${o.method} ${o.path}`;
  const current = doc.operations.find((o) => key(o) === at);
  const errors = doc.issues.filter((i) => i.error).length;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <TabHeader icon={<BookOpen />} title={observed ? itemLabel(w, tab.item) : doc.title || tab.item}>
        <Badge>{doc.format}</Badge>
        {observed ? <Badge tone="warn">Observed from saved requests</Badge> : <Badge tone={errors ? "bad" : doc.issues.length ? "warn" : "ok"}>{errors ? plural(errors, "error") : doc.issues.length ? plural(doc.issues.length, "note") : "Structure is valid"}</Badge>}
        {observed ? (
          <Button
            onClick={() =>
              void attempt(async () => {
                const p = await call<string | null>("export_openapi", { workspace: w?.id, item: tab.item });
                if (p) toast(`Exported to ${p}`);
              })
            }
          >
            <Upload />
            Export OpenAPI
          </Button>
        ) : (
          <Button
            onClick={() =>
              void change("spec_generate", { name: tab.item }).then((id) => {
                if (!id) return;
                setLayout({ section: "collections", sidebar: true });
                toast("Collection created");
              })
            }
          >
            <FolderPlus />
            Create collection
          </Button>
        )}
      </TabHeader>
      <Split
        id="spec"
        direction="horizontal"
        initial={34}
        first={
          <>
            <div className="flex h-9 shrink-0 items-center gap-1.5 border-b px-3">
              <Search className="size-3.5 text-faint" aria-hidden />
              <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Find an operation" aria-label="Find an operation" className="w-full bg-transparent outline-none placeholder:text-faint" />
            </div>
            <div className="min-h-0 flex-1 overflow-auto pb-2">
              <button type="button" onClick={() => setAt(null)} className={cn("block h-8 w-full px-3 text-left font-medium hover:bg-raised", !current && "bg-raised")}>
                Overview
              </button>
              {groups.map(([tag, list]) => (
                <section key={tag}>
                  <h3 className="px-3 pt-2 pb-0.5 text-xs font-medium text-faint">{tag}</h3>
                  {list.map((o) => (
                    <button key={key(o)} type="button" onClick={() => setAt(key(o))} title={o.summary} className={cn("flex h-7 w-full items-center gap-2 px-3 text-left hover:bg-raised", key(o) === at && "bg-raised")}>
                      <span className={cn("w-12 shrink-0 font-mono text-[10px] font-semibold", methodTone(o.method))}>{o.method.toUpperCase()}</span>
                      <span className={cn("truncate font-mono text-xs", o.deprecated && "line-through")}>{o.path}</span>
                    </button>
                  ))}
                </section>
              ))}
            </div>
          </>
        }
        second={<div className="selectable min-h-0 flex-1 overflow-auto p-4">{current ? <OperationView key={at} o={current} /> : <About doc={doc} />}</div>}
      />
    </div>
  );
}
function About({ doc }: { doc: Overview }) {
  return (
    <div className="flex max-w-3xl flex-col gap-4">
      {doc.observed && <Note>This was written from the requests and examples that are saved here. It shows what was seen, not everything the API can do, and nobody has checked it against the server.</Note>}
      <div>
        <h2 className="text-base font-semibold">
          {doc.title} <span className="font-normal text-muted">{doc.version}</span>
        </h2>
        {doc.description && <p className="mt-1 whitespace-pre-wrap text-muted">{doc.description}</p>}
      </div>
      {doc.servers.length > 0 && (
        <div>
          <h3 className="font-medium">Servers</h3>
          {doc.servers.map((s) => (
            <p key={s} className="font-mono text-xs">
              {s}
            </p>
          ))}
        </div>
      )}
      {doc.security.length > 0 && (
        <div>
          <h3 className="font-medium">Authentication</h3>
          {doc.security.map(([n, d]) => (
            <p key={n} className="text-xs">
              <b className="font-mono">{n}</b> <span className="text-muted">{d}</span>
            </p>
          ))}
        </div>
      )}
      {doc.issues.length > 0 && (
        <div>
          <h3 className="font-medium">Validation</h3>
          <ul className="text-xs">
            {doc.issues.map((i, n) => (
              <li key={n} className="border-b py-1">
                <span className={i.error ? "text-bad" : "text-warn"}>{i.error ? "Error" : "Note"}</span> {i.message} <span className="font-mono text-faint">{i.at}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
      <p className="text-xs text-faint">The validation covers required parts, types, references, operation ids and path parameters. It is not a check against the complete official schema.</p>
    </div>
  );
}
const json = (v: unknown) => (typeof v === "string" ? v : JSON.stringify(v, null, 2));
function MediaView({ m }: { m: Media }) {
  const [schema, setSchema] = useState(m.example === null || m.example === undefined);
  const text = json(schema ? m.schema : m.example) ?? "";
  return (
    <div className="mt-1.5 rounded border border-border">
      <div className="flex h-7 items-center gap-1 border-b px-2 text-xs">
        <span className="flex-1 font-mono text-muted">{m.content_type}</span>
        {m.example !== null && m.example !== undefined && (
          <Button size="sm" variant="ghost" onClick={() => setSchema(!schema)}>
            {schema ? "Show example" : "Show schema"}
          </Button>
        )}
        <CopyButton text={text} />
      </div>
      <pre className="max-h-80 overflow-auto p-2 font-mono text-xs">{text}</pre>
    </div>
  );
}
function OperationView({ o }: { o: Operation }) {
  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <div>
        <h2 className="font-mono text-sm font-semibold break-all">
          <span className={methodTone(o.method)}>{o.method.toUpperCase()}</span> {o.path}
        </h2>
        {o.summary && <p className="mt-1">{o.summary}</p>}
        {o.deprecated && <Badge tone="warn">Deprecated</Badge>}
        {o.description && <p className="mt-1 whitespace-pre-wrap text-muted">{o.description}</p>}
        {o.security.length > 0 && <p className="mt-1 text-xs text-muted">Needs {o.security.join(" or ")}</p>}
      </div>
      {o.parameters.length > 0 && (
        <div>
          <h3 className="mb-1 font-medium">Parameters</h3>
          <table className="w-full text-xs">
            <tbody>
              {o.parameters.map((p) => (
                <tr key={`${p.place}-${p.name}`} className="border-t align-top">
                  <td className="py-1 pr-3 font-mono">
                    {p.name}
                    {p.required && <span className="text-bad"> required</span>}
                  </td>
                  <td className="py-1 pr-3 text-muted">{p.place}</td>
                  <td className="py-1 pr-3 font-mono text-muted">{p.kind}</td>
                  <td className="py-1 text-muted">{p.description}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {o.body.length > 0 && (
        <div>
          <h3 className="font-medium">Body</h3>
          {o.body.map((m) => (
            <MediaView key={m.content_type} m={m} />
          ))}
        </div>
      )}
      <div>
        <h3 className="font-medium">Responses</h3>
        {!o.responses.length && <Empty title="No responses described" />}
        {o.responses.map((r) => (
          <div key={r.status} className="mt-2">
            <p>
              <b className="font-mono">{r.status}</b> <span className="text-muted">{r.description}</span>
            </p>
            {r.content.map((m) => (
              <MediaView key={m.content_type} m={m} />
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}
