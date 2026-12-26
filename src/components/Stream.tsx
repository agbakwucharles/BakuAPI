import { ArrowDownLeft, ArrowUpRight, BookmarkPlus, Download, Eraser, Info, Radio, SendHorizontal, TriangleAlert, X } from "lucide-react";
import { useDeferredValue, useMemo, useState } from "react";
import { call } from "@/lib/api";
import { bytes, plural, preciseClock } from "@/lib/format";
import { formatJson } from "@/lib/json";
import type { StreamItem, StreamState } from "@/lib/types";
import { cn } from "@/lib/utils";
import type { Known } from "@/lib/vars";
import { attempt, clearStream, draftOf, edit, prompt, toast, useApp, type LiveStream, type RequestTab } from "@/store";
import { Code, CopyButton, Empty, ErrorBox, Note, Rows, Split } from "./common";
import { SplitToggle } from "./Response";
import { Badge, Button, IconButton, Select } from "./ui";

const states: Record<StreamState, { label: string; tone: "ok" | "warn" | "bad" | "neutral" }> = {
  connecting: { label: "Connecting", tone: "warn" },
  open: { label: "Connected", tone: "ok" },
  reconnecting: { label: "Reconnecting", tone: "warn" },
  closed: { label: "Closed", tone: "neutral" },
  failed: { label: "Failed", tone: "bad" },
};
const icons = { in: <ArrowDownLeft className="text-ok" aria-label="Received" />, out: <ArrowUpRight className="text-info" aria-label="Sent" />, info: <Info className="text-faint" aria-label="Information" />, error: <TriangleAlert className="text-bad" aria-label="Error" /> };

export function StreamView({ tab }: { tab: RequestTab }) {
  const live = useApp((s) => s.live[tab.id]);
  if (live?.error)
    return (
      <>
        <div className="flex h-9 shrink-0 items-center justify-end border-b px-2">
          <SplitToggle />
        </div>
        <ErrorBox error={live.error} />
      </>
    );
  if (!live?.stream) return <Empty icon={<Radio />} title="Not connected">{tab.draft.kind === "grpc" ? <p>Choose a method and start the call.</p> : <p>Messages appear here with their exact time.</p>}</Empty>;
  return <Log stream={live.stream} tab={tab} />;
}

function Log({ stream, tab }: { stream: LiveStream; tab: RequestTab }) {
  const [query, setQuery] = useState("");
  const [direction, setDirection] = useState("all");
  const [selected, setSelected] = useState<number | null>(null);
  const items = useDeferredValue(stream.items);
  const shown = useMemo(() => {
    const q = query.toLowerCase();
    return items.filter((i) => (direction === "all" || i.direction === direction || (direction === "info" && i.direction === "error")) && (!q || i.data.toLowerCase().includes(q) || i.name?.toLowerCase().includes(q)));
  }, [items, query, direction]);
  const current = items.find((i) => i.seq === selected);
  const state = states[stream.state];
  const save = () =>
    attempt(async () => {
      const p = await call<string | null>("text_save", { name: "messages.json", text: JSON.stringify(shown, null, 2) });
      if (p) toast(`Saved to ${p}`);
    });
  const list = (
    <Rows
      label="Messages"
      stick
      items={shown}
      height={26}
      render={(i) => (
        <button type="button" onClick={() => setSelected(i.seq === selected ? null : i.seq)} className={cn("flex h-6.5 w-full items-center gap-2 border-b border-border/50 px-2 text-left hover:bg-raised [&>svg]:size-3.5 [&>svg]:shrink-0", i.seq === selected && "bg-raised")}>
          {icons[i.direction]}
          <span className="shrink-0 font-mono text-[11px] text-faint">{preciseClock(i.at)}</span>
          {i.name && <Badge>{i.name}</Badge>}
          <span className={cn("min-w-0 flex-1 truncate font-mono text-xs", (i.direction === "info" || i.direction === "error") && "font-sans text-muted", i.direction === "error" && "text-bad")}>{i.kind === "binary" ? `Binary, ${bytes(i.size)}` : i.data.slice(0, 400)}</span>
          {i.direction !== "info" && i.direction !== "error" && <span className="shrink-0 text-[11px] text-faint">{bytes(i.size)}</span>}
        </button>
      )}
    />
  );
  return (
    <>
      <div className="flex shrink-0 items-center gap-1.5 border-b px-2 py-1">
        <Badge tone={state.tone}>
          <span data-testid="stream-state">{state.label}</span>
        </Badge>
        <span className="min-w-0 flex-1 truncate text-xs text-muted" title={stream.detail}>
          {stream.detail}
        </span>
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter" aria-label="Filter messages" className="h-6 w-32 rounded border border-border bg-background px-2 text-xs" />
        <Select
          label="Direction"
          className="h-6 w-28 text-xs"
          value={direction}
          onChange={setDirection}
          options={[
            { value: "all", label: "Everything" },
            { value: "in", label: "Received" },
            { value: "out", label: "Sent" },
            { value: "info", label: "Status" },
          ]}
        />
        <IconButton label="Save the shown messages" disabled={!shown.length} onClick={() => void save()}>
          <Download />
        </IconButton>
        <IconButton label="Clear" disabled={!stream.items.length} onClick={() => clearStream(tab.id)}>
          <Eraser />
        </IconButton>
        <SplitToggle />
      </div>
      {stream.dropped > 0 && <p className="border-b px-3 py-1 text-xs text-warn">{plural(stream.dropped, "older message was", "older messages were")} removed to limit memory use.</p>}
      {current ? <Split id="stream" direction="vertical" initial={60} first={list} second={<Detail key={current.seq} item={current} onClose={() => setSelected(null)} />} /> : list}
    </>
  );
}
function Detail({ item, onClose }: { item: StreamItem; onClose: () => void }) {
  let text = item.data;
  let language = "plaintext";
  if (item.kind !== "binary")
    try {
      text = formatJson(item.data);
      language = "json";
    } catch {
      // Not JSON, so it is shown as it is.
    }
  return (
    <>
      <div className="flex h-8 shrink-0 items-center gap-2 border-b px-3 text-xs">
        <span className="flex-1 truncate text-muted">
          {preciseClock(item.at)} · {bytes(item.size)}
          {item.kind === "binary" && " · shown as Base64"}
          {item.id && ` · id ${item.id}`}
        </span>
        <CopyButton text={item.data} label="Copy message" />
        <IconButton label="Close message" onClick={onClose}>
          <X />
        </IconButton>
      </div>
      {item.truncated && (
        <div className="p-2">
          <Note>Only the first part of this message was kept.</Note>
        </div>
      )}
      <div className="min-h-0 flex-1">
        <Code label="Message" language={language} value={text} />
      </div>
    </>
  );
}

/** Writes messages to an open WebSocket or gRPC call. */
export function Composer({ tab, known, finish }: { tab: RequestTab; known: Map<string, Known>; finish?: boolean }) {
  const stream = useApp((s) => s.live[tab.id]?.stream);
  const grpc = tab.draft.kind === "grpc";
  const [text, setText] = useState(grpc ? tab.draft.grpc.message : (tab.draft.stream.messages[0]?.text ?? ""));
  const [mode, setMode] = useState<"text" | "json" | "binary">(grpc ? "json" : "text");
  const open = stream?.running && stream.state === "open";
  const saved = tab.draft.stream.messages;
  const send = () => attempt(() => call("stream_send", { id: tab.id, message: mode === "binary" ? { type: "binary", data: text } : { type: "text", text }, draft: draftOf(tab) }));
  const setSaved = (messages: typeof saved) => edit<RequestTab>(tab.id, (d) => ({ ...d, stream: { ...d.stream, messages } }));
  return (
    <div className="flex h-full min-h-0">
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="min-h-0 flex-1">
          <Code label="Message to send" language={mode === "json" ? "json" : "plaintext"} value={text} onChange={setText} known={known} placeholder={mode === "binary" ? "Base64" : "Message"} />
        </div>
        <div className="flex shrink-0 items-center gap-1.5 border-t px-2 py-1.5">
          {!grpc && (
            <Select
              label="Message format"
              className="w-32"
              value={mode}
              onChange={(m) => setMode(m as "text")}
              options={[
                { value: "text", label: "Text" },
                { value: "json", label: "JSON" },
                { value: "binary", label: "Binary (Base64)" },
              ]}
            />
          )}
          <Button
            onClick={() =>
              void prompt("Save message", "Name", `Message ${saved.length + 1}`).then((name) => {
                if (name) setSaved([...saved, { name, text }]);
              })
            }
            disabled={!text}
          >
            <BookmarkPlus />
            Keep
          </Button>
          <span className="flex-1" />
          {finish && (
            <Button disabled={!open} onClick={() => void attempt(() => call("stream_send", { id: tab.id, message: { type: "finish" }, draft: null }))}>
              End sending
            </Button>
          )}
          <Button variant="primary" disabled={!open} onClick={() => void send()}>
            <SendHorizontal />
            Send message
          </Button>
        </div>
      </div>
      {saved.length > 0 && (
        <ul aria-label="Saved messages" className="w-44 shrink-0 overflow-auto border-l py-1">
          {saved.map((m, i) => (
            <li key={i} className="group flex items-center pr-1 hover:bg-raised">
              <button type="button" className="min-w-0 flex-1 truncate px-2 py-1 text-left" title={m.text} onClick={() => setText(m.text)}>
                {m.name}
              </button>
              <Button variant="ghost" size="sm" className="px-1 opacity-0 group-hover:opacity-100 focus-visible:opacity-100" aria-label={`Remove ${m.name}`} onClick={() => setSaved(saved.filter((_, n) => n !== i))}>
                <X />
              </Button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
