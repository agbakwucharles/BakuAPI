(function (input, sha256, base64Encode, base64Decode) {
  "use strict";
  const state = JSON.parse(input);
  const out = { set: {}, tests: [], logs: [] };
  const show = (v) => {
    if (typeof v === "string") return v;
    if (v instanceof Error) return String(v);
    try { return JSON.stringify(v) ?? String(v); } catch { return String(v); }
  };
  const log = (level) => (...a) => { if (out.logs.length < 500) out.logs.push(level + a.map(show).join(" ").slice(0, 4000)); };
  const same = (a, b) => {
    if (Object.is(a, b)) return true;
    if (typeof a !== "object" || typeof b !== "object" || !a || !b || Array.isArray(a) !== Array.isArray(b)) return false;
    const k = Object.keys(a);
    return k.length === Object.keys(b).length && k.every((x) => Object.hasOwn(b, x) && same(a[x], b[x]));
  };
  const matchers = (value, not) => {
    const check = (ok, text) => { if (ok === not) throw new Error("Expected " + show(value) + (not ? " not " : " ") + text); };
    return {
      toBe: (e) => check(Object.is(value, e), "to be " + show(e)),
      toEqual: (e) => check(same(value, e), "to equal " + show(e)),
      toContain: (e) => check(typeof value === "string" ? value.includes(e) : Array.isArray(value) && value.some((x) => same(x, e)), "to contain " + show(e)),
      toMatch: (e) => check(new RegExp(e).test(value), "to match " + e),
      toHaveProperty: (e) => check(value != null && Object.hasOwn(Object(value), e), "to have the property " + show(e)),
      toHaveLength: (e) => check(value?.length === e, "to have length " + e),
      toBeGreaterThan: (e) => check(value > e, "to be greater than " + e),
      toBeLessThan: (e) => check(value < e, "to be less than " + e),
      toBeTruthy: () => check(!!value, "to be truthy"),
      toBeDefined: () => check(value !== undefined, "to be defined"),
      toBeNull: () => check(value === null, "to be null"),
    };
  };
  const headers = (list, editable) => {
    const find = (n) => list.findIndex((h) => h[0].toLowerCase() === String(n).toLowerCase());
    const api = { get: (n) => list[find(n)]?.[1], has: (n) => find(n) >= 0, all: () => list.map((h) => [...h]) };
    if (editable) {
      api.set = (n, v) => { const i = find(n); if (i >= 0) list[i][1] = String(v); else list.push([String(n), String(v)]); };
      api.remove = (n) => { let i; while ((i = find(n)) >= 0) list.splice(i, 1); };
    }
    return Object.freeze(api);
  };
  const editable = !state.response;
  const field = (name) => ({
    enumerable: true,
    get: () => state.request[name],
    set: (v) => {
      if (!editable) throw new Error("The request was already sent, so it cannot be changed");
      state.request[name] = String(v);
    },
  });
  const request = Object.defineProperties({}, { method: field("method"), url: field("url"), body: field("body"), headers: { enumerable: true, value: headers(state.request.headers, editable) } });
  const r = state.response;
  const response = r && Object.freeze({
    status: r.status, time: r.time, size: r.size, headers: headers(r.headers, false),
    text: () => r.text,
    json: () => { try { return JSON.parse(r.text); } catch (e) { throw new Error("The response is not valid JSON: " + e.message); } },
  });
  const variables = Object.freeze({
    get: (n) => {
      if (state.secrets.includes(n)) { log("[warn] ")("The secret variable " + n + " is not readable in scripts"); return undefined; }
      return state.variables[n];
    },
    set: (n, v) => {
      if (!/^[\w][\w.\-]*$/.test(n)) throw new Error("\"" + n + "\" is not a valid variable name");
      if (state.secrets.includes(n)) throw new Error("The secret variable " + n + " cannot be changed by a script");
      const text = typeof v === "string" ? v : show(v);
      if (text.length > 1000000) throw new Error("The value of " + n + " is too long");
      state.variables[n] = out.set[n] = text;
    },
    unset: (n) => { delete state.variables[n]; out.set[n] = null; },
  });
  const baku = Object.freeze({
    request: Object.freeze(request), response, variables,
    test: (name, fn) => {
      if (out.tests.length >= 1000) throw new Error("Too many tests");
      try { fn(); out.tests.push([String(name), true, ""]); } catch (e) { out.tests.push([String(name), false, e instanceof Error ? e.message : show(e)]); }
    },
    expect: (v) => Object.freeze({ ...matchers(v, false), not: Object.freeze(matchers(v, true)) }),
    uuid: () => "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (c) => { const n = (Math.random() * 16) | 0; return (c === "x" ? n : (n & 3) | 8).toString(16); }),
    randomInt: (min, max) => Math.floor(Math.random() * (max - min + 1)) + min,
    sha256: (t) => sha256(String(t)),
    base64: Object.freeze({ encode: (t) => base64Encode(String(t)), decode: (t) => base64Decode(String(t)) }),
  });
  const fixed = (name, value) => Object.defineProperty(globalThis, name, { value, enumerable: true });
  fixed("baku", baku);
  fixed("console", Object.freeze({ log: log(""), info: log(""), warn: log("[warn] "), error: log("[error] ") }));
  const { stringify } = JSON;
  return () => stringify({ request: state.request, set: out.set, tests: out.tests, logs: out.logs });
})
