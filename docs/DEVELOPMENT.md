# Development

Install what [INSTALLATION.md](INSTALLATION.md#build-requirements) lists, then:

```sh
yarn install
yarn tauri dev
```

## Checks

```sh
yarn typecheck && yarn lint && yarn test && yarn build
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All tests use throwaway servers on loopback. The credential store has a separate test, because it writes to the real one and removes its entry again:

```sh
cargo test -p bakuapi-core --features keychain -- --ignored round_trip
```

## End-to-end tests

`yarn e2e` drives the real interface against the real backend in Chromium. A small bridge, which is only part of development builds, takes the place of the webview.

```sh
npx playwright-core install chromium
yarn build
cargo build -p bakuapi --features devbridge --example devbridge
yarn e2e
```

`BAKUAPI_SHOTS=<folder>` saves screenshots, and `BAKUAPI_BROWSER=<file>` uses another Chromium. The steps depend on each other, so the run stops at the first failure.

System dialogs, the credential store and the system's own webview are not part of these tests. Check them by hand in the packaged app.

## Add a command

1. Write it in `src-tauri/src/commands.rs` and validate its arguments.
2. Add its name to `src-tauri/src/command_list.rs`. A test fails if the two do not match.
3. Call it through `call()` in `src/lib/api.ts`.

## Release

1. Set the version in `package.json` and `Cargo.toml`, and update `CHANGELOG.md`.
2. Push a tag such as `v0.1.0`. The release workflow builds everything and creates a **draft**.
3. Try the installers on each system, then publish the draft.
