import { BookmarkPlus, CircleCheck, CircleX, Columns2, Copy, Download, Rows2, Search, Send } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { find, type EditorHandle } from "@/lib/actions";
import { call } from "@/lib/api";
import { bytes, duration, plural, statusTone } from "@/lib/format";
import { formatJson } from "@/lib/json";
import { pair } from "@/lib/model";
import { keysOf, show } from "@/lib/shortcuts";
import type { ResponseInfo, Sent, TestResult, Timing } from "@/lib/types";
import { cn } from "@/lib/utils";
import { formatXml } from "@/lib/xml";
import { attempt, edit, openDialog, setLayout, stop, toast, useApp, type RequestTab } from "@/store";
import { Code, copy, Empty, ErrorBox, Note } from "./common";
import { TreeView } from "./TreeView";
import { Button, IconButton, Tabs, TabsContent, TabsList } from "./ui";

const LIMIT = 2_000_000;
type Mode = "pretty" | "raw" | "tree" | "preview";
const languages: Partial<Record<ResponseInfo["kind"], string>> = { json: "json", xml: "xml", html: "html" };

export function SplitToggle() {
  const split = useApp((s) => s.layout.split);
  return (
    <IconButton label={split === "vertical" ? "Response on the right" : "Response below"} onClick={() => setLayout({ split: split === "vertical" ? "horizontal" : "vertical" })}>
      {split === "vertical" ? <Columns2 /> : <Rows2 />}
    </IconButton>
  );
}

export function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(since);
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 100);
    return () => clearInterval(t);
  }, []);
  return <span className="tabular-nums">{(Math.max(0, now - since) / 1000).toFixed(1)} s</span>;
}

export function ResponseView({ tab }: { tab: RequestTab }) {
  const live = useApp((s) => s.live[tab.id]);
  const keys = useApp((s) => s.settings?.shortcuts);
  if (live?.busy)
    return (
      <div className="appear-late h-full">
        <Empty title="Waiting for the response…">
          <p>
            <Elapsed since={live.startedAt ?? 0} />
          </p>
          <Button onClick={() => stop(tab.id)}>Cancel</Button>
        </Empty>
      </div>
    );
  if (live?.error)
    return (
      <>
        <div className="flex h-9 shrink-0 items-center border-b px-3">
          <span className="flex-1 font-medium text-bad">Request failed</span>
          <SplitToggle />
        </div>
        <ErrorBox error={live.error}>
          {live.error.kind === "variables" && (
            <Button size="sm" className="mt-2" onClick={() => openDialog({ type: "preview", tab: tab.id })}>
              Show the variables
            </Button>
          )}
        </ErrorBox>
      </>
    );
  if (!live?.sent)
    return (
      <Empty icon={<Send />} title="No response yet">
        <p>Press {show(keysOf("send", keys ?? {}))} to send the request.</p>
      </Empty>
    );
  return <Loaded key={live.sent.id} sent={live.sent} tab={tab} />;
}

function Loaded({ sent, tab }: { sent: Sent; tab: RequestTab }) {
  const r = sent.response;
  const failed = sent.tests.filter((t) => !t.passed).length;
  const saveExample = () =>
    attempt(async () => {
      const b = await call<{ text: string; truncated: boolean }>("body_text", { id: sent.id, limit: 200_000 });
      if (b.truncated) return toast("The response is too large for an example", "bad");
      const headers = r.headers.filter(([n]) => n.toLowerCase() === "content-type").map(([name, value]) => pair({ name, value }));
      edit<RequestTab>(tab.id, (d) => ({ ...d, examples: [...d.examples, { name: `${r.status} ${r.status_text}`.trim(), status: r.status, headers, body: b.text }] }));
      toast("Added to the examples of this request", "ok", "Save the request to keep it. The body becomes part of the workspace file.");
    });
  return (
    <Tabs defaultValue={sent.script_error || failed ? "tests" : "body"} className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center border-b">
        <TabsList
          className="min-w-0 flex-1 border-0"
          items={[
            { value: "body", label: "Body" },
            { value: "headers", label: "Headers", count: r.headers.length },
            { value: "cookies", label: "Cookies", count: r.cookies.length },
            { value: "tests", label: failed || sent.script_error ? "Tests ✕" : "Tests", count: sent.tests.length },
            { value: "timing", label: "Timing" },
            { value: "sent", label: "Sent request" },
            { value: "console", label: "Console", count: sent.logs.length },
          ]}
        />
        <div className="flex shrink-0 items-center gap-2.5 pr-1.5 pl-2 text-xs whitespace-nowrap">
          <span data-testid="status" className={cn("font-mono font-semibold", statusTone(r.status))}>
            {r.status} {r.status_text}
          </span>
          <span className="text-muted tabular-nums">{duration(r.timing.total)}</span>
          <span className="text-muted tabular-nums" title={`${bytes(r.transferred)} transferred, ${bytes(r.header_size)} of headers`}>
            {bytes(r.size)}
          </span>
          <IconButton label="Save as example" onClick={() => void saveExample()}>
            <BookmarkPlus />
          </IconButton>
          <SplitToggle />
        </div>
      </div>
      {(r.incomplete || r.tls?.exception || r.warnings.length > 0) && (
        <div className="flex shrink-0 flex-col gap-1 border-b p-2">
          {r.incomplete && <Note>The body is incomplete: {r.incomplete}</Note>}
          {r.tls?.exception && <Note>The certificate of this server is not valid ({r.tls.exception}). It was accepted because of your exception for this host.</Note>}
          {r.warnings.map((w) => (
            <Note key={w}>{w}</Note>
          ))}
        </div>
      )}
      <TabsContent value="body" className="flex min-h-0 flex-1 flex-col">
        <BodyView id={sent.id} info={r} />
      </TabsContent>
      <TabsContent value="headers" className="min-h-0 flex-1 overflow-auto">
        <HeaderList headers={r.headers} />
        <Browser headers={r.headers} />
      </TabsContent>
      <TabsContent value="cookies" className="min-h-0 flex-1 overflow-auto">
        <Cookies info={r} />
      </TabsContent>
      <TabsContent value="tests" className="min-h-0 flex-1 overflow-auto p-2">
        {sent.script_error && (
          <div className="mb-2">
            <Note>{sent.script_error}</Note>
          </div>
        )}
        <Tests tests={sent.tests} />
      </TabsContent>
      <TabsContent value="timing" className="min-h-0 flex-1 overflow-auto p-3">
        <TimingView info={r} />
      </TabsContent>
      <TabsContent value="sent" className="min-h-0 flex-1 overflow-auto">
        <p className="selectable border-b px-3 py-2 font-mono text-xs break-all">
          <b>{r.sent.method}</b> {r.sent.url}
        </p>
        <HeaderList headers={r.sent.headers} />
        {r.sent.body && <pre className="selectable p-3 font-mono text-xs break-all whitespace-pre-wrap">{r.sent.body}</pre>}
        <p className="px-3 py-2 text-xs text-faint">Credentials are hidden here. The server received the real values.</p>
      </TabsContent>
      <TabsContent value="console" className="min-h-0 flex-1 overflow-auto p-2">
        {sent.logs.length ? <pre className="selectable font-mono text-xs whitespace-pre-wrap">{sent.logs.join("\n")}</pre> : <p className="p-1 text-muted">Scripts wrote nothing with console.log.</p>}
      </TabsContent>
    </Tabs>
  );
}

export function Tests({ tests }: { tests: TestResult[] }) {
  if (!tests.length) return <p className="p-1 text-muted">This request has no tests. Add them in the Tests tab of the request.</p>;
  return (
    <ul className="selectable">
      {tests.map((t, i) => (
        <li key={i} className="flex items-start gap-2 px-1 py-1">
          {t.passed ? <CircleCheck className="mt-0.5 size-3.5 shrink-0 text-ok" aria-label="Passed" /> : <CircleX className="mt-0.5 size-3.5 shrink-0 text-bad" aria-label="Failed" />}
          <span className="min-w-0 flex-1 break-words">
            {t.name}
            {!t.passed && t.message && <span className="block text-xs text-bad">{t.message}</span>}
          </span>
          <span className="text-xs text-faint">{t.source}</span>
        </li>
      ))}
    </ul>
  );
}

export const HeaderList = ({ headers }: { headers: [string, string][] }) => (
  <table className="selectable w-full table-fixed font-mono text-xs">
    <tbody>
      {headers.map(([n, v], i) => (
        <tr key={i} className="border-b border-border/70 align-top">
          <th scope="row" className="w-[34%] px-3 py-1 text-left font-medium break-words">
            {n}
          </th>
          <td className="px-2 py-1 break-all text-muted">{v}</td>
        </tr>
      ))}
    </tbody>
  </table>
);
function Browser({ headers }: { headers: [string, string][] }) {
  const origin = headers.find(([n]) => n.toLowerCase() === "access-control-allow-origin")?.[1];
  return (
    <div className="p-3">
      <Note tone="info">
        BakuAPI is not a browser, so CORS does not apply to it.{" "}
        {origin === "*" ? "Pages of every origin could read this response, as long as the request needs no cookies." : origin ? `In a browser, only pages of ${origin} could read this response.` : "In a browser, pages of other origins could not read this response, because it has no Access-Control-Allow-Origin header."}
      </Note>
    </div>
  );
}
function Cookies({ info }: { info: ResponseInfo }) {
  if (!info.cookies.length) return <p className="p-3 text-muted">The response set no cookies. Cookies of this workspace are listed in Settings.</p>;
  return (
    <table className="selectable w-full text-xs">
      <thead>
        <tr className="border-b text-left text-muted">
          {["Name", "Value", "Domain", "Path", "Expires", "Flags"].map((h) => (
            <th key={h} className="px-3 py-1.5 font-medium">
              {h}
            </th>
          ))}
        </tr>
      </thead>
      <tbody className="font-mono">
        {info.cookies.map((c, i) => (
          <tr key={i} className="border-b border-border/70 align-top">
            <td className="px-3 py-1">{c.name}</td>
            <td className="max-w-64 px-3 py-1 break-all">{c.value}</td>
            <td className="px-3 py-1">{c.domain}</td>
            <td className="px-3 py-1">{c.path}</td>
            <td className="px-3 py-1">{c.expires ?? "Session"}</td>
            <td className="px-3 py-1">{[c.secure && "Secure", c.http_only && "HttpOnly"].filter(Boolean).join(", ")}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function TimingView({ info }: { info: ResponseInfo }) {
  const t = info.timing;
  const before = (t.dns ?? 0) + (t.connect ?? 0) + (t.tls ?? 0);
  const parts: { key: keyof Timing; label: string; ms: number | null }[] = [
    { key: "dns", label: "Name lookup", ms: t.dns },
    { key: "connect", label: "Connection", ms: t.connect },
    { key: "tls", label: "TLS handshake", ms: t.tls },
    { key: "first_byte", label: "Waiting for the server", ms: t.first_byte === null ? null : Math.max(0, t.first_byte - before) },
    { key: "download", label: "Download", ms: t.download },
  ];
  let start = 0;
  const cert = info.tls?.certificate;
  const facts: [string, string | null | undefined][] = [
    ["Protocol", info.version],
    ["Server address", info.remote],
    ["Transferred", `${bytes(info.transferred)} of body, ${bytes(info.header_size)} of headers`],
    ["Connections", String(t.connections)],
    ["Certificate", cert && `${cert.subject}, issued by ${cert.issuer}`],
    ["Valid", cert && `${cert.not_before} to ${cert.not_after}`],
  ];
  return (
    <div className="selectable flex max-w-3xl flex-col gap-4">
      <table className="w-full text-xs">
        <tbody>
          {parts.map((p) => {
            const at = start;
            start += p.ms ?? 0;
            const note = t.notes[p.key];
            return (
              <tr key={p.key}>
                <th scope="row" className="w-44 py-1 text-left font-medium">
                  {p.label}
                </th>
                <td className="w-24 pr-3 text-right tabular-nums">{p.ms === null ? <span className="text-faint">not available</span> : duration(p.ms)}</td>
                <td>{p.ms === null ? <span className="text-faint">{note}</span> : <span className={cn("block h-2.5 min-w-px rounded-[2px] bg-series-1")} style={{ marginLeft: `${(at / t.total) * 100}%`, width: `${Math.min(100, (p.ms / t.total) * 100)}%` }} title={note} />}</td>
              </tr>
            );
          })}
          <tr className="border-t font-semibold">
            <th scope="row" className="py-1.5 text-left">
              Total
            </th>
            <td className="pr-3 text-right tabular-nums">{duration(t.total)}</td>
            <td className="font-normal text-faint">{t.notes.proxy ?? "Every request opens its own connections, so times are comparable"}.</td>
          </tr>
        </tbody>
      </table>
      {info.hops.length > 0 && (
        <div>
          <h3 className="mb-1 font-medium">{plural(info.hops.length, "redirect")}</h3>
          <ol className="font-mono text-xs">
            {info.hops.map((h, i) => (
              <li key={i} className="py-0.5 break-all">
                <span className={statusTone(h.status)}>{h.status}</span> {h.method} {h.url} → {h.location}
              </li>
            ))}
          </ol>
        </div>
      )}
      <dl className="grid grid-cols-[11rem_1fr] gap-y-1 text-xs">
        {facts.map(
          ([n, v]) =>
            v && (
              <div key={n} className="contents">
                <dt className="font-medium">{n}</dt>
                <dd className="break-all text-muted">{v}</dd>
              </div>
            ),
        )}
      </dl>
    </div>
  );
}

const fileName = (r: ResponseInfo) => {
  const given = /filename="?([^";]+)"?/i.exec(r.headers.find(([n]) => n.toLowerCase() === "content-disposition")?.[1] ?? "")?.[1];
  const last = decodeURIComponentSafe(r.url.split(/[?#]/)[0]!.split("/").pop() ?? "");
  const ext = { json: ".json", xml: ".xml", html: ".html", text: ".txt", image: `.${r.content_type.split(/[/;+]/)[1] ?? "img"}`, binary: ".bin", empty: "" }[r.kind];
  return given ?? (last.includes(".") ? last : `${last || "response"}${ext}`);
};
function decodeURIComponentSafe(s: string) {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

function BodyView({ id, info }: { id: string; info: ResponseInfo }) {
  const { kind } = info;
  const textual = ["json", "xml", "html", "text"].includes(kind);
  const [mode, setMode] = useState<Mode>(kind === "image" ? "preview" : "pretty");
  const [body, setBody] = useState<{ text: string; truncated: boolean } | null>(null);
  const [image, setImage] = useState<string | null>(null);
  const [force, setForce] = useState(false);
  const [failed, setFailed] = useState("");
  const editor = useRef<EditorHandle>(null);
  useEffect(() => {
    let on = true;
    if (kind === "empty") return;
    if (textual || force) void call<{ text: string; truncated: boolean }>("body_text", { id, limit: LIMIT }).then((b) => on && setBody(b), (e: { message: string }) => on && setFailed(e.message));
    else if (kind === "image") void call<string>("body_base64", { id }).then((b) => on && setImage(`data:${info.content_type.split(";")[0]!};base64,${b}`), (e: { message: string }) => on && setFailed(e.message));
    return () => {
      on = false;
    };
  }, [id, kind, textual, force, info.content_type]);
  const pretty = useMemo(() => {
    if (!body || body.truncated) return body?.text ?? "";
    try {
      return kind === "json" ? formatJson(body.text) : kind === "xml" ? formatXml(body.text) : body.text;
    } catch {
      return body.text;
    }
  }, [body, kind]);
  const save = () =>
    attempt(async () => {
      const p = await call<string | null>("body_save", { id, name: fileName(info) });
      if (p) toast(`Saved to ${p}`);
    });
  if (kind === "empty") return <Empty title="The response has no body" />;
  if (failed)
    return (
      <Empty title={failed}>
        <Button onClick={() => void save()}>Save as file</Button>
      </Empty>
    );
  const modes: [Mode, string][] = [
    ...(textual || force ? ([["pretty", "Pretty"], ["raw", "Raw"]] as [Mode, string][]) : []),
    ...(kind === "json" || kind === "xml" ? ([["tree", "Tree"]] as [Mode, string][]) : []),
    ...(kind === "html" || kind === "image" ? ([["preview", "Preview"]] as [Mode, string][]) : []),
  ];
  return (
    <>
      <div className="flex h-8 shrink-0 items-center gap-0.5 border-b px-2">
        {modes.map(([m, label]) => (
          <Button key={m} size="sm" variant={mode === m ? "default" : "ghost"} aria-pressed={mode === m} onClick={() => setMode(m)}>
            {label}
          </Button>
        ))}
        <span className="mx-2 min-w-0 flex-1 truncate font-mono text-xs text-faint">{info.content_type || "no content type"}</span>
        {body && (mode === "pretty" || mode === "raw") && (
          <IconButton label="Search in the body" onClick={() => find(editor.current)}>
            <Search />
          </IconButton>
        )}
        {body && (
          <IconButton label="Copy the body" onClick={() => void copy(mode === "raw" ? body.text : pretty, body.truncated ? "Copied the part that is shown" : "Copied")}>
            <Copy />
          </IconButton>
        )}
        <IconButton label="Save as file" onClick={() => void save()}>
          <Download />
        </IconButton>
      </div>
      {body?.truncated && (
        <div className="border-b p-2">
          <Note>
            The first {bytes(LIMIT)} of {bytes(info.size)} are shown, without formatting. Save the body to get all of it.
          </Note>
        </div>
      )}
      <div className="min-h-0 flex-1">
        {!textual && !force && kind !== "image" ? (
          <Empty title={`${bytes(info.size)} of binary data`}>
            <div className="flex gap-2">
              <Button variant="primary" onClick={() => void save()}>
                <Download />
                Save as file
              </Button>
              <Button onClick={() => setForce(true)}>Show as text</Button>
            </div>
          </Empty>
        ) : mode === "preview" ? (
          kind === "image" ? (
            image && (
              <div className="flex h-full items-center justify-center overflow-auto p-4">
                <img src={image} alt="Response" className="max-h-full max-w-full object-contain" />
              </div>
            )
          ) : (
            body && (
              <div className="flex h-full flex-col">
                <p className="border-b px-3 py-1 text-xs text-muted">Scripts, forms and content from the network are blocked in this preview.</p>
                <iframe title="Preview of the response" sandbox="" srcDoc={body.text} className="min-h-0 w-full flex-1 bg-white" />
              </div>
            )
          )
        ) : !body ? null : mode === "tree" ? (
          <TreeView text={body.text} kind={kind as "json" | "xml"} />
        ) : (
          <Code label="Response body" language={languages[kind] ?? "plaintext"} value={mode === "raw" ? body.text : pretty} onReady={(e) => void (editor.current = e)} />
        )}
      </div>
    </>
  );
}
