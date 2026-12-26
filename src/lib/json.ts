// A small JSON reader. JSON.parse would round large numbers and cannot accept {{variables}},
// and an API client must show exactly what the server sent.

export interface JsonNode {
  type: "object" | "array" | "string" | "number" | "literal" | "variable";
  /** The source text of a value, with quotes for strings */
  raw: string;
  key?: string;
  children?: JsonNode[];
}
export class JsonError extends Error {
  constructor(
    message: string,
    public offset: number,
  ) {
    super(message);
  }
}
const MAX_DEPTH = 500;

/** Reads JSON. With `emit`, nothing is kept in memory and every token is passed on instead. */
function read(text: string, variables: boolean, emit?: (token: string, type: "open" | "close" | "comma" | "colon" | "value" | "key", empty?: boolean) => void): JsonNode {
  let i = 0;
  const fail = (m: string, at = i): never => {
    throw new JsonError(m, Math.min(at, text.length));
  };
  const space = () => {
    for (; i < text.length; i++) {
      const c = text.charCodeAt(i);
      if (c !== 32 && c !== 10 && c !== 13 && c !== 9) break;
    }
  };
  const string = (): string => {
    const start = i++;
    for (; ; i++) {
      const c = text.charCodeAt(i);
      if (i >= text.length) fail("This text has no closing quote", start);
      if (c === 34) return text.slice(start, ++i);
      if (c < 32) fail("Line breaks and control characters must be escaped in text");
      if (c === 92) {
        const m = /^(?:["\\/bfnrt]|u[0-9a-fA-F]{4})/.exec(text.slice(i + 1, i + 6));
        if (!m) fail("This escape sequence is not valid");
        i += m![0].length;
      }
    }
  };
  const value = (depth: number): JsonNode => {
    if (depth > MAX_DEPTH) fail("The nesting is too deep");
    space();
    const c = text[i];
    if (c === undefined) return fail("A value is missing");
    if (variables && text.startsWith("{{", i)) {
      const end = text.indexOf("}}", i);
      if (end < 0) fail("The variable has no closing }}");
      const raw = text.slice(i, end + 2);
      i = end + 2;
      emit?.(raw, "value");
      return { type: "variable", raw };
    }
    if (c === "{" || c === "[") {
      const [close, type] = c === "{" ? (["}", "object"] as const) : (["]", "array"] as const);
      const children: JsonNode[] = [];
      const open = i++;
      space();
      const empty = text[i] === close;
      emit?.(c, "open", empty);
      for (let first = true; ; first = false) {
        space();
        if (text[i] === close) {
          if (!first && text[i - 1] === ",") fail("There is a comma too much");
          break;
        }
        if (i >= text.length) fail(`This ${c} is never closed`, open);
        if (!first) {
          if (text[i] !== ",") fail(`Expected a comma or ${close}`);
          emit?.(",", "comma");
          i++;
          space();
          if (text[i] === close) fail("There is a comma too much", i);
        }
        let key: string | undefined;
        if (type === "object") {
          if (text[i] !== '"') fail("Expected a name in double quotes");
          const raw = string();
          space();
          if (text[i] !== ":") fail("Expected a colon after the name");
          i++;
          if (emit) emit(raw, "key");
          else key = JSON.parse(raw) as string;
        }
        const child = value(depth + 1);
        if (!emit) children.push(key === undefined ? child : { ...child, key });
      }
      i++;
      emit?.(close, "close", empty);
      return { type, raw: "", children };
    }
    if (c === '"') {
      const raw = string();
      emit?.(raw, "value");
      return { type: "string", raw };
    }
    const m = /^(?:-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null)(?![\w.])/.exec(text.slice(i, i + 400));
    if (!m) return fail("This is not a valid JSON value");
    i += m[0].length;
    emit?.(m[0], "value");
    return { type: /^[tfn]/.test(m[0]) ? "literal" : "number", raw: m[0] };
  };
  const root = value(0);
  space();
  if (i < text.length) fail("There is more text after the end");
  return root;
}

export const parseJson = (text: string, variables = false) => read(text, variables);

/** Null when the text is valid. */
export function checkJson(text: string, variables = true): JsonError | null {
  if (!text.trim()) return null;
  try {
    read(text, variables, () => undefined);
    return null;
  } catch (e) {
    return e as JsonError;
  }
}
/** Indents without touching any value. Throws a JsonError. */
export function formatJson(text: string, variables = false): string {
  const out: string[] = [];
  let depth = 0;
  const line = () => out.push("\n", "  ".repeat(depth));
  read(text, variables, (token, type, empty) => {
    if (type === "close") {
      depth--;
      if (!empty) line();
    }
    out.push(token);
    if (type === "open") {
      depth++;
      if (!empty) line();
    } else if (type === "comma") line();
    else if (type === "key") out.push(": ");
  });
  return out.join("");
}
/** JSONPath of a child, as the test editor understands it. */
export const childPath = (parent: string, key: string | number) => (typeof key === "number" ? `${parent}[${key}]` : /^[A-Za-z_]\w*$/.test(key) ? `${parent}.${key}` : `${parent}['${key.replace(/\\/g, "\\\\").replace(/'/g, "\\'")}']`);
