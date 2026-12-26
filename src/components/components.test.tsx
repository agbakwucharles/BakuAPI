import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { App } from "@/App";
import type { Request } from "@/lib/types";
import { addEvents, draftOf, edit, MAX_ITEMS, openDoc, openRequest, reload, save, start, useApp, type RequestTab } from "@/store";
import { newRequest } from "@/lib/model";
import { backend } from "@/test/backend";
import { info, raw, response } from "@/test/fixtures";

// Monaco needs a real browser. It is covered by the end-to-end run.
vi.mock("./Editor", () => ({ default: (p: { value: string; label: string; onChange?: (v: string) => void }) => <textarea aria-label={p.label} value={p.value} readOnly={!p.onChange} onChange={(e) => p.onChange?.(e.target.value)} /> }));

const calls = (cmd: string) => backend.calls.filter((c) => c[0] === cmd).map((c) => c[1] as Record<string, unknown>);
const active = () => {
  const s = useApp.getState();
  return s.tabs.find((t) => t.id === s.active) as RequestTab;
};
beforeEach(async () => {
  backend.calls = [];
  backend.replies = { app_state: info, workspace_load: raw(), workspaces_list: info.workspaces, globals_get: [], mocks_running: [], session_get: { cookies: [], variables: {} }, scripts_pending: [], send: response(), body_text: { text: '{"a":1}', truncated: false }, history_list: [] };
  vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener: () => undefined }));
  render(<App />);
  await act(start);
});

it("opens a saved request and sends it", async () => {
  await userEvent.click(screen.getByRole("treeitem", { name: "List orders" }));
  expect(screen.getByRole("combobox", { name: "URL" })).toHaveValue("{{base}}/orders?page=1");
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByTestId("status")).toHaveTextContent("200 OK");
  expect(await screen.findByLabelText("Response body")).toHaveValue('{\n  "a": 1\n}');
  expect(calls("send")[0]).toMatchObject({ draft: { workspace: "w", parent: "c", environment: null } });
});
it("shows errors with their hint", async () => {
  backend.replies.send = () => Promise.reject({ kind: "dns", message: "No such host", hint: "Check the name" });
  act(() => openDoc("request", "r"));
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("No such hostCheck the name");
});
it("keeps the URL and the parameters in step while typing", async () => {
  act(() => openRequest(newRequest()));
  const url = screen.getByRole("combobox", { name: "URL" });
  await userEvent.type(url, "https://h/:id?a=1&b=");
  expect(url).toHaveValue("https://h/:id?a=1&b=");
  expect(active().draft).toMatchObject({ url: "https://h/:id", path_params: [{ name: "id" }], params: [{ name: "a", value: "1" }, { name: "b", value: "" }] });
  await userEvent.type(screen.getByRole("combobox", { name: "Value of a" }), "0");
  await userEvent.type(screen.getByRole("combobox", { name: "Value of b" }), "2");
  expect(url).toHaveValue("https://h/:id?a=10&b=2");
});
it("asks before changing production", async () => {
  act(() => {
    useApp.setState({ environment: "e" });
    openDoc("request", "d");
  });
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel" }));
  expect(calls("send")).toHaveLength(0);
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Send" }));
  await waitFor(() => expect(calls("send")).toHaveLength(1));
});
it("does not run foreign scripts without a decision", async () => {
  backend.replies.scripts_pending = [["Request", "evil()"]];
  act(() => openDoc("request", "r"));
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByText("evil()")).toBeInTheDocument();
  expect(calls("send")).toHaveLength(0);
  await userEvent.click(screen.getByRole("button", { name: "Send without scripts" }));
  await waitFor(() => expect(calls("send")[0]).toMatchObject({ draft: { skip_scripts: true } }));
  expect(calls("scripts_approve")).toHaveLength(0);
});
it("offers to overwrite a file that changed elsewhere", async () => {
  const revisions: unknown[] = [];
  backend.replies.item_save = (a: { revision: string | null; item: Request }) => {
    revisions.push(a.revision);
    if (a.revision) return Promise.reject({ kind: "conflict", message: "changed" });
    const w = raw();
    w.nodes[1] = { item: { ...a.item, node: "request" } as never, parent: "c", revision: "r3" };
    return { id: "r", workspace: w };
  };
  act(() => openDoc("request", "r"));
  act(() => edit<RequestTab>(active().id, (d) => ({ ...d, name: "Mine" })));
  let saved: Promise<boolean> | undefined;
  act(() => void (saved = save(active().id)));
  await userEvent.click(await screen.findByRole("button", { name: "Overwrite" }));
  expect(await saved).toBe(true);
  expect(revisions).toEqual(["r1", null]);
  expect(active()).toMatchObject({ revision: "r3", draft: { name: "Mine" } });
});
it("takes over changes from outside only where the user has none", async () => {
  act(() => {
    openDoc("request", "d");
    openDoc("request", "r");
  });
  act(() => edit<RequestTab>(active().id, (d) => ({ ...d, name: "Mine" })));
  const w = raw();
  w.nodes[1] = { ...w.nodes[1]!, item: { ...w.nodes[1]!.item, name: "Theirs" }, revision: "r2" };
  w.nodes[2] = { ...w.nodes[2]!, item: { ...w.nodes[2]!.item, name: "Changed by Git" }, revision: "d2" };
  backend.replies.workspace_load = w;
  await act(() => reload());
  const names = useApp.getState().tabs.map((t) => (t as RequestTab).draft.name);
  expect(names).toEqual(["Changed by Git", "Mine"]);
  // The old revision stays, so saving asks first.
  expect(active().revision).toBe("r1");
});
it("asks before closing a changed tab", async () => {
  act(() => openDoc("request", "r"));
  act(() => edit<RequestTab>(active().id, (d) => ({ ...d, name: "Mine" })));
  await userEvent.click(screen.getByRole("button", { name: "Close Mine" }));
  await userEvent.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(useApp.getState().tabs).toHaveLength(1);
});
it("filters the tree by name, address and method", async () => {
  await userEvent.type(screen.getByRole("textbox", { name: "Search collections" }), "delete");
  expect(screen.getAllByRole("treeitem").map((e) => e.getAttribute("aria-label"))).toEqual(["Orders", "Delete order"]);
});
it("stores a stored credential as a marker and never shows it", async () => {
  const w = raw();
  w.nodes[1]!.item.auth = { type: "bearer", token: { stored: true } };
  backend.replies.workspace_load = w;
  await act(() => reload());
  act(() => openDoc("request", "r"));
  await userEvent.click(screen.getByRole("tab", { name: "Authorization" }));
  expect(screen.getByText("Stored in the credential store")).toBeInTheDocument();
  expect(draftOf(active()).request.auth).toMatchObject({ token: { stored: true } });
});
it("limits the messages of a stream", () => {
  const item = (seq: number) => ({ type: "item" as const, seq, at: "", direction: "in" as const, kind: "text" as const, data: "", size: 0, truncated: false });
  let s = { state: "open" as const, detail: "", running: true, items: [], dropped: 0 } as Parameters<typeof addEvents>[0];
  s = addEvents(s, Array.from({ length: MAX_ITEMS }, (_, i) => item(i)));
  s = addEvents(s, [item(MAX_ITEMS), { type: "state", state: "closed", detail: "Bye" }]);
  expect(s).toMatchObject({ state: "closed", detail: "Bye", dropped: 1 });
  expect([s.items.length, s.items[0]!.seq]).toEqual([MAX_ITEMS, 1]);
});
it("uses the keyboard shortcuts", async () => {
  fireEvent.keyDown(window, { key: "n", code: "KeyN", ctrlKey: true });
  expect(active().draft.kind).toBe("http");
  fireEvent.keyDown(window, { key: "w", code: "KeyW", ctrlKey: true });
  await waitFor(() => expect(useApp.getState().tabs).toHaveLength(0));
});
