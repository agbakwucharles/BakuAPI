import { ArrowLeft, Download, RefreshCw, WandSparkles } from "lucide-react";
import type { GraphQLSchema } from "graphql";
import { useDeferredValue, useEffect, useState } from "react";
import { call } from "@/lib/api";
import type { Body } from "@/lib/types";
import type { Known } from "@/lib/vars";
import { attempt, busy, draftOf, setLive, toast, useApp, type RequestTab } from "@/store";
import { Code, Empty, Split } from "./common";
import { Button, IconButton, Select } from "./ui";

type Tools = typeof import("@/lib/graphql");
type Gql = Extract<Body, { type: "graphql" }>;

/** The schema of the last introspection of this tab, and the library to read it. */
export function useSchema(tab: string): { tools: Tools | null; schema: GraphQLSchema | undefined } {
  const data = useApp((s) => s.live[tab]?.schema);
  const [state, setState] = useState<{ tools: Tools | null; schema: GraphQLSchema | undefined }>({ tools: null, schema: undefined });
  useEffect(() => {
    let on = true;
    void attempt(async () => {
      const tools = await import("@/lib/graphql");
      const schema = data ? tools.toSchema(data) : undefined;
      if (on) setState({ tools, schema });
    });
    return () => {
      on = false;
    };
  }, [data]);
  return state;
}
const load = (tab: RequestTab) =>
  busy(tab.id, async (run) => {
    const schema = await call("graphql_schema", { id: run, draft: draftOf(tab) });
    setLive(tab.id, { schema });
    toast("Schema loaded");
  });

export function GraphqlEditor({ tab, body, onChange, known }: { tab: RequestTab; body: Gql; onChange: (b: Gql) => void; known: Map<string, Known> }) {
  const { tools, schema } = useSchema(tab.id);
  const query = useDeferredValue(body.query);
  const names = tools?.operations(query) ?? [];
  const print = () =>
    attempt(async () => {
      const { parse, print } = await import("graphql");
      if (body.query.includes("{{")) throw { kind: "validation", message: "A query with {{variables}} cannot be formatted. GraphQL variables work better here." };
      if (/^\s*#/m.test(body.query)) throw { kind: "validation", message: "Formatting would remove the comments, so the query stays as it is." };
      try {
        onChange({ ...body, query: print(parse(body.query)) });
      } catch (e) {
        throw { kind: "validation", message: (e as Error).message };
      }
    });
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b px-2 py-1">
        {names.length > 1 || body.operation ? <Select label="Operation" className="w-52" value={body.operation} onChange={(operation) => onChange({ ...body, operation })} options={[{ value: "", label: "First operation" }, ...[...new Set([...names, ...(body.operation ? [body.operation] : [])])].map((n) => ({ value: n, label: n }))]} /> : <span className="text-xs text-muted">{schema ? "Completion and checks use the loaded schema" : "Load the schema for completion, checks and documentation"}</span>}
        <span className="flex-1" />
        <Button size="sm" onClick={() => void print()}>
          <WandSparkles />
          Format
        </Button>
        <Button size="sm" onClick={() => void load(tab)}>
          <RefreshCw />
          {schema ? "Reload schema" : "Load schema"}
        </Button>
      </div>
      <Split
        id="graphql"
        direction="vertical"
        initial={68}
        first={<Code label="GraphQL query" language="graphql" value={body.query} onChange={(query) => onChange({ ...body, query })} known={known} schema={schema} placeholder={"query {\n  …\n}"} />}
        second={
          <>
            <div className="flex h-6 shrink-0 items-center border-b px-3 text-xs font-medium text-muted">Variables (JSON)</div>
            <div className="min-h-0 flex-1">
              <Code
                label="GraphQL variables"
                language="json"
                value={body.variables}
                onChange={(variables) => onChange({ ...body, variables })}
                known={known}
                placeholder="{ }"
              />
            </div>
          </>
        }
      />
    </div>
  );
}

export function SchemaView({ tab }: { tab: RequestTab }) {
  const { tools, schema } = useSchema(tab.id);
  const [path, setPath] = useState<string[]>([]);
  const [query, setQuery] = useState("");
  if (!schema || !tools)
    return (
      <Empty title="No schema loaded">
        <p>The schema is read from the server with an introspection query. Many production servers do not allow that.</p>
        <Button onClick={() => void load(tab)}>Load schema</Button>
      </Empty>
    );
  const name = path.at(-1);
  const type = name ? tools.describeType(schema, name) : null;
  const open = (n: string) => (setPath([...path, n]), setQuery(""));
  const Link = ({ to, children }: { to: string; children: string }) => (
    <button type="button" className="text-info hover:underline" onClick={() => open(to)}>
      {children}
    </button>
  );
  const q = query.trim().toLowerCase();
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b px-2 py-1">
        {name && (
          <IconButton label="Back" onClick={() => setPath(path.slice(0, -1))}>
            <ArrowLeft />
          </IconButton>
        )}
        <span className="font-mono text-xs font-semibold">{name ?? "Schema"}</span>
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={type ? "Filter fields" : "Find a type"} aria-label="Search the schema" className="ml-auto h-6 w-48 rounded border border-border bg-background px-2 text-xs" />
        <IconButton
          label="Save the schema as a file"
          onClick={() =>
            void attempt(async () => {
              const p = await call<string | null>("text_save", { name: "schema.graphql", text: tools.sdl(schema) });
              if (p) toast(`Saved to ${p}`);
            })
          }
        >
          <Download />
        </IconButton>
      </div>
      <div className="selectable min-h-0 flex-1 overflow-auto p-3">
        {!type ? (
          <ul className="columns-2 gap-6 font-mono text-xs">
            {[...(q ? [] : tools.roots(schema)), ...tools.typeNames(schema).filter((n) => (q ? n.toLowerCase().includes(q) : !tools.roots(schema).includes(n)))].map((n) => (
              <li key={n} className="py-0.5">
                <Link to={n}>{n}</Link>
              </li>
            ))}
          </ul>
        ) : (
          <>
            <p className="mb-2 text-xs text-muted">
              {type.kind}
              {type.description && ` — ${type.description}`}
            </p>
            {type.fields
              .filter((f) => f.name.toLowerCase().includes(q))
              .map((f) => (
                <div key={f.name} className="border-t py-1.5">
                  <p className="font-mono text-xs">
                    <b>{f.name}</b>
                    {f.args.length > 0 && (
                      <>
                        (
                        {f.args.map((a, i) => (
                          <span key={a.name}>
                            {i > 0 && ", "}
                            {a.name}: <Link to={a.target}>{a.type}</Link>
                          </span>
                        ))}
                        )
                      </>
                    )}
                    : <Link to={f.target}>{f.type}</Link>
                  </p>
                  {f.description && <p className="text-xs text-muted">{f.description}</p>}
                  {f.deprecated && <p className="text-xs text-warn">Deprecated: {f.deprecated}</p>}
                </div>
              ))}
            {type.values.map((v) => (
              <p key={v.name} className="border-t py-1 font-mono text-xs">
                <b>{v.name}</b> <span className="font-sans text-muted">{v.description}</span>
              </p>
            ))}
            {type.members.map((m) => (
              <p key={m} className="border-t py-1 font-mono text-xs">
                <Link to={m}>{m}</Link>
              </p>
            ))}
          </>
        )}
      </div>
    </div>
  );
}
