/** The part of the editor that buttons need. The editor itself is loaded later. */
export interface EditorHandle {
  focus(): void;
  getAction(id: string): { run(): Promise<void> } | null;
}
export const format = (e: EditorHandle | null) => void e?.getAction("editor.action.formatDocument")?.run();
export const find = (e: EditorHandle | null) => {
  e?.focus();
  void e?.getAction("actions.find")?.run();
};
