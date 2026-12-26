# Contributing

Bug reports and pull requests are welcome.

## Before you start

- For anything larger than a fix, open an issue first so we can agree on the approach.
- [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) explains setup and tests. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains where code belongs.

## Rules that do not bend

1. **Nothing is simulated.** What the app shows as a response, a time or a result was received or measured. If a value is not available, the app says so.
2. **Nothing is sent without the user.** No telemetry, update checks or other requests that the user did not set up.
3. **Credentials stay in the credential store.** Never in workspace files, SQLite, logs, reports, errors or test fixtures.
4. **Imported content does nothing on its own.** No import sends a request, runs a script or starts a program.
5. **A workspace cannot lower the security of a computer.** Exceptions belong to local settings.
6. **No cryptography of our own.** Use the libraries that are already there.

## Pull requests

Run the [checks](docs/DEVELOPMENT.md#checks) first. CI runs the same ones.

Keep each pull request to one change and add a test for it. Tests must only use loopback. If you changed platform code, say which systems you ran it on.

By contributing you agree that your work is released under the MIT license, and you agree to the [code of conduct](CODE_OF_CONDUCT.md).
