/** `Mod` is Command on macOS and Control elsewhere. */
export const COMMANDS = {
  send: { label: "Send, connect or run", keys: "Mod+Enter" },
  save: { label: "Save", keys: "Mod+S" },
  newRequest: { label: "New request", keys: "Mod+N" },
  closeTab: { label: "Close tab", keys: "Mod+W" },
  nextTab: { label: "Next tab", keys: "Ctrl+Tab" },
  previousTab: { label: "Previous tab", keys: "Ctrl+Shift+Tab" },
  cancel: { label: "Cancel the running request", keys: "Mod+." },
  search: { label: "Search collections", keys: "Mod+K" },
  focusUrl: { label: "Go to the address", keys: "Mod+L" },
  sidebar: { label: "Show or hide the sidebar", keys: "Mod+B" },
  import: { label: "Import", keys: "Mod+O" },
  settings: { label: "Settings", keys: "Mod+," },
} as const;
export type CommandId = keyof typeof COMMANDS;

const mac = () => /Mac/.test(navigator.userAgent);

/** The combination of a key press, such as `Mod+Shift+K`. Null while only modifiers are pressed. */
export function combination(e: Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">): string | null {
  if (["Control", "Meta", "Alt", "Shift", "Dead", "CapsLock"].includes(e.key)) return null;
  const mod = mac() ? e.metaKey : e.ctrlKey;
  const other = mac() ? e.ctrlKey : e.metaKey;
  // Alt changes the character on some keyboards, so letters come from the physical key then.
  const letter = /^(?:Key|Digit)(.)$/.exec(e.code)?.[1];
  const key = e.key === " " ? "Space" : e.altKey && letter ? letter : e.key.length === 1 ? e.key.toUpperCase() : e.key;
  return [mod && "Mod", other && (mac() ? "Ctrl" : "Meta"), e.altKey && "Alt", e.shiftKey && "Shift", key].filter(Boolean).join("+");
}
/** On Windows and Linux `Ctrl+Tab` is the same as `Mod+Tab`. */
const same = (a: string, b: string) => a === b || (!mac() && a.replace("Ctrl+", "Mod+") === b.replace("Ctrl+", "Mod+"));

export const keysOf = (id: CommandId, custom: Record<string, string>) => custom[id] ?? COMMANDS[id].keys;
export const commandFor = (combo: string, custom: Record<string, string>) => (Object.keys(COMMANDS) as CommandId[]).find((id) => keysOf(id, custom) && same(keysOf(id, custom), combo));

export function show(keys: string): string {
  if (!keys) return "Not set";
  const names: Record<string, string> = mac()
    ? { Mod: "⌘", Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Enter: "↩", Tab: "⇥" }
    : { Mod: "Ctrl", Meta: "Win" };
  return keys.split(/\+(?=.)/).map((k) => names[k] ?? k).join(mac() ? "" : "+");
}
/** Combinations without a modifier would block typing. */
export const usable = (combo: string) => /^(?:Mod|Ctrl|Alt|Meta)\+/.test(combo) || /^(?:Shift\+)?F\d+$/.test(combo);
