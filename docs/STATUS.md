# Status

Version 0.1.0, unreleased. Last checked on 25 December 2026.

"Verified" below means that it was run and the result was checked. Everything else is listed as not verified, even where the code exists.

## Verified

On macOS 27 with Apple silicon:

- **87 Rust tests** against servers on loopback: all methods and body types, redirects, cookies, HTTP and SOCKS proxies, timeouts, limits and cancellation, HTTP/1.1 and HTTP/2, TLS exceptions and client certificates, digest, OAuth 2.0 with PKCE and refresh, GraphQL subscriptions, WebSocket, Server-Sent Events, all four kinds of gRPC call, variables, tests, script isolation, runs, reports, mock servers, imports and exports, redaction, credentials, workspace files and the database.
- **29 interface tests**, and the type and lint checks.
- **17 end-to-end steps** in Chromium that drive the real interface against the real backend: from an empty app over every kind of request, tests, imports, mock servers, documentation, monitoring, production warnings, drag and drop, settings and themes to a restart. They also check that no credential reaches a file or the database.
- **The command line tool**, with secrets, reports and exit codes, and on the example workspace.
- **The packaged app and disk image** build. The app starts in the system's webview, restores its tabs, and its code editor works under the content security policy.
- **The credential store**, with a value written to, read from and deleted from the Keychain.

The Intel version also builds, and starts on this computer through Rosetta. It has not been run on an Intel Mac.

CI builds all three crates and runs the Rust tests on Linux, macOS and Windows (x86-64 for the first and last). It runs the end-to-end steps on Linux.

## Not verified

- **Linux and Windows.** Nobody has used the app window there, and the AppImage, DEB, RPM and NSIS packages have not been built. This includes the credential stores of both systems.
- **By hand in the packaged app:** choosing files and folders in system dialogs, signing in with OAuth through the system browser, and entering credentials that go to the Keychain. The code behind them has tests.
- **Real services.** OAuth was tested against a local server, not against a commercial provider. gRPC was tested against small test servers.
- **Postman, HAR and OpenAPI files from real projects.** Imports were tested with small examples.
- **The release workflow.** Written, but never run. The CI workflow runs on every push.

## Known limitations

- HTTP/3 is not supported, and WebSocket connections do not use the proxy.
- Digest authentication is not available for WebSocket and gRPC. OAuth 2.0 has the authorization code and client credentials grants only.
- Encrypted private keys have to be decrypted before they are added.
- Runs and monitors send HTTP and GraphQL requests, not connections that stay open.
- Monitors run while the app is open, at most every 10 seconds.
- Scripts of other applications are imported as comments.
- Cookies and variables set by scripts are kept until the app closes.
- The history is not encrypted. Credentials are removed from it, other private data is not.
- Packages are not signed or notarized, and there is no automatic update.

## Dependencies

`scripts/advisories.mjs` finds no known vulnerability in the packages that ship with the app. Monaco pins an older DOMPurify, so `package.json` replaces it with a fixed release. The Rust crates `chrono`, `zvariant`, `zvariant_derive` and `zbus_names` work but are marked as unmaintained. The last three come with the Linux credential store.

## Remaining work

1. Build and try the packages on Fedora, Ubuntu, Debian, Windows and, by hand, on macOS.
2. Run the release workflow and try its files.
3. Try imports of large real collections and collect what the reports say.
4. Sign and notarize releases.
5. Consider HTTP/3, a proxy for WebSocket, more OAuth grants, and recording a mock from live traffic.
