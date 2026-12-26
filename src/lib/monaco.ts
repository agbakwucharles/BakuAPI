import * as monaco from "monaco-editor/editor/editor.api.js";
import EditorWorker from "monaco-editor/editor/editor.worker.js?worker";
import "monaco-editor/features/register.all.js";
import "monaco-editor/languages/definitions/go/register.js";
import "monaco-editor/languages/definitions/graphql/register.js";
import "monaco-editor/languages/definitions/html/register.js";
import "monaco-editor/languages/definitions/javascript/register.js";
import "monaco-editor/languages/definitions/python/register.js";
import "monaco-editor/languages/definitions/rust/register.js";
import "monaco-editor/languages/definitions/shell/register.js";
import "monaco-editor/languages/definitions/typescript/register.js";
import "monaco-editor/languages/definitions/xml/register.js";
import type { GraphQLSchema } from "graphql";
import { checkJson, formatJson } from "./json";
import { describe } from "./describe";
import type { Known } from "./vars";
import { formatXml } from "./xml";

self.MonacoEnvironment = { getWorker: () => new EditorWorker() };

// A tokenizer of our own: {{variables}} are part of the text, and big responses need no language service.
monaco.languages.register({ id: "json" });
monaco.languages.setLanguageConfiguration("json", {
  brackets: [
    ["{", "}"],
    ["[", "]"],
  ],
  autoClosingPairs: [
    { open: "{", close: "}", notIn: ["string"] },
    { open: "[", close: "]", notIn: ["string"] },
    { open: '"', close: '"', notIn: ["string"] },
  ],
  indentationRules: { increaseIndentPattern: /[{[][^}\]]*$/, decreaseIndentPattern: /^\s*[}\]]/ },
});
monaco.languages.setMonarchTokensProvider("json", {
  tokenizer: {
    root: [
      [/\{\{[^}]*\}\}/, "variable"],
      [/"(?:[^"\\]|\\.)*"(?=\s*:)/, "type"],
      [/"(?:[^"\\]|\\.)*"/, "string"],
      [/"(?:[^"\\]|\\.)*$/, "string.invalid"],
      [/-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/, "number"],
      [/\b(?:true|false|null)\b/, "keyword"],
      [/[{}[\]]/, "@brackets"],
    ],
  },
});
const whole = (m: monaco.editor.ITextModel, f: (t: string) => string): monaco.languages.TextEdit[] => {
  try {
    const text = f(m.getValue());
    return text === m.getValue() ? [] : [{ range: m.getFullModelRange(), text }];
  } catch {
    return []; // The marker already says what is wrong.
  }
};
monaco.languages.registerDocumentFormattingEditProvider("json", { provideDocumentFormattingEdits: (m) => whole(m, (t) => formatJson(t, true)) });
monaco.languages.registerDocumentFormattingEditProvider("xml", { provideDocumentFormattingEdits: (m) => whole(m, formatXml) });

const colors = {
  dark: { rules: { type: "8fb8e8", string: "9bd08f", number: "e0a875", keyword: "d08fe0", variable: "ff8a5c", comment: "7d7d88", tag: "8fb8e8", "attribute.name": "e0a875", "attribute.value": "9bd08f" }, background: "#0c0c0e", foreground: "#ececef", line: "#5f5f69", active: "#a3a3ad", border: "#29292f", surface: "#131316", raised: "#1d1d21", selection: "#ff5c5c40" },
  light: { rules: { type: "1a5296", string: "1e6b2c", number: "9a4a00", keyword: "8b2a9c", variable: "b43c0a", comment: "6e6e78", tag: "1a5296", "attribute.name": "9a4a00", "attribute.value": "1e6b2c" }, background: "#ffffff", foreground: "#18181b", line: "#9a9aa4", active: "#55555e", border: "#dcdce0", surface: "#ffffff", raised: "#ececee", selection: "#c81e1e30" },
};
for (const [name, c] of Object.entries(colors)) {
  monaco.editor.defineTheme(`baku-${name}`, {
    base: name === "dark" ? "vs-dark" : "vs",
    inherit: true,
    rules: Object.entries(c.rules).map(([token, foreground]) => ({ token, foreground })),
    colors: {
      "editor.background": c.background,
      "editor.foreground": c.foreground,
      "editorLineNumber.foreground": c.line,
      "editorLineNumber.activeForeground": c.active,
      "editor.lineHighlightBorder": "#00000000",
      "editor.lineHighlightBackground": `${c.raised}80`,
      "editor.selectionBackground": c.selection,
      "editorWidget.background": c.surface,
      "editorWidget.border": c.border,
      "input.background": c.background,
      "input.border": c.border,
      "focusBorder": "#cf2222",
      "editorSuggestWidget.selectedBackground": c.raised,
    },
  });
}

/** What the providers need to know about an editor. */
export interface Context {
  known?: Map<string, Known>;
  schema?: GraphQLSchema;
  script?: boolean;
  variables?: boolean;
}
const contexts = new Map<string, Context>();
export function setContext(m: monaco.editor.ITextModel, c: Context | null) {
  if (c) contexts.set(m.uri.toString(), c);
  else contexts.delete(m.uri.toString());
}

const languages = ["json", "xml", "html", "plaintext", "graphql"];
monaco.languages.registerCompletionItemProvider(languages, {
  triggerCharacters: ["{"],
  provideCompletionItems(m, p) {
    const c = contexts.get(m.uri.toString());
    if (!c?.known || !c.variables) return { suggestions: [] };
    const line = m.getLineContent(p.lineNumber);
    const start = /\{\{\s*([\w$.-]*)$/.exec(line.slice(0, p.column - 1));
    if (!start) return { suggestions: [] };
    const rest = /^[\w$.-]*(\s*\}\})?/.exec(line.slice(p.column - 1))![0].length;
    const range = new monaco.Range(p.lineNumber, p.column - start[1]!.length, p.lineNumber, p.column + rest);
    return { suggestions: [...c.known.values()].map((v) => ({ label: v.name, detail: describe(v), kind: monaco.languages.CompletionItemKind.Variable, insertText: `${v.name}}}`, range })) };
  },
});
monaco.languages.registerHoverProvider(languages, {
  provideHover(m, p) {
    const c = contexts.get(m.uri.toString());
    if (!c?.known) return null;
    for (const t of m.getLineContent(p.lineNumber).matchAll(/\{\{\s*([$\w][\w.-]*)\s*\}\}/g)) {
      const [from, to] = [t.index + 1, t.index + 1 + t[0].length];
      if (p.column >= from && p.column <= to) return { range: new monaco.Range(p.lineNumber, from, p.lineNumber, to), contents: [{ value: `**${t[1]!}**` }, { value: "`" + describe(c.known.get(t[1]!)).replaceAll("`", "'") + "`" }] };
    }
    return null;
  },
});

const API: [string, string, string][] = [
  ["baku.request.method", "baku.request.method", "Method, can be changed before the request"],
  ["baku.request.url", "baku.request.url", "URL, can be changed before the request"],
  ["baku.request.body", "baku.request.body", "Body text, can be changed before the request"],
  ["baku.request.headers.get", 'baku.request.headers.get("$1")', "Value of a header"],
  ["baku.request.headers.set", 'baku.request.headers.set("$1", "$2")', "Set a header before the request"],
  ["baku.request.headers.remove", 'baku.request.headers.remove("$1")', "Remove a header before the request"],
  ["baku.response.status", "baku.response.status", "Status code"],
  ["baku.response.time", "baku.response.time", "Duration in milliseconds"],
  ["baku.response.text", "baku.response.text()", "Body as text"],
  ["baku.response.json", "baku.response.json()", "Body as JSON"],
  ["baku.response.headers.get", 'baku.response.headers.get("$1")', "Value of a response header"],
  ["baku.variables.get", 'baku.variables.get("$1")', "Read a variable that is not secret"],
  ["baku.variables.set", 'baku.variables.set("$1", $2)', "Set a variable for this session"],
  ["baku.variables.unset", 'baku.variables.unset("$1")', "Remove a variable set by a script"],
  ["baku.test", 'baku.test("$1", () => {\n\t$2\n});', "Record a test result"],
  ["baku.expect", "baku.expect($1).toBe($2)", "toBe, toEqual, toContain, toMatch, toBeGreaterThan …, and not"],
  ["baku.uuid", "baku.uuid()", "Random UUID"],
  ["baku.randomInt", "baku.randomInt($1, $2)", "Random whole number"],
  ["baku.sha256", "baku.sha256($1)", "SHA-256 as hexadecimal text"],
  ["baku.base64.encode", "baku.base64.encode($1)", "Text to Base64"],
  ["baku.base64.decode", "baku.base64.decode($1)", "Base64 to text"],
  ["console.log", "console.log($1)", "Write to the console tab of the response"],
];
export const scriptApi = API;
monaco.languages.registerCompletionItemProvider("javascript", {
  triggerCharacters: ["."],
  provideCompletionItems(m, p) {
    if (!contexts.get(m.uri.toString())?.script) return { suggestions: [] };
    const before = /[\w.]*$/.exec(m.getLineContent(p.lineNumber).slice(0, p.column - 1))![0];
    const range = new monaco.Range(p.lineNumber, p.column - before.length, p.lineNumber, p.column);
    return { suggestions: API.map(([label, insertText, detail]) => ({ label, insertText, detail, filterText: label, kind: monaco.languages.CompletionItemKind.Function, insertTextRules: monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet, range })) };
  },
});

// GraphQL: the language service is loaded with the first schema or query.
const service = () => import("graphql-language-service");
monaco.languages.registerCompletionItemProvider("graphql", {
  triggerCharacters: [" ", ":", "$", "\n", "(", "@", "{"],
  async provideCompletionItems(m, p) {
    const schema = contexts.get(m.uri.toString())?.schema;
    if (!schema || /\{\{[^}]*$/.test(m.getLineContent(p.lineNumber).slice(0, p.column - 1))) return { suggestions: [] };
    const { getAutocompleteSuggestions, Position } = await service();
    const word = m.getWordUntilPosition(p);
    const range = new monaco.Range(p.lineNumber, word.startColumn, p.lineNumber, word.endColumn);
    const list = getAutocompleteSuggestions(schema, m.getValue(), new Position(p.lineNumber - 1, p.column - 1));
    return { suggestions: list.map((s) => ({ label: s.label, detail: s.detail ?? "", documentation: s.documentation ?? "", insertText: s.insertText ?? s.label, kind: monaco.languages.CompletionItemKind.Field, range })) };
  },
});
monaco.languages.registerHoverProvider("graphql", {
  async provideHover(m, p) {
    const schema = contexts.get(m.uri.toString())?.schema;
    if (!schema) return null;
    const { getHoverInformation, Position } = await service();
    const text = getHoverInformation(schema, m.getValue(), new Position(p.lineNumber - 1, p.column), undefined, { useMarkdown: true });
    return text ? { contents: [{ value: String(text) }] } : null;
  },
});

/** Marks mistakes in the text. */
export async function check(m: monaco.editor.ITextModel) {
  const language = m.getLanguageId();
  let markers: monaco.editor.IMarkerData[] = [];
  if (language === "json") {
    const e = checkJson(m.getValue());
    if (e) {
      const a = m.getPositionAt(e.offset);
      const word = m.getWordAtPosition(a);
      markers = [{ severity: monaco.MarkerSeverity.Error, message: e.message, startLineNumber: a.lineNumber, startColumn: a.column, endLineNumber: a.lineNumber, endColumn: Math.max(word?.endColumn ?? 0, a.column + 1) }];
    }
  } else if (language === "graphql" && m.getValue().trim()) {
    const { getDiagnostics } = await service();
    if (m.isDisposed()) return;
    const text = m.getValue().replace(/\{\{[^}]*\}\}/g, (v) => "0".repeat(v.length));
    markers = getDiagnostics(text, contexts.get(m.uri.toString())?.schema).map((d) => ({ severity: d.severity === 1 ? monaco.MarkerSeverity.Error : monaco.MarkerSeverity.Warning, message: typeof d.message === "string" ? d.message : d.message.value, startLineNumber: d.range.start.line + 1, startColumn: d.range.start.character + 1, endLineNumber: d.range.end.line + 1, endColumn: d.range.end.character + 1 }));
  }
  monaco.editor.setModelMarkers(m, "check", markers);
}
export { monaco };
