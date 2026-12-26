import { FileUp, RefreshCw, WandSparkles, X } from "lucide-react";
import { useRef } from "react";
import { format, type EditorHandle } from "@/lib/actions";
import { call } from "@/lib/api";
import { plural } from "@/lib/format";
import type { GrpcService, Request } from "@/lib/types";
import type { Known } from "@/lib/vars";
import { attempt, busy, draftOf, setLive, toast, useApp, type RequestTab } from "@/store";
import { Code, Note } from "./common";
import { pickFile } from "./config";
import { Badge, Button, Field, Input, Select } from "./ui";

type Change = (c: Partial<Request>) => void;
const NONE: GrpcService[] = [];
export const useServices = (tab: string) => useApp((s) => s.live[tab]?.services) ?? NONE;
export const methodOf = (services: GrpcService[], path: string) => services.flatMap((s) => s.methods).find((m) => m.path === path);

const load = (tab: RequestTab) =>
  busy(tab.id, async (run) => {
    const services = await call<GrpcService[]>("grpc_describe", { id: run, draft: draftOf(tab) });
    setLive(tab.id, { services });
    toast(`${plural(services.length, "service")} found`);
  });

export function GrpcSetup({ tab, change }: { tab: RequestTab; change: Change }) {
  const g = tab.draft.grpc;
  const services = useServices(tab.id);
  const set = (c: Partial<typeof g>) => change({ grpc: { ...g, ...c } });
  const method = methodOf(services, g.method);
  const list = (label: string, items: string[], onChange: (l: string[]) => void, add: () => void, hint: string) => (
    <Field label={label} hint={hint}>
      <span className="flex flex-col gap-1">
        {items.map((p) => (
          <span key={p} className="flex h-7 items-center gap-1 rounded border border-border bg-background pl-2 font-mono text-xs">
            <span className="min-w-0 flex-1 truncate" title={p}>
              {p}
            </span>
            <Button variant="ghost" size="sm" className="px-1" aria-label={`Remove ${p}`} onClick={() => onChange(items.filter((x) => x !== p))}>
              <X />
            </Button>
          </span>
        ))}
        <Button className="self-start" onClick={add}>
          <FileUp />
          Add
        </Button>
      </span>
    </Field>
  );
  return (
    <div className="flex max-w-2xl flex-col gap-4 p-3">
      <Note tone="info">Without .proto files, the services are read from the server with gRPC reflection.</Note>
      {list(".proto files", g.protos, (protos) => set({ protos }), () => void pickFile().then((p) => p && !g.protos.includes(p) && set({ protos: [...g.protos, p] })), "Choose the files that define the services")}
      {g.protos.length > 0 &&
        list(
          "Import folders",
          g.includes,
          (includes) => set({ includes }),
          () => void attempt(() => call<string | null>("pick_folder")).then((p) => p && !g.includes.includes(p) && set({ includes: [...g.includes, p] })),
          "Folders in which imports are looked up. The folders of the files above are always used.",
        )}
      <div className="flex items-end gap-2">
        <Field label="Method" className="flex-1">
          {services.length ? (
            <Select
              label="Method"
              value={g.method}
              onChange={(path) => set({ method: path, message: !g.message.trim() || g.message === method?.template ? (methodOf(services, path)?.template ?? "") : g.message })}
              options={[{ value: "", label: "Choose a method" }, ...services.flatMap((s) => s.methods.map((m) => ({ value: m.path, label: m.path })))]}
            />
          ) : (
            <Input aria-label="Method" value={g.method} onChange={(e) => set({ method: e.target.value })} placeholder="package.Service/Method" className="font-mono text-xs" />
          )}
        </Field>
        <Button onClick={() => void load(tab)}>
          <RefreshCw />
          {services.length ? "Reload" : "Load services"}
        </Button>
      </div>
      {method && (
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
          <Badge>{method.client_streaming ? (method.server_streaming ? "bidirectional streaming" : "client streaming") : method.server_streaming ? "server streaming" : "unary"}</Badge>
          <span className="font-mono">
            {method.input} → {method.output}
          </span>
        </div>
      )}
    </div>
  );
}
export function GrpcMessage({ tab, change, known }: { tab: RequestTab; change: Change; known: Map<string, Known> }) {
  const editor = useRef<EditorHandle>(null);
  const services = useServices(tab.id);
  const method = methodOf(services, tab.draft.grpc.method);
  const set = (message: string) => change({ grpc: { ...tab.draft.grpc, message } });
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b px-2 py-1">
        <span className="flex-1 truncate text-xs text-muted">{method ? `${method.input} as JSON` : "Message as JSON"}{method?.client_streaming && ". This is the first message, more can be sent while the call is open"}</span>
        {method && (
          <Button size="sm" onClick={() => set(method.template)}>
            Insert all fields
          </Button>
        )}
        <Button size="sm" onClick={() => format(editor.current)}>
          <WandSparkles />
          Format
        </Button>
      </div>
      <div className="min-h-0 flex-1">
        <Code label="gRPC message" language="json" value={tab.draft.grpc.message} onChange={set} known={known} onReady={(e) => void (editor.current = e)} />
      </div>
    </div>
  );
}
