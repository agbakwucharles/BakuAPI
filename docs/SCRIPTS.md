# Scripts

Requests, folders and collections can have a script that runs before a request is sent and one that runs after the response. Folder scripts run first, from the outside in. Prefer the checks in the **Tests** tab where they are enough: they need no code.

```js
baku.test("returns a user", () => {
  baku.expect(baku.response.status).toBe(200);
  baku.expect(baku.response.json().id).toBeGreaterThan(0);
});
baku.variables.set("userId", baku.response.json().id);
```

| Object | What it offers |
| --- | --- |
| `baku.request` | `method`, `url`, `body` and `headers`. They can be changed before the request is sent. `headers` has `get`, `has`, `all`, `set` and `remove`. |
| `baku.response` | `status`, `time` (ms), `size` (bytes), `headers`, `text()` and `json()`. Only after the response. |
| `baku.variables` | `get`, `set` and `unset`. Values last until the app closes, or until the end of a run. |
| `baku.test(name, fn)` | A test. It fails if `fn` throws. |
| `baku.expect(value)` | `toBe`, `toEqual`, `toContain`, `toMatch`, `toHaveProperty`, `toHaveLength`, `toBeGreaterThan`, `toBeLessThan`, `toBeTruthy`, `toBeDefined`, `toBeNull`, and `not` before any of them |
| `baku.uuid()`, `baku.randomInt(min, max)` | Random values. Do not use them as keys or passwords. |
| `baku.sha256(text)`, `baku.base64.encode(text)`, `baku.base64.decode(text)` | Helpers |
| `console` | `log`, `info`, `warn` and `error` write to the **Console** tab. |

## What scripts cannot do

Scripts run in an embedded QuickJS engine without its system modules. There are no files, processes, network, timers or imports. A script is stopped after 3 seconds or at 64 MB of memory. Secret variables cannot be read or changed.

A script that did not come from your own typing, for example from an import or a Git pull, runs only after you have read and allowed it. A changed script has to be allowed again. The command line tool needs `--allow-scripts`.

Scripts written for other applications are imported as comments, because they use functions that do not exist here.
