import { bytes, duration } from "./format";
import { checkJson, childPath, formatJson, parseJson } from "./json";
import { changesData, isStream, joinUrl, newRequest, pair, pathParams, splitUrl, toRequest, toWorkspace } from "./model";
import { combination, commandFor, usable } from "./shortcuts";
import type { Workspace } from "./types";
import { known, pieces } from "./vars";
import { formatXml, parseXml } from "./xml";

describe("URL bar", () => {
  it("keeps exactly what was typed", () => {
    for (const url of ["https://a.b/c?x=1&y=a%20b", "{{base}}/items?q={{a?b}}&z={{v}}#top", "a.b?flag&n=1=2", "https://a.b/:id"]) {
      const r = splitUrl(url, []);
      expect(joinUrl(r)).toBe(url);
    }
  });
  it("moves the query to the parameters and back", () => {
    const r = splitUrl("https://a.b/c?x=1&y=2#f", []);
    expect(r.url).toBe("https://a.b/c#f");
    expect(r.params.map((p) => [p.name, p.value])).toEqual([["x", "1"], ["y", "2"]]);
  });
  it("keeps disabled parameters and descriptions", () => {
    const params = [pair({ name: "a", value: "1", description: "first" }), pair({ name: "off", value: "x", enabled: false }), pair({ name: "b", value: "2" })];
    const r = splitUrl("https://h/?a=9", params);
    expect(r.params).toEqual([{ ...params[0], value: "9" }, params[1]]);
  });
  it("finds path parameters but no ports", () => {
    const old = [pair({ name: "id", value: "7" })];
    expect(pathParams("http://localhost:3000/u/:id/p/:post?x=/:no", old).map((p) => [p.name, p.value])).toEqual([["id", "7"], ["post", ""]]);
    expect(pathParams("http://h/:id", old)).toBe(old);
  });
});

describe("JSON", () => {
  it("formats without changing large numbers, escapes or variables", () => {
    expect(formatJson('{"id":12345678901234567890,"a":[],"b":{"c":"\\u00e9 \\"x\\""},"d":[1.50,null]}')).toBe('{\n  "id": 12345678901234567890,\n  "a": [],\n  "b": {\n    "c": "\\u00e9 \\"x\\""\n  },\n  "d": [\n    1.50,\n    null\n  ]\n}');
    expect(formatJson('{"a":{{id}}}', true)).toBe('{\n  "a": {{id}}\n}');
  });
  it("agrees with JSON.parse about what is valid", () => {
    for (const t of ['{"a":1}', "[1,]", "[,1]", "{a:1}", '{"a":1,}', "01", "1.", "-0.5e+3", '"a\nb"', '"\\x"', "nul", "true false", "", "[[]", '{"a" 1}', '" "', "[1 2]", "NaN", '{"a":{}}', "[]]", "{}}"]) {
      let ok = true;
      try {
        JSON.parse(t);
      } catch {
        ok = false;
      }
      let mine = true;
      try {
        parseJson(t);
      } catch {
        mine = false;
      }
      expect([t, mine]).toEqual([t, ok]);
    }
  });
  it("points at the mistake", () => {
    expect(checkJson('{"a": 1,\n "b" 2}')?.offset).toBe(14);
    expect(checkJson("  ")).toBeNull();
  });
  it("survives extreme nesting", () => {
    expect(checkJson("[".repeat(100_000))?.message).toContain("deep");
  });
  it("writes paths for names of every form", () => {
    expect(childPath(childPath("$", "a b's"), 0)).toBe("$['a b\\'s'][0]");
    expect(childPath("$", "ok")).toBe("$.ok");
  });
});

describe("XML", () => {
  it("indents elements and leaves text alone", () => {
    expect(formatXml('<?xml version="1.0"?><a><b x=">">t</b><c/><d>one <i>two</i></d><e></e></a>')).toBe('<?xml version="1.0"?>\n<a>\n  <b x=">">t</b>\n  <c/>\n  <d>one <i>two</i></d>\n  <e></e>\n</a>');
  });
  it("reads a tree and refuses broken text", () => {
    expect(parseXml('<a k="v"><b>x</b></a>')).toMatchObject({ name: "a", attributes: [["k", "v"]], children: [{ name: "b", text: "x" }] });
    expect(() => parseXml("<a><b></a>")).toThrow();
  });
});

describe("requests", () => {
  it("fills in what files leave out", () => {
    const r = toRequest({ id: "1", name: "x", auth: { type: "bearer", token: { stored: true } }, params: [{ name: "a" }] });
    expect(r.auth).toEqual({ type: "bearer", token: { stored: true }, prefix: "Bearer" });
    expect(r.params).toEqual([pair({ name: "a" })]);
    expect(r.options.timeout_ms).toBeNull();
    expect(JSON.stringify(toRequest(r))).toBe(JSON.stringify(r));
  });
  it("knows subscriptions and changes", () => {
    const g = (query: string, operation = "") => ({ ...newRequest("graphql"), body: { type: "graphql" as const, query, variables: "", operation } });
    expect(isStream(g("subscription S { a }"))).toBe(true);
    expect(isStream(g("query { subscription }"))).toBe(false);
    expect(isStream(g("query A { a } subscription B { b }", "B"))).toBe(true);
    expect(isStream(g("query A { a } subscription B { b }", "A"))).toBe(false);
    expect(changesData(g("mutation { a }"))).toBe(true);
    expect(changesData({ ...newRequest(), method: "delete" })).toBe(true);
    expect(changesData(newRequest())).toBe(false);
  });
});

describe("variables", () => {
  const v = (name: string, value: string, secret = false) => ({ name, value, secret, enabled: true, description: "" });
  const w = toWorkspace({
    id: "w", path: "", manifest: { item: { variables: [v("a", "workspace"), v("w", "1")] }, revision: "" },
    nodes: [
      { item: { node: "folder", id: "c", name: "C", variables: [v("a", "collection"), v("b", "collection")] }, parent: null, revision: "" },
      { item: { node: "folder", id: "f", name: "F", variables: [v("b", "folder"), v("s", "x", true)] }, parent: "c", revision: "" },
    ],
    environments: [{ item: { id: "e", name: "E", variables: [v("a", "environment")] }, revision: "" }], mocks: [], specs: [], problems: [], favorites: [],
  } as unknown as Workspace);
  it("uses the order of the engine", () => {
    const k = known(w, "e", "f", [], [v("g", "global"), v("w", "global")], { g: "script" }, []);
    expect(Object.fromEntries([...k].map(([n, x]) => [n, x.value]))).toEqual({ g: "script", b: "folder", s: "", a: "environment", w: "1" });
  });
  it("splits text at variables", () => {
    expect(pieces("x{{ a }}\\{{b}}")).toEqual([{ text: "x" }, { text: "{{ a }}", variable: "a" }, { text: "\\{{b}}" }]);
  });
});

it("reads key combinations", () => {
  const e = { key: "k", code: "KeyK", ctrlKey: true, metaKey: false, altKey: false, shiftKey: false };
  expect(combination(e)).toBe("Mod+K");
  expect(commandFor("Mod+K", {})).toBe("search");
  expect(commandFor("Mod+K", { search: "Mod+P" })).toBeUndefined();
  expect(usable("Shift+A")).toBe(false);
  expect(usable("F5")).toBe(true);
});
it("formats sizes and times", () => {
  expect([bytes(999), bytes(1500), bytes(999_700)]).toEqual(["999 B", "1.5 kB", "1.0 MB"]);
  expect([0, 0.456, 2.44, 12.4, 1500, 90_000, 119_900].map(duration)).toEqual(["0 ms", "0.46 ms", "2.4 ms", "12 ms", "1.50 s", "1 min 30 s", "2 min"]);
});
