import { FileUp, Trash2, WandSparkles, X } from "lucide-react";
import { useRef } from "react";
import { format, type EditorHandle } from "@/lib/actions";
import { bodyText, newBody, part } from "@/lib/model";
import type { Body, Part } from "@/lib/types";
import type { Known } from "@/lib/vars";
import { Code, PairTable, VarInput } from "./common";
import { pickFile } from "./config";
import { Button, Checkbox, Field, IconButton, Select } from "./ui";

const TYPES: { value: Body["type"]; label: string }[] = [
  { value: "none", label: "No body" },
  { value: "json", label: "JSON" },
  { value: "form", label: "Form (URL-encoded)" },
  { value: "multipart", label: "Multipart form" },
  { value: "xml", label: "XML" },
  { value: "text", label: "Text" },
  { value: "html", label: "HTML" },
  { value: "raw", label: "Raw with own type" },
  { value: "binary", label: "File" },
];
const languages: Partial<Record<Body["type"], string>> = { json: "json", xml: "xml", html: "html", text: "plaintext", raw: "plaintext" };

export function BodyEditor({ body, onChange, known }: { body: Body; onChange: (b: Body) => void; known: Map<string, Known> }) {
  const editor = useRef<EditorHandle>(null);
  const language = languages[body.type];
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b px-2 py-1.5">
        <Select label="Body type" className="w-44" value={body.type} onChange={(t) => onChange(newBody(t as Body["type"], bodyText(body)))} options={TYPES} />
        {body.type === "raw" && (
          <div className="w-64">
            <VarInput label="Content type" value={body.content_type} onChange={(content_type) => onChange({ ...body, content_type })} known={known} placeholder="Content-Type" />
          </div>
        )}
        {(body.type === "json" || body.type === "xml") && (
          <Button size="sm" className="ml-auto" onClick={() => format(editor.current)}>
            <WandSparkles />
            Format
          </Button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {body.type === "none" && <p className="p-3 text-muted">This request has no body.</p>}
        {"text" in body && language && <Code key={body.type} label="Body" language={language} value={body.text} onChange={(text) => onChange({ ...body, text })} known={known} onReady={(e) => void (editor.current = e)} />}
        {body.type === "form" && <PairTable label="Form fields" pairs={body.fields} onChange={(fields) => onChange({ ...body, fields })} known={known} warnSecrets />}
        {body.type === "multipart" && <Parts parts={body.parts} onChange={(parts) => onChange({ ...body, parts })} known={known} />}
        {body.type === "binary" && (
          <div className="flex max-w-xl flex-col gap-3 p-3">
            <Field label="File">
              <span className="flex gap-1.5">
                <span className="flex h-7 min-w-0 flex-1 items-center truncate rounded border border-border bg-background px-2 font-mono text-xs">{body.path || <span className="text-faint">No file chosen</span>}</span>
                <Button onClick={() => void pickFile().then((path) => path && onChange({ ...body, path }))}>
                  <FileUp />
                  Choose
                </Button>
              </span>
            </Field>
            <Field label="Content type" hint="Empty: application/octet-stream">
              <VarInput label="Content type" value={body.content_type} onChange={(content_type) => onChange({ ...body, content_type })} known={known} />
            </Field>
          </div>
        )}
      </div>
    </div>
  );
}

function Parts({ parts, onChange, known }: { parts: Part[]; onChange: (p: Part[]) => void; known: Map<string, Known> }) {
  const all = [...parts, part()];
  const set = (i: number, c: Partial<Part>) => onChange(i < parts.length ? parts.map((p, n) => (n === i ? { ...p, ...c } : p)) : [...parts, part(c)]);
  return (
    <div role="table" aria-label="Parts">
      {all.map((p, i) => {
        const extra = i >= parts.length;
        const label = p.name || `row ${i + 1}`;
        return (
          <div role="row" key={i} className="group flex items-center border-b border-border/70">
            <div className="w-8 pl-2">{!extra && <Checkbox checked={p.enabled} onCheckedChange={(c) => set(i, { enabled: c === true })} aria-label={`Use ${label}`} />}</div>
            <div role="cell" className="flex w-[30%] border-l border-border/70">
              <VarInput bare label={`Name ${i + 1}`} value={p.name} onChange={(name) => set(i, { name })} known={known} placeholder={extra ? "Name" : ""} />
            </div>
            <div role="cell" className="flex min-w-0 flex-1 items-center border-l border-border/70">
              {p.file ? (
                <span className="flex min-w-0 flex-1 items-center gap-1 px-2 font-mono text-xs">
                  <FileUp className="size-3.5 shrink-0 text-faint" aria-hidden />
                  <span className="truncate" title={p.file}>
                    {p.file}
                  </span>
                  <Button variant="ghost" size="sm" className="px-1" aria-label={`Remove the file of ${label}`} onClick={() => set(i, { file: "" })}>
                    <X />
                  </Button>
                </span>
              ) : (
                <>
                  <VarInput bare label={`Value of ${label}`} value={p.value} onChange={(value) => set(i, { value })} known={known} placeholder={extra ? "Value or file" : ""} />
                  <IconButton label="Choose a file" onClick={() => void pickFile().then((file) => file && set(i, { file, value: "" }))}>
                    <FileUp />
                  </IconButton>
                </>
              )}
            </div>
            <div role="cell" className="flex w-[22%] border-l border-border/70">
              <VarInput bare label={`Content type of ${label}`} value={p.content_type} onChange={(content_type) => set(i, { content_type })} known={known} placeholder={extra ? "Content type" : ""} />
            </div>
            <div className="w-7">
              {!extra && (
                <Button variant="ghost" size="icon" aria-label={`Remove ${label}`} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100" onClick={() => onChange(parts.filter((_, n) => n !== i))}>
                  <Trash2 />
                </Button>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}
