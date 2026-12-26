<p align="center"><img src="src-tauri/icons/128x128@2x.png" width="112" alt="BakuAPI logo"></p>

<h1 align="center">BakuAPI</h1>

<p align="center">A lightweight, open-source, local-first API development studio for REST, GraphQL, WebSocket, and automated API testing.<br>Part of <strong>Baku Tools</strong> by <a href="https://www.techwithbaku.app/">TechWithBaku</a>.</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/agbakwucharles/BakuAPI" alt="License: MIT"></a>
  <a href="https://github.com/agbakwucharles/BakuAPI/actions/workflows/ci.yml"><img src="https://github.com/agbakwucharles/BakuAPI/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="https://github.com/agbakwucharles/BakuAPI/releases"><img src="https://img.shields.io/github/v/release/agbakwucharles/BakuAPI?include_prereleases&label=release" alt="Latest release"></a>
  <a href="#supported-systems"><img src="https://img.shields.io/badge/tested%20on-macOS-informational" alt="Tested platform: macOS"></a>
</p>

![BakuAPI with a JSON request in the editor and the response of a local demo server below it](docs/screenshots/request-editor.png)


BakuAPI is a desktop app for building, testing, mocking and documenting APIs: HTTP, GraphQL, WebSocket, Server-Sent Events and gRPC. It runs on Linux, macOS and Windows, and a command line tool runs the same collections in CI.

Everything stays on your computer. There is no account, no cloud service, no telemetry and no advertising. BakuAPI is open source under the [MIT license](LICENSE), by TechWithBaku.

> **Status: 0.1, first release.** It has been run and tested on macOS (Apple silicon). On Linux and Windows, CI builds the code and runs the tests, but nobody has tried the app by hand. [docs/STATUS.md](docs/STATUS.md) lists exactly what has been verified.

## What it does

- **Requests.** All methods and body types, variables, cookies, redirects, HTTP/1.1 and HTTP/2, proxies, client certificates, and the real time of each phase. The desktop app is not bound by CORS, and it tells you when a browser would be.
- **GraphQL.** Schema explorer, completion and checks while you type, and subscriptions.
- **Live connections.** WebSocket, Server-Sent Events, and all four kinds of gRPC call from `.proto` files or server reflection.
- **Authentication.** Basic, bearer, API key, digest, OAuth 2.0 (authorization code with PKCE, client credentials) and client certificates. Folders pass their settings on.
- **Tests.** Checks without code, sandboxed JavaScript for the rest, and a runner with data files, parallel requests and reports.
- **Mock servers.** From scratch, from saved responses or from an OpenAPI document. They listen on this computer only, unless you decide otherwise.
- **Documentation.** Browse and check OpenAPI documents. Documentation made from your own requests is labeled as observed, not as validated.
- **Monitoring.** Repeats a request while the app is open and charts the result.
- **Import and export.** Postman, OpenAPI, Swagger, HAR and cURL, with a report of everything that did not fit. Code for JavaScript, TypeScript, Python, Go and Rust.

## Made for Git

A workspace is a folder of small YAML files, one per request. Review them, merge them and share them as you do with code. The [format is documented](docs/FORMAT.md), and BakuAPI refuses to overwrite a file that changed in the meantime.

Passwords, tokens and keys are never in those files. They are kept in Keychain, Windows Credential Manager or Secret Service, and everybody who uses the workspace enters their own.

## Screenshots

The real interface and backend, connected to a throwaway server on the same computer. For these pictures the interface ran in a browser through a development bridge, so they have no window frame.

**Response viewer with formatted JSON**

![Response viewer with formatted JSON](docs/screenshots/response-viewer.png)

**Checks without code and their results**

![Checks without code and their results](docs/screenshots/test-results.png)

**Report of a collection run with the response time of each request**

![Report of a collection run with the response time of each request](docs/screenshots/collection-run.png)

**GraphQL query and its response**

![GraphQL query and its response](docs/screenshots/graphql.png)

## Supported systems

| System | State |
| --- | --- |
| macOS, Apple silicon | Run and tested |
| Linux, x86-64 | Set up in CI, [not yet tested as an app](docs/STATUS.md) |
| Windows 10 and 11, x86-64 | Set up in CI, [not yet tested](docs/STATUS.md) |

## Technology

| Part | Built with |
| --- | --- |
| Desktop shell | Tauri 2 |
| Engine | Rust, Tokio, reqwest, rustls, QuickJS, SQLite |
| Interface | React 19, TypeScript, Tailwind CSS, Radix UI, Monaco Editor, Recharts |
| Build and tests | Vite, Vitest, Playwright, Cargo, Yarn 1 |

## Install

There are no published downloads yet. Build it from source. You need [Rust](https://rustup.rs) 1.95 or later, Node.js 22 or later, Yarn 1, and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

```sh
yarn install
yarn tauri dev      # run in development
yarn tauri build    # build an installer for this system
```

To run the checks:

```sh
yarn lint && yarn test && yarn build
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

[docs/INSTALLATION.md](docs/INSTALLATION.md) covers installers and system requirements.

## Run collections in CI

```sh
cargo build --release -p bakuapi-cli
target/release/bakuapi-cli run ./api -e Staging --report-junit report.xml
```

The exit code is 0 only if everything passed. [docs/CLI.md](docs/CLI.md) explains secrets, reports and GitHub Actions. To see it work, start the mock server of the [example workspace](examples/demo) and test it:

```sh
bakuapi-cli mock examples/demo Pets &
BAKUAPI_SECRET_TOKEN=anything bakuapi-cli run examples/demo -e Local --allow-scripts
```

## Privacy

BakuAPI only contacts the addresses in the requests, OAuth settings, monitors and proxies that you set up. It does not check for updates.

## Known limits

- HTTP/3 is not supported.
- WebSocket connections do not use the proxy.
- Scripts of other applications are imported as comments. They do not run.
- Monitors run while the app is open. There is no background service.
- Cookies are kept until the app closes, separately for each workspace and environment.

## Architecture

The desktop app, the command line tool and the tests share one Rust engine, `crates/core`. `crates/cli` is the command line tool, and `src-tauri` adds commands, history, settings and monitors for the React interface. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) describes the modules.

## Roadmap

- Run the app and its installers on Linux and Windows
- Try imports of large real collections
- Sign and notarize releases
- Consider HTTP/3, a proxy for WebSocket, more OAuth grants, and recording a mock from live traffic

## Documentation

[Installation](docs/INSTALLATION.md) · [Workspace files](docs/FORMAT.md) · [Scripts](docs/SCRIPTS.md) · [Command line and CI](docs/CLI.md) · [Architecture](docs/ARCHITECTURE.md) · [Development](docs/DEVELOPMENT.md) · [Status](docs/STATUS.md)

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains the rules and checks, and the [code of conduct](CODE_OF_CONDUCT.md) applies everywhere in the project. Report vulnerabilities privately, as [SECURITY.md](SECURITY.md) describes.

## License and maintainer

BakuAPI is released under the [MIT license](LICENSE). Licenses of the software it uses are listed in [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md).

Maintained by Charles, [TechWithBaku](https://www.techwithbaku.app/) · [GitHub](https://github.com/agbakwucharles)
