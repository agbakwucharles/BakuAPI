// Drives the real interface against the real backend, through the development bridge.
// Everything it contacts is a throwaway server on this computer.
//
//   yarn build && cargo build -p bakuapi --features devbridge --example devbridge && yarn e2e
//
// BAKUAPI_BROWSER  path of a Chromium build, if Playwright's own is not installed
// BAKUAPI_SHOTS    folder for screenshots
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { start } from "./servers.mjs";

const PORT = 1498;
const shots = process.env.BAKUAPI_SHOTS;
if (shots) mkdirSync(shots, { recursive: true });
const { seen, base, grpc } = await start();
const data = mkdtempSync(join(tmpdir(), "bakuapi-e2e-"));
const exe = join("target", "debug", "examples", process.platform === "win32" ? "devbridge.exe" : "devbridge");
const bridge = spawn(exe, [data, String(PORT)], { stdio: ["ignore", "pipe", "inherit"] });
process.on("exit", () => {
  bridge.kill();
  rmSync(data, { recursive: true, force: true });
});
await new Promise((ok, fail) => {
  bridge.stdout.on("data", (d) => String(d).includes("dev bridge") && ok());
  bridge.on("exit", (code) => fail(new Error(`The bridge stopped with code ${code}`)));
});

const browser = await chromium.launch({ executablePath: process.env.BAKUAPI_BROWSER });
const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "dark", permissions: ["clipboard-read", "clipboard-write"] });
const page = await context.newPage();
page.setDefaultTimeout(8000);
const problems = [];
// The bridge answers a failed command with status 400, which the browser logs. The interface handles those.
page.on("console", (m) => ["error", "warning"].includes(m.type()) && !m.text().includes("status of 400") && !m.text().includes("Blocked script execution in 'about:srcdoc'") && problems.push(m.text()));
page.on("pageerror", (e) => problems.push(e.stack ?? e.message));

const button = (name, scope = page) => scope.getByRole("button", { name, exact: typeof name === "string" });
const section = async (name) => {
  const b = button(name, page.getByRole("navigation", { name: "Main" }));
  if ((await b.getAttribute("aria-pressed")) !== "true") await b.click();
};
const tab = (name) => page.getByRole("tab", { name }).click();
const pick = async (label, option, scope = page) => {
  await scope.getByRole("combobox", { name: label, exact: true }).first().click();
  await page.getByRole("option", { name: option, exact: typeof option === "string" }).first().click();
};
const see = (text, scope = page) => scope.getByText(text).first().waitFor();
const dialog = page.getByRole("dialog");
const url = page.getByRole("combobox", { name: "URL", exact: true });
const status = page.getByTestId("status");
const tree = (name) => page.getByRole("treeitem", { name, exact: true });
/** The text of a Monaco editor, which only renders visible lines. */
const code = (label) => page.locator(".monaco-editor", { has: page.getByLabel(label) }).first();
const text = async (label) => (await code(label).locator(".view-lines").innerText()).replaceAll("\u00a0", " ");
const type = async (label, value) => {
  await code(label).locator(".view-lines").click();
  await page.keyboard.press("ControlOrMeta+A");
  // Typing a bracket over a selection would wrap it.
  await page.keyboard.press("Delete");
  await page.keyboard.insertText(value);
};
const until = async (f, what) => {
  for (let i = 0; i < 80; i++) {
    if (await f()) return;
    await page.waitForTimeout(100);
  }
  throw new Error(`Timed out: ${what}`);
};
const files = (dir = join(data, "workspaces")) => readdirSync(dir).flatMap((f) => (statSync(join(dir, f)).isDirectory() ? files(join(dir, f)) : [join(dir, f)]));
const everything = () => files().map((f) => readFileSync(f, "utf8")).join("\n");
const create = async (kind, address) => {
  await button("New request").first().click();
  await page.getByRole("menuitem", { name: kind, exact: true }).click();
  await url.fill(address);
};
const saveAs = async (name, folder) => {
  await button("Save").first().click();
  await dialog.getByLabel("Name", { exact: true }).fill(name);
  if (folder) await pick("Save in", folder, dialog);
  await button("Save", dialog).click();
  await dialog.waitFor({ state: "hidden" });
};
let n = 0;
const shot = async (name) => shots && page.screenshot({ path: join(shots, `${String(++n).padStart(2, "0")}-${name}.png`) });

const steps = {
  async "create a workspace, a collection and an environment"() {
    await page.goto(`http://127.0.0.1:${PORT}/`);
    await see("Start with a workspace");
    await shot("welcome");
    await button("New workspace").first().click();
    await dialog.getByLabel("Name").fill("Bookshop");
    await button("Create", dialog).click();
    await see("No collections yet");
    await button("New collection").last().click();
    await dialog.getByLabel("Name").fill("Shop API");
    await button("Create", dialog).click();
    await tree("Shop API").waitFor();
    await section("Environments");
    await button("New environment").click();
    await page.getByLabel("Name", { exact: true }).fill("Local");
    await page.getByLabel("Name 1").fill("base");
    await page.getByLabel("Value of base").fill(base);
    await page.getByLabel("Name 2").fill("token");
    await page.getByRole("row").nth(1).getByRole("checkbox", { name: "Secret" }).click();
    await page.getByLabel("Secret value of token").fill("s3cret-token-value");
    await shot("environment");
    await button("Save").click();
    await see("Local", page.getByRole("complementary"));
    await pick("Active environment", "Local");
    await until(() => everything().includes("name: token"), "the environment file");
    assert(!everything().includes("s3cret-token-value"), "secrets stay out of files");
  },
  async "send a request with variables and look at the response"() {
    await section("Collections");
    await create("HTTP", "");
    // Typing opens the list of variables.
    await url.pressSequentially("{{ba");
    await page.getByRole("option", { name: /base/ }).click();
    await url.press("End");
    await url.pressSequentially("/items?page=3");
    assert.equal(await page.getByLabel("Value of page").inputValue(), "3");
    await url.press("Enter");
    await until(async () => (await status.textContent()) === "200 OK", "the status");
    await until(async () => (await text("Response body")).includes('"page": 3'), "the body");
    await shot("response");
    await button("Tree").click();
    await see("Item 1".replace("Item 1", "items"));
    await shot("tree");
    await tab(/^Headers/).catch(() => undefined);
    await page.getByRole("tab", { name: /^Headers/ }).last().click();
    await see("only pages of https://shop.example could read");
    await page.getByRole("tab", { name: /^Cookies/ }).click();
    await see("visit");
    await tab("Timing");
    await see("The connection is not encrypted");
    await shot("timing");
    await tab("Sent request");
    await see("GET", page.getByRole("tabpanel").last());
  },
  async "test, save and find it again"() {
    await page.getByRole("tab", { name: /^Tests/ }).first().click();
    await button("+ Status").click();
    await button("+ JSON value").click();
    await page.getByLabel("Name or path").fill("$.items[0].name");
    await pick("Condition", "equals", page.locator("div", { has: page.getByLabel("Name or path") }).last().locator("xpath=../.."));
    await page.getByLabel("Expected value").last().fill("Item 2");
    await button("Send").click();
    await see(/Item 1/, page.getByRole("tabpanel", { name: /Tests ✕/ }));
    await page.getByLabel("Expected value").last().fill("Item 1");
    await button("Send").click();
    await until(async () => (await page.getByRole("tab", { name: /^Tests/ }).last().textContent()) === "Tests2", "passing tests");
    await shot("tests");
    await saveAs("List items");
    await tree("List items").waitFor();
    await section("History");
    await until(async () => (await page.getByRole("list", { name: "History" }).getByRole("listitem").count()) >= 3, "history");
    await shot("history");
    await section("Collections");
  },
  async "keep credentials in the store and send them"() {
    await create("HTTP", "{{base}}/echo");
    await pick("Method", "POST");
    await page.getByRole("tab", { name: /^Body/ }).first().click();
    await pick("Body type", "JSON");
    await type("Body", '{"id": {{$timestamp}}, "name": "x"}');
    await button("Format").click();
    await until(async () => (await text("Body")).includes('  "name": "x"'), "formatted JSON");
    await tab("Authorization");
    await pick("Authentication", "Bearer token");
    await page.getByLabel("Token", { exact: true }).fill("literal-credential-123");
    await saveAs("Create item");
    await see("Stored in the credential store");
    assert(!everything().includes("literal-credential-123"), "the credential is not in a file");
    await button("Send").click();
    await until(async () => (await status.textContent()) === "200 OK", "the status");
    const got = seen.at(-1);
    assert.equal(got.headers.authorization, "Bearer literal-credential-123");
    assert.match(got.body, /"id": \d{10},/);
    await tab("Sent request");
    await see("Bearer ••••••");
    await shot("credentials");
    await button("Generate code").click();
    await until(async () => (await text("Generated code")).includes("curl"), "code");
    assert(!(await text("Generated code")).includes("literal-credential-123"));
    await pick("Language", /Python.*requests/i, dialog);
    await until(async () => (await text("Generated code")).includes("import requests"), "Python");
    await shot("code");
    await page.keyboard.press("Escape");
  },
  async "show other kinds of bodies"() {
    await create("HTTP", "{{base}}/big");
    await button("Send").click();
    await until(async () => (await text("Response body").catch(() => "")).includes("12345678901234567890"), "exact numbers");
    await url.fill("{{base}}/page");
    await button("Send").click();
    await button("Preview").click();
    const frame = page.frameLocator("iframe");
    await frame.getByText("Preview works").waitFor();
    assert.equal(await frame.locator("#t").textContent(), "static", "scripts are blocked");
    await url.fill("{{base}}/feed.xml");
    await button("Send").click();
    await until(async () => (await text("Response body").catch(() => "")).includes("    <title>One</title>"), "formatted XML");
    await button("Tree").click();
    await see("entry");
    await url.fill("{{base}}/pixel.png");
    await button("Send").click();
    await page.getByAltText("Response").waitFor();
    await url.fill("{{base}}/slow");
    await button("Send").click();
    await button("Cancel").first().click();
    await see("cancelled").catch(() => see("Cancelled"));
    await url.fill("{{nope}}/x");
    await button("Send").click();
    await page.getByRole("alert").getByText("nope").waitFor();
    await shot("missing-variable");
    await page.locator("[role=tab][aria-selected=true]").first().locator("xpath=..").getByRole("button", { name: /^Close/ }).click();
    await button("Discard changes", dialog).click();
  },
  async "explore and query GraphQL"() {
    await create("GraphQL", "{{base}}/graphql");
    await button("Load schema").first().click();
    await see("Completion and checks use the loaded schema");
    await type("GraphQL query", "query Find($id: ID!) { book(id: $id) { title  } }");
    await page.keyboard.press("Home");
    for (let i = 0; i < 45; i++) await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Control+Space");
    await page.locator(".suggest-widget").getByText("author").first().waitFor();
    await shot("graphql-completion");
    await page.keyboard.press("Escape");
    await type("GraphQL variables", '{"id": "2"}');
    await button("Send").click();
    await until(async () => (await text("Response body").catch(() => "")).includes("Solaris"), "the book");
    await tab("Schema");
    await button("Query").click();
    await see("Finds a book");
    await shot("graphql-schema");
    await saveAs("Find a book");
  },
  async "talk over WebSocket and listen to events"() {
    await create("WebSocket", `${base.replace("http", "ws")}/socket`);
    await button("Connect").click();
    await until(async () => (await page.getByTestId("stream-state").textContent()) === "Connected", "the connection");
    await type("Message to send", "ping {{$randomInt}}");
    await button("Send message").click();
    await see(/^echo: ping \d+$/);
    await see('{"hello":"client"}');
    await shot("websocket");
    await button("Disconnect").click();
    await until(async () => (await page.getByTestId("stream-state").textContent()) === "Closed", "the end");
    await saveAs("Socket");
    await create("Server-Sent Events", "{{base}}/events");
    await button("Connect").click();
    await see('{"n":5}');
    await page.getByLabel("Filter messages").fill('"n":2}');
    await until(async () => (await page.getByRole("list", { name: "Messages" }).getByRole("listitem").count()) === 1, "the filter");
    await button("Disconnect").click();
    await until(async () => (await page.getByTestId("stream-state").textContent()) === "Closed", "the end");
    await saveAs("Events");
  },
  async "call gRPC from a file that was added outside"() {
    const dir = files().find((f) => f.includes("list-items")).replace(/[^/\\]+$/, "");
    const root = join(data, "workspaces", "bookshop");
    writeFileSync(join(root, "hello.proto"), 'syntax = "proto3"; package shop; message Hello { string name = 1; } service Greeter { rpc Greet(Hello) returns (Hello); }');
    writeFileSync(join(dir, "greet.request.yaml"), `id: greet\nname: Greet\norder: 20\nkind: grpc\nmethod: ""\nurl: ${grpc}\ngrpc:\n  protos: [hello.proto]\n  method: ""\n  message: ""\n`);
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await tree("Greet").click();
    await button("Load services").click();
    await pick("Method", "shop.Greeter/Greet");
    await tab("Message");
    await until(async () => (await text("gRPC message")).includes('"name"'), "the template");
    await type("gRPC message", '{"name": "Baku"}');
    await button("Call").click();
    await see(/Hello Baku/);
    await see(/OK \(0\)/);
    await shot("grpc");
    await button("Save").click();
  },
  async "import a collection and decide about its script"() {
    await section("Collections");
    await page.keyboard.press("ControlOrMeta+O");
    const collection = { info: { name: "Legacy", schema: "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" }, item: [{ name: "Old request", request: { method: "GET", url: `${base}/items?page=1` }, event: [{ listen: "test", script: { exec: ["pm.test('ok', () => {})"] } }] }] };
    await dialog.getByLabel("Text to import").fill(JSON.stringify(collection));
    await button("Read text", dialog).click();
    await see("Compatibility report");
    await shot("import");
    await button("Import", dialog).click();
    await tree("Old request").waitFor();
    // A script that arrives with a pull has to be allowed.
    const file = files().find((f) => f.includes("old-request"));
    writeFileSync(file, readFileSync(file, "utf8").replace(/\nscripts:[\s\S]*?(?=\n\S|$)/, "").trimEnd() + "\nscripts:\n  after: baku.test('from outside', () => {})\n");
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await page.waitForTimeout(300);
    await tree("Old request").click();
    await button("Send").click();
    await see("baku.test('from outside', () => {})", dialog);
    await shot("script-approval");
    await button("Allow and send", dialog).click();
    await until(async () => (await status.textContent()) === "200 OK", "the status");
    await page.getByRole("tab", { name: /^Tests/ }).last().click();
    await see("from outside");
    await page.keyboard.press("ControlOrMeta+O");
    await dialog.getByLabel("Text to import").fill(`curl -X PUT ${base}/echo -H 'X-Test: 1' -d '{"a":1}'`);
    await button("Open as request", dialog).click();
    await until(async () => (await url.inputValue()) === `${base}/echo`, "the cURL request");
    await button(/^Close /, page.locator("[role=tab][aria-selected=true]").first().locator("xpath=..")).click();
    await button("Discard changes", dialog).click();
  },
  async "run a collection"() {
    await tree("Shop API").hover();
    await button("Actions for Shop API").click();
    await page.getByRole("menuitem", { name: "Run" }).click();
    await see("Nothing has been sent yet");
    await see(`${base}/items?page=3`);
    await page.getByLabel("Iterations").fill("4");
    await page.getByLabel("Iterations").press("Enter");
    await page.getByLabel("Requests at the same time").fill("3");
    await page.getByLabel("Requests at the same time").press("Enter");
    await shot("runner");
    await button("Run 12 requests").click();
    await see("12 passed, 0 failed");
    await page.getByRole("figure", { name: "Response time of each request" }).waitFor();
    await page.waitForTimeout(200);
    await shot("report");
  },
  async "serve a mock from saved examples"() {
    await tree("List items").click();
    await button("Send").click();
    await until(async () => (await status.textContent()) === "200 OK", "the status");
    await button("Save as example").click();
    await button("Save").click();
    await section("Mock servers");
    await button("New mock server").click();
    await page.getByLabel("Name", { exact: true }).fill("Shop mock");
    await pick("Add routes from examples", "Shop API");
    await see("/items");
    await button("Start").click();
    const address = await page.getByText(/^http:\/\/127\.0\.0\.1:\d+$/).first().textContent();
    const r = await fetch(`${address.trim()}/items`);
    assert.equal((await r.json()).items.length, 5);
    await see("GET /items").catch(() => see("/items", page.getByRole("list", { name: "Received requests" })));
    await shot("mock");
    await button("Stop").click();
    await button("Start").waitFor();
  },
  async "document an API"() {
    await section("API documentation");
    await button("Import a specification").click();
    const spec = { openapi: "3.1.0", info: { title: "Pets", version: "1.2", description: "Everything about pets" }, servers: [{ url: base }], paths: { "/pets/{id}": { get: { operationId: "getPet", summary: "Find a pet", tags: ["pets"], parameters: [{ name: "id", in: "path", required: true, schema: { type: "integer" } }], responses: { 200: { description: "A pet", content: { "application/json": { schema: { $ref: "#/components/schemas/Pet" } } } } } } } }, components: { schemas: { Pet: { type: "object", properties: { id: { type: "integer" }, name: { type: "string", example: "Rex" } } } } } };
    await dialog.getByLabel("Text to import").fill(JSON.stringify(spec));
    await button("Read text", dialog).click();
    await button("Import", dialog).click();
    await dialog.waitFor({ state: "hidden" });
    await tree("Pets").waitFor();
    await section("API documentation");
    await button(/^pets/i, page.getByRole("complementary")).first().click();
    await see("Structure is valid");
    await button(/\/pets\/\{id\}/).click();
    await see("Rex");
    await shot("docs");
    await button("Shop API", page.getByRole("complementary")).click();
    await see("Observed from saved requests");
  },
  async "monitor a request"() {
    await section("Runs and monitoring");
    await button("Monitoring", page.getByRole("complementary")).click();
    await button("New monitor").click();
    await pick("Request", /List items/, dialog);
    await dialog.getByLabel("Interval").fill("10");
    await dialog.getByLabel("Interval").press("Tab");
    await button("Start monitoring", dialog).click();
    await see("Working");
    await see(/100% of the last/);
    await shot("monitoring");
  },
  async "warn about production"() {
    await section("Environments");
    await page.getByRole("complementary").getByText("Local", { exact: true }).click();
    await pick("Kind", "Production");
    await button("Save").click();
    await see("Local (production)");
    await section("Collections");
    await tree("Create item").click();
    const before = seen.length;
    await button("Send").click();
    await see("Send to production?");
    await shot("production");
    await button("Cancel", dialog).click();
    assert.equal(seen.filter((s, i) => i >= before && s.path === "/echo").length, 0);
  },
  async "move items by dragging"() {
    await tree("Shop API").hover();
    await button("Add to Shop API").click();
    await page.getByRole("menuitem", { name: "New folder" }).click();
    await dialog.getByLabel("Name").fill("Archive");
    await button("Create", dialog).click();
    await tree("Archive").waitFor();
    await tree("Socket").dragTo(tree("Archive"));
    await until(async () => (await tree("Socket").getAttribute("aria-level")) === "3", "the new place");
    await until(() => files().some((f) => /archive.+socket/i.test(f)), "the moved file");
    await page.getByLabel("Search collections").fill("socket");
    assert.equal(await page.getByRole("treeitem").count(), 3);
    await page.getByLabel("Search collections").fill("");
  },
  async "change settings and use them"() {
    await page.keyboard.press("ControlOrMeta+,");
    await pick("Theme", "Light");
    await until(() => page.evaluate(() => !document.documentElement.classList.contains("dark")), "the light theme");
    await tab("Keyboard");
    const line = page.locator("div", { hasText: /^Show or hide the sidebar/ }).last().locator("xpath=..");
    await line.getByRole("button").first().click();
    await page.keyboard.press("Alt+S");
    await shot("settings-light");
    await page.keyboard.press("Alt+S");
    await page.getByRole("complementary").waitFor({ state: "detached" });
    await page.keyboard.press("Alt+S");
    await page.getByRole("complementary").waitFor();
    await tree("List items").click();
    await button("Send").click();
    await until(async () => (await status.textContent()) === "200 OK", "the status");
    await page.waitForTimeout(400);
    await shot("light");
    await button("Response on the right").click();
    await page.waitForTimeout(300);
    await shot("light-split");
  },
  async "come back to the same place without credentials on disk"() {
    await create("HTTP", "https://example.invalid/?token=url-credential-9");
    await tab("Authorization");
    await pick("Authentication", "Basic");
    await page.getByLabel("Password", { exact: true }).fill("typed-password-9");
    await page.waitForTimeout(1100);
    await page.reload();
    await until(async () => (await url.inputValue()).startsWith("https://example.invalid/"), "the open tab");
    const disk = readdirSync(data).filter((f) => f.startsWith("bakuapi.sqlite")).map((f) => readFileSync(join(data, f), "latin1")).join("");
    for (const s of ["typed-password-9", "url-credential-9", "s3cret-token-value", "literal-credential-123"]) assert(!disk.includes(s), `${s} is in the database`);
    assert(await page.getByRole("tab", { name: /List items/ }).count());
  },
};

let [failed, passed] = [0, 0];
const began = Date.now();
for (const [name, run] of Object.entries(steps)) {
  const t = Date.now();
  try {
    await run();
    passed++;
    console.log(`ok    ${name} (${Date.now() - t} ms)`);
  } catch (e) {
    failed++;
    console.log(`FAIL  ${name}\n      ${String(e.stack ?? e).split("\n").slice(0, 14).join("\n      ")}`);
    await shot(`failed-${failed}`);
    // Later steps use what earlier ones made.
    break;
  }
}
if (problems.length) console.log(`\nMessages in the browser console:\n${[...new Set(problems)].join("\n").slice(0, 4000)}`);
console.log(`\n${passed} of ${Object.keys(steps).length} passed in ${Math.round((Date.now() - began) / 1000)} s`);
await browser.close();
process.exit(failed || problems.length ? 1 : 0);
