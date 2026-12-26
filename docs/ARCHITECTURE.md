# Architecture

```text
crates/core    bakuapi-core   the engine: files, variables, networking, tests, mocks. No interface, no database
crates/cli     bakuapi-cli    the engine for terminals and CI
src-tauri      bakuapi        the desktop app: commands, SQLite, settings, monitors
src            React          the interface
```

The app, the command line tool and the tests run the same engine. If something behaves differently between them, that is a bug.

## Core modules

| Module | Responsibility |
| --- | --- |
| `model`, `workspace` | The documents, and reading and writing them as files. See [FORMAT.md](FORMAT.md). |
| `secrets` | The operating system's credential store behind a small trait. Tests use a store in memory. |
| `vars` | `{{name}}` with a fixed order of layers |
| `prepare` | Saved request → exact bytes: inheritance, variables, encoding, authentication |
| `http`, `tls` | Sending with reqwest and rustls, timings, cookies, redirects, limits |
| `auth` | OAuth 2.0 with PKCE and a loopback redirect. Digest is answered in `http`. |
| `graphql`, `websocket`, `sse`, `grpc`, `stream` | Protocols. Everything that stays open reports through the same bounded channel. |
| `assertions`, `script` | Checks without code, and JavaScript in QuickJS |
| `engine` | One call that sends a request with everything that belongs to it |
| `runner`, `report` | Runs, JSON and JUnit reports |
| `mock`, `openapi`, `codegen`, `import` | What their names say |
| `redact` | Removes credentials from history, exports, logs and generated code |

## How a request is sent

1. The interface sends its draft, saved or not, to the `send` command with an id. `cancel` uses the same id.
2. The app finds out which scripts and outside files have not been approved. If there are any, it asks and stops.
3. The engine collects the layers of variables, runs the scripts before the request, prepares it and sends it.
4. Tests and the scripts after it run. The app stores a redacted entry in the history.
5. The interface gets the response. A large body stays in a temporary file, and the interface gets its first part.

Each request opens its own connections. This costs a little time, but the measured phases belong to that request alone, and nothing is shared between workspaces.

## Decisions

- **Files are the source of truth, SQLite is not.** There is no second copy of a workspace, so nothing has to be synchronized. Each file has a revision, the hash of its content. A write names the revision it is based on and fails if the file has changed.
- **Credentials are references in files.** When an item is saved, literal credentials move to the credential store, and the file says `stored: true`. The interface can replace a stored value but cannot read it.
- **What a workspace cannot decide.** Proxies, TLS exceptions, extra authorities, access to outside files, script approvals and exposing a mock server to the network are settings of the computer. A shared workspace can ask for the last three, never grant them.
- **TLS checks always run.** An exception for a host turns the failed check into a warning that is shown with the response.
- **The interface has no power of its own.** It may call the commands in `src-tauri/src/command_list.rs` and nothing else. The content security policy blocks remote code, and HTML previews run in a sandboxed frame without scripts.

## Interface

`src/store.ts` holds the state (Zustand) and all actions. `src/lib` has no React and holds the logic that is worth testing alone. Monaco loads separately from the first screen.
