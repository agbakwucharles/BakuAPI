import { useEffect, useRef } from "react";
import type { GraphQLSchema } from "graphql";
import type { EditorHandle } from "@/lib/actions";
import { check, monaco, setContext } from "@/lib/monaco";
import type { Known } from "@/lib/vars";
import { TOKEN } from "@/lib/vars";
import { cn } from "@/lib/utils";
import { isDark, useApp } from "@/store";

type Editor = monaco.editor.IStandaloneCodeEditor;
export interface EditorProps {
  value: string;
  onChange?: (v: string) => void;
  language: string;
  label: string;
  className?: string;
  known?: Map<string, Known>;
  schema?: GraphQLSchema;
  script?: boolean;
  placeholder?: string;
  /** Called with the editor, for a Format button */
  onReady?: (e: EditorHandle) => void;
}
export default function CodeEditor({ value, onChange, language, label, className, known, schema, script, placeholder, onReady }: EditorProps) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<Editor | null>(null);
  const change = useRef(onChange);
  const context = useRef({ known, schema, script, variables: Boolean(onChange) });
  const refresh = useRef<() => void>(() => undefined);
  const settings = useApp((s) => s.settings);
  const dark = isDark(settings);
  const readOnly = !onChange;

  useEffect(() => {
    change.current = onChange;
  });
  useEffect(() => {
    if (!host.current) return;
    const model = monaco.editor.createModel(value, language);
    const s = useApp.getState().settings;
    const e = monaco.editor.create(host.current, {
      model,
      theme: isDark(s) ? "baku-dark" : "baku-light",
      ariaLabel: label,
      readOnly,
      domReadOnly: readOnly,
      automaticLayout: true,
      minimap: { enabled: false },
      fontSize: s?.font_size ?? 13,
      fontFamily: 'ui-monospace, "SF Mono", "Cascadia Mono", "JetBrains Mono", Menlo, Consolas, monospace',
      wordWrap: s?.word_wrap ? "on" : "off",
      scrollBeyondLastLine: false,
      renderLineHighlight: readOnly ? "none" : "line",
      lineNumbersMinChars: 3,
      folding: true,
      tabSize: 2,
      padding: { top: 6, bottom: 6 },
      overviewRulerLanes: 0,
      scrollbar: { verticalScrollbarSize: 9, horizontalScrollbarSize: 9, alwaysConsumeMouseWheel: false },
      fixedOverflowWidgets: true,
      largeFileOptimizations: true,
      quickSuggestions: language === "graphql" || script === true,
      wordBasedSuggestions: "off",
      occurrencesHighlight: "off",
      links: false,
      unicodeHighlight: { ambiguousCharacters: false },
      contextmenu: false,
      placeholder,
    });
    editor.current = e;
    // These combinations belong to the application.
    for (const keys of [monaco.KeyMod.CtrlCmd | monaco.KeyCode.Enter, monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyK, monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyL, monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyB]) monaco.editor.addKeybindingRule({ keybinding: keys, command: null });
    const marks = e.createDecorationsCollection();
    let timer: ReturnType<typeof setTimeout> | undefined;
    refresh.current = () => {
      setContext(model, context.current);
      if (readOnly) return;
      const { known } = context.current;
      const text = model.getValue();
      const list = known && text.length < 500_000 ? [...text.matchAll(TOKEN)].filter((m) => !m[1]) : [];
      marks.set(list.slice(0, 2000).map((m) => ({ range: monaco.Range.fromPositions(model.getPositionAt(m.index), model.getPositionAt(m.index + m[0].length)), options: { inlineClassName: known?.has(m[2]!) ? "var-known" : "var-unknown" } })));
      clearTimeout(timer);
      timer = setTimeout(() => !model.isDisposed() && void check(model), 250);
    };
    refresh.current();
    const sub = model.onDidChangeContent(() => {
      change.current?.(model.getValue());
      refresh.current();
    });
    onReady?.(e);
    return () => {
      clearTimeout(timer);
      sub.dispose();
      setContext(model, null);
      editor.current = null;
      e.dispose();
      model.dispose();
    };
    // The editor lives as long as its language. Everything else is updated below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [language, readOnly]);

  useEffect(() => {
    const m = editor.current?.getModel();
    if (!m || m.getValue() === value) return;
    if (readOnly) m.setValue(value);
    // An edit instead of a new value keeps the undo history.
    else m.pushEditOperations([], [{ range: m.getFullModelRange(), text: value }], () => null);
  }, [value, readOnly]);
  useEffect(() => {
    context.current = { known, schema, script, variables: !readOnly };
    refresh.current();
  }, [known, schema, script, readOnly]);
  useEffect(() => {
    monaco.editor.setTheme(dark ? "baku-dark" : "baku-light");
    editor.current?.updateOptions({ fontSize: settings?.font_size ?? 13, wordWrap: settings?.word_wrap ? "on" : "off" });
  }, [dark, settings?.font_size, settings?.word_wrap]);

  return <div ref={host} className={cn("selectable h-full min-h-0 w-full overflow-hidden", className)} />;
}
