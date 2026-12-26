import { FileUp, TriangleAlert } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { call, toAppError } from "@/lib/api";
import { plural } from "@/lib/format";
import { toFolder, toRequest } from "@/lib/model";
import type { AppError, Draft, Found, ImportNote, Preview } from "@/lib/types";
import { cn } from "@/lib/utils";
import { attempt, change, createWorkspace, draftOf, itemLabel, openDialog, openRequest, setLayout, toast, useApp, type Dialog as D, type RequestTab } from "@/store";
import { Code, copy, ErrorBox, Note } from "./common";
import { HeaderList } from "./Response";
import { Badge, Button, Checkbox, Dialog, Field, Input, Select } from "./ui";

const close = () => openDialog(null);

export function Dialogs() {
  const d = useApp((s) => s.dialog);
  if (!d) return null;
  switch (d.type) {
    case "confirm":
      return (
        <Dialog
          open
          onClose={() => d.done(false)}
          title={d.title}
          description={d.text}
          footer={
            <>
              <Button onClick={() => d.done(false)}>Cancel</Button>
              <Button autoFocus variant={d.danger ? "primary" : "default"} onClick={() => d.done(true)}>
                {d.action}
              </Button>
            </>
          }
        />
      );
    case "prompt":
      return <Prompt d={d} />;
    case "scripts":
      return <Scripts d={d} />;
    case "save":
      return <SaveAs d={d} />;
    case "import":
      return <Import text={d.text} />;
    case "code":
      return <CodeDialog tab={d.tab} />;
    case "preview":
      return <PreviewDialog tab={d.tab} />;
    case "workspace":
      return <NewWorkspace />;
  }
}

function Prompt({ d }: { d: Extract<D, { type: "prompt" }> }) {
  const [v, setV] = useState(d.value);
  return (
    <Dialog
      open
      onClose={() => d.done(null)}
      title={d.title}
      footer={
        <Button variant="primary" disabled={!v.trim()} onClick={() => d.done(v)}>
          {d.action}
        </Button>
      }
    >
      <Field label={d.label}>
        <Input autoFocus value={v} onFocus={(e) => e.target.select()} onChange={(e) => setV(e.target.value)} onKeyDown={(e) => e.key === "Enter" && v.trim() && d.done(v)} />
      </Field>
    </Dialog>
  );
}
function Scripts({ d }: { d: Extract<D, { type: "scripts" }> }) {
  return (
    <Dialog
      wide
      open
      onClose={() => d.done(null)}
      title="Allow these scripts?"
      description="They came with an import or from outside of BakuAPI and have never run on this computer. Scripts cannot reach files, programs or the network, but they can change the request and read your variables that are not secret."
      footer={
        <>
          <Button onClick={() => d.done(null)}>Cancel</Button>
          <Button onClick={() => d.done("skip")}>Send without scripts</Button>
          <Button variant="primary" onClick={() => d.done("allow")}>
            Allow and send
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {d.scripts.map(([label, code], i) => (
          <div key={i} className="rounded border border-border">
            <p className="border-b px-2 py-1 text-xs text-muted">{label}</p>
            <pre className="selectable max-h-72 overflow-auto p-2 font-mono text-xs whitespace-pre-wrap">{code}</pre>
          </div>
        ))}
      </div>
    </Dialog>
  );
}
function SaveAs({ d }: { d: Extract<D, { type: "save" }> }) {
  const w = useApp((s) => s.workspace);
  const tab = useApp((s) => s.tabs.find((t) => t.id === d.tab));
  const list = (w?.nodes ?? []).filter((n) => n.item.node === "folder").map((n) => ({ value: n.item.id, label: itemLabel(w, n.item.id) })).sort((a, b) => a.label.localeCompare(b.label));
  const preset = tab?.type === "request" && list.some((l) => l.value === tab.parent) ? tab.parent! : (list[0]?.value ?? "");
  const [name, setName] = useState(d.name);
  const [parent, setParent] = useState(preset);
  const [collection, setCollection] = useState("My collection");
  const done = async () => {
    let to = parent;
    if (!to) {
      const id = await attempt(() => call<{ id: string }>("item_add", { workspace: w?.id, parent: null, item: { node: "folder", ...toFolder({ name: collection }) } }));
      if (!id) return;
      to = id.id;
    }
    d.done({ name: name.trim(), parent: to });
  };
  return (
    <Dialog
      open
      onClose={() => d.done(null)}
      title="Save request"
      footer={
        <Button variant="primary" disabled={!name.trim() || (!parent && !collection.trim())} onClick={() => void done()}>
          Save
        </Button>
      }
    >
      <div className="flex flex-col gap-3">
        <Field label="Name">
          <Input autoFocus value={name} onFocus={(e) => e.target.select()} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && name.trim() && void done()} />
        </Field>
        {list.length > 0 && (
          <Field label="Save in">
            <Select label="Save in" value={parent} onChange={setParent} options={[...list, { value: "", label: "New collection…" }]} />
          </Field>
        )}
        {!parent && (
          <Field label="Name of the new collection">
            <Input value={collection} onChange={(e) => setCollection(e.target.value)} />
          </Field>
        )}
      </div>
    </Dialog>
  );
}
function NewWorkspace() {
  const [name, setName] = useState("");
  const [folder, setFolder] = useState<string | null>(null);
  const done = async () => {
    if (await createWorkspace(name.trim(), folder)) {
      close();
      setLayout({ section: "collections", sidebar: true });
    }
  };
  return (
    <Dialog
      open
      onClose={close}
      title="New workspace"
      footer={
        <Button variant="primary" disabled={!name.trim()} onClick={() => void done()}>
          Create
        </Button>
      }
    >
      <div className="flex flex-col gap-3">
        <Field label="Name">
          <Input autoFocus value={name} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && name.trim() && void done()} />
        </Field>
        <Field label="Folder" hint="A workspace is a folder with readable YAML files. Choose one inside a Git repository to share it with others.">
          <span className="flex items-center gap-2">
            <span className={cn("flex-1 truncate font-mono text-xs", !folder && "text-faint")}>{folder ?? "In the data folder of BakuAPI"}</span>
            <Button onClick={() => void attempt(() => call<string | null>("pick_folder")).then((f) => f && setFolder(f))}>Choose</Button>
          </span>
        </Field>
      </div>
    </Dialog>
  );
}

const Notes = ({ notes }: { notes: ImportNote[] }) => (
  <ul className="selectable max-h-56 overflow-auto rounded border border-border text-xs">
    {notes.map((n, i) => (
      <li key={i} className="flex gap-2 border-b px-2 py-1 last:border-0">
        <Badge tone={n.level === "unsupported" ? "bad" : "warn"}>{n.level === "unsupported" ? "Left out" : "Changed"}</Badge>
        <span className="min-w-0">
          {n.item && <b className="break-words">{n.item}: </b>}
          {n.message}
        </span>
      </li>
    ))}
  </ul>
);
function Import({ text: initial }: { text?: string }) {
  const w = useApp((s) => s.workspace);
  const [text, setText] = useState(initial ?? "");
  const [found, setFound] = useState<Found | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [spec, setSpec] = useState(true);
  const [busy, setBusy] = useState(false);
  const started = useRef(false);
  const curl = /^\s*(\$\s*)?curl(\.exe)?\s/i.test(text);
  const read = async (t: string | null) => {
    setError(null);
    setBusy(true);
    try {
      if (t !== null && curl) {
        const r = await call<{ request: unknown; notes: ImportNote[] }>("curl_parse", { text: t });
        openRequest(toRequest(r.request));
        close();
        if (r.notes.length) toast("Some options of the command have no equivalent", "bad", r.notes.map((n) => n.message).join(" "));
        return;
      }
      const f = await call<Found | null>("import_read", { text: t });
      if (f) setFound(f);
    } catch (e) {
      setError(toAppError(e));
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    if (!initial || started.current) return;
    started.current = true;
    void Promise.resolve().then(() => read(initial));
    // The text of the URL bar is read once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  if (!w)
    return (
      <Dialog open onClose={close} title="Import">
        <p>Create or open a workspace first.</p>
      </Dialog>
    );
  const apply = async () => {
    if (!found) return;
    setBusy(true);
    const id = await change("import_apply", { id: found.id, keepSpec: spec });
    setBusy(false);
    if (id === undefined) return;
    close();
    setLayout({ section: found.requests ? "collections" : found.environments.length ? "environments" : "docs", sidebar: true });
    toast("Imported", "ok", found.scripts ? "Scripts run only after you have allowed them." : null);
  };
  const facts: [string, string][] = found
    ? [
        ["Format", found.format],
        ["Collections", found.collections.join(", ")],
        ["Requests", String(found.requests)],
        ["Environments", found.environments.join(", ")],
        ["Mock servers", found.mocks ? String(found.mocks) : ""],
        ["Variables", found.variables ? String(found.variables) : ""],
      ]
    : [];
  const lost = found?.notes.filter((n) => n.level === "unsupported").length ?? 0;
  return (
    <Dialog
      wide
      open
      onClose={close}
      title="Import"
      description={found ? `Nothing has been saved yet. This would be added to "${w.manifest.item.name}".` : "Postman collection or environment, OpenAPI or Swagger, HAR, cURL, or a BakuAPI file"}
      footer={
        found ? (
          <>
            <Button onClick={() => setFound(null)}>Back</Button>
            <Button variant="primary" busy={busy} onClick={() => void apply()}>
              Import
            </Button>
          </>
        ) : (
          <>
            <Button busy={busy} onClick={() => void read(null)}>
              <FileUp />
              Choose a file
            </Button>
            <Button variant="primary" busy={busy} disabled={!text.trim()} onClick={() => void read(text)}>
              {curl ? "Open as request" : "Read text"}
            </Button>
          </>
        )
      }
    >
      {found ? (
        <div className="flex flex-col gap-3">
          <dl className="grid grid-cols-[8rem_1fr] gap-y-1">
            {facts.map(
              ([n, v]) =>
                v && (
                  <div key={n} className="contents">
                    <dt className="text-muted">{n}</dt>
                    <dd className="break-words">{v}</dd>
                  </div>
                ),
            )}
          </dl>
          {found.scripts > 0 && <Note>{plural(found.scripts, "script")} included. None runs before you have read and allowed it. Scripts of other applications are kept as comments, because they use functions that do not exist here.</Note>}
          {found.has_spec && (
            <Checkbox checked={spec} onCheckedChange={(c) => setSpec(c === true)}>
              Keep the specification as API documentation
            </Checkbox>
          )}
          <h3 className="flex items-center gap-1.5 font-medium">
            {lost > 0 && <TriangleAlert className="size-3.5 text-warn" aria-hidden />}
            Compatibility report
          </h3>
          {found.notes.length ? <Notes notes={found.notes} /> : <p className="text-xs text-ok">Everything in this file is supported.</p>}
        </div>
      ) : (
        <>
          {error && <ErrorBox error={error} />}
          <textarea autoFocus aria-label="Text to import" value={text} onChange={(e) => setText(e.target.value)} spellCheck={false} placeholder="Paste a cURL command or the content of a file" className="h-56 w-full rounded border border-border bg-background p-2 font-mono text-xs" />
          <p className="mt-1 text-xs text-faint">Imports are only read. No request is sent and no command or script is run.</p>
        </>
      )}
    </Dialog>
  );
}

const draftById = (id: string): Draft | null => {
  const t = useApp.getState().tabs.find((t): t is RequestTab => t.id === id && t.type === "request");
  return t ? draftOf(t) : null;
};
function CodeDialog({ tab }: { tab: string }) {
  const languages = useApp((s) => s.info?.languages ?? []);
  const [target, setTarget] = useState(languages[0]?.id ?? "curl");
  const [real, setReal] = useState(false);
  const [out, setOut] = useState<{ code: string; language: string } | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  useEffect(() => {
    let on = true;
    call<{ code: string; language: string }>("codegen_make", { draft: draftById(tab), target, real }).then(
      (o) => on && (setOut(o), setError(null)),
      (e: unknown) => on && (setError(toAppError(e)), setOut(null)),
    );
    return () => {
      on = false;
    };
  }, [tab, target, real]);
  return (
    <Dialog
      wide
      open
      onClose={close}
      title="Generate code"
      footer={
        <>
          <Checkbox className="mr-auto self-center" checked={real} onCheckedChange={(c) => setReal(c === true)}>
            Include real credentials
          </Checkbox>
          <Button variant="primary" disabled={!out} onClick={() => out && void copy(out.code)}>
            Copy
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-2">
        <Select label="Language" className="w-64" value={target} onChange={setTarget} options={languages.map((l) => ({ value: l.id, label: l.label }))} />
        {real && <Note>The code contains your credentials as readable text. Do not share it.</Note>}
        {error && <ErrorBox error={error} />}
        {out && (
          <div className="h-80 rounded border border-border">
            <Code key={out.language} label="Generated code" language={out.language} value={out.code} />
          </div>
        )}
      </div>
    </Dialog>
  );
}
function PreviewDialog({ tab }: { tab: string }) {
  const [p, setP] = useState<Preview | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  useEffect(() => {
    let on = true;
    call<Preview>("preview", { draft: draftById(tab) }).then(
      (p) => on && setP(p),
      (e: unknown) => on && setError(toAppError(e)),
    );
    return () => {
      on = false;
    };
  }, [tab]);
  return (
    <Dialog wide open onClose={close} title="What will be sent" description="With all variables filled in and credentials hidden. Changes by scripts are not included.">
      {error && <ErrorBox error={error} />}
      {p && (
        <div className="flex flex-col gap-3">
          {p.error && <Note>{p.error}</Note>}
          <p className="selectable font-mono text-xs break-all">
            <b>{p.method}</b> {p.url}
          </p>
          <HeaderList headers={p.headers} />
          {p.body && <pre className="selectable max-h-48 overflow-auto rounded border border-border p-2 font-mono text-xs break-all whitespace-pre-wrap">{p.body}</pre>}
          <h3 className="font-medium">Variables</h3>
          {!p.used.length && <p className="text-xs text-muted">This request uses none.</p>}
          {p.used.length > 0 && (
            <table className="selectable w-full text-xs">
              <tbody>
                {p.used.map((u) => (
                  <tr key={u.name} className="border-t align-top">
                    <th scope="row" className="py-1 pr-3 text-left font-mono font-medium">
                      {u.name}
                    </th>
                    <td className="py-1 pr-3 break-all">{u.error ? <span className="text-bad">{u.error}</span> : u.secret ? <span className="text-muted">secret value</span> : <span className="font-mono">{u.value}</span>}</td>
                    <td className="py-1 text-muted">{u.source}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
    </Dialog>
  );
}
