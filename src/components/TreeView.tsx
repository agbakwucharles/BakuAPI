import { ChevronDown, ChevronRight } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { childPath, parseJson, type JsonNode } from "@/lib/json";
import { cn } from "@/lib/utils";
import { parseXml, type XmlNode } from "@/lib/xml";
import { copy } from "./common";
import { Button } from "./ui";

const PAGE = 200;
const tones: Record<JsonNode["type"], string> = { string: "text-ok", number: "text-warn", literal: "text-info", object: "text-faint", array: "text-faint", variable: "text-accent" };

function Branch({ depth, head, open: initial, children, count }: { depth: number; head: ReactNode; open: boolean; children: (from: number, to: number) => ReactNode; count: number }) {
  const [open, setOpen] = useState(initial);
  const [shown, setShown] = useState(PAGE);
  return (
    <>
      <div className="group flex min-h-5.5 items-start hover:bg-raised/60" style={{ paddingLeft: depth * 16 }}>
        <button type="button" aria-label={open ? "Collapse" : "Expand"} aria-expanded={open} onClick={() => setOpen(!open)} className="mt-0.5 mr-0.5 text-faint">
          {open ? <ChevronDown className="size-3.5" /> : <ChevronRight className="size-3.5" />}
        </button>
        {head}
      </div>
      {open && children(0, Math.min(shown, count))}
      {open && count > shown && (
        <Button size="sm" variant="ghost" style={{ marginLeft: (depth + 1) * 16 }} onClick={() => setShown(shown + PAGE * 5)}>
          Show more ({count - shown} left)
        </Button>
      )}
    </>
  );
}

function JsonBranch({ node, path, depth, name }: { node: JsonNode; path: string; depth: number; name?: string }) {
  const label = (
    <button type="button" title={`${path}\nClick to copy the path`} onClick={() => void copy(path, "Path copied")} className={cn("mr-1.5 shrink-0 text-left", name === undefined ? "text-faint" : "text-info")}>
      {name ?? "$"}
      <span className="text-faint">:</span>
    </button>
  );
  const kids = node.children;
  if (!kids)
    return (
      <div className="flex min-h-5.5 items-start hover:bg-raised/60" style={{ paddingLeft: depth * 16 + 16 }}>
        {label}
        <span className={cn("selectable min-w-0 break-all whitespace-pre-wrap", tones[node.type])}>{node.raw.length > 5000 ? `${node.raw.slice(0, 5000)}…` : node.raw}</span>
      </div>
    );
  return (
    <Branch
      depth={depth}
      open={depth < 2 && kids.length <= PAGE}
      count={kids.length}
      head={
        <>
          {label}
          <span className="text-faint">{node.type === "object" ? `{ ${kids.length} }` : `[ ${kids.length} ]`}</span>
        </>
      }
    >
      {(from, to) => kids.slice(from, to).map((k, i) => <JsonBranch key={i} node={k} depth={depth + 1} name={k.key ?? String(i)} path={childPath(path, k.key ?? i)} />)}
    </Branch>
  );
}
function XmlBranch({ node, depth }: { node: XmlNode; depth: number }) {
  const head = (
    <span className="selectable min-w-0 break-all">
      <span className="text-info">{node.name}</span>
      {node.attributes.map(([n, v]) => (
        <span key={n}>
          {" "}
          <span className="text-warn">{n}</span>=<span className="text-ok">"{v}"</span>
        </span>
      ))}
      {node.text && <span className="ml-2">{node.text}</span>}
    </span>
  );
  if (!node.children.length)
    return (
      <div className="flex min-h-5.5 items-start hover:bg-raised/60" style={{ paddingLeft: depth * 16 + 16 }}>
        {head}
      </div>
    );
  return (
    <Branch depth={depth} open={depth < 3} count={node.children.length} head={head}>
      {(from, to) => node.children.slice(from, to).map((c, i) => <XmlBranch key={i} node={c} depth={depth + 1} />)}
    </Branch>
  );
}
export function TreeView({ text, kind }: { text: string; kind: "json" | "xml" }) {
  const root = useMemo(() => {
    try {
      return kind === "json" ? { json: parseJson(text) } : { xml: parseXml(text) };
    } catch (e) {
      return { error: (e as Error).message };
    }
  }, [text, kind]);
  return (
    <div className="h-full overflow-auto p-2 font-mono text-xs leading-5.5">
      {root.error && <p className="p-1 font-sans text-muted">The body cannot be shown as a tree. {root.error}.</p>}
      {root.json && <JsonBranch node={root.json} path="$" depth={0} />}
      {root.xml && <XmlBranch node={root.xml} depth={0} />}
    </div>
  );
}
