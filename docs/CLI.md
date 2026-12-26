# Command line and CI

`bakuapi-cli` sends the requests of a workspace with the same engine as the desktop app.

```sh
bakuapi-cli list ./api                                    # collections, environments and needed secrets
bakuapi-cli run ./api -e Staging --dry-run                # show what would be sent
bakuapi-cli run ./api -e Staging -c "Shop/Checkout"       # one folder
bakuapi-cli run ./api -d users.csv --parallel 5 --rate 20 # one iteration per row
bakuapi-cli mock ./api "Shop mock"                        # serve a mock until Ctrl+C
```

`bakuapi-cli run --help` lists every option.

| Exit code | Meaning |
| --- | --- |
| 0 | Everything passed |
| 1 | A request or a test failed |
| 2 | The run could not start, for example because a file is broken |
| 130 | Cancelled |

A request without tests passes if its status is below 400.

## Secrets

Pass secrets as environment variables. `bakuapi-cli list` prints the name of each one, such as `BAKUAPI_SECRET_TOKEN` for the variable `token`. If a variable already has another name, map it with `--secret-env token=STAGING_TOKEN`. On your own computer, `--keychain` reads the values you entered in the app.

Do not use `--var` for secrets, because other programs can see the arguments. Secrets are masked in output and reports.

## Permissions

The tool never asks questions. It refuses what the app would ask you about:

- `--allow-scripts` runs the scripts of the workspace. `--skip-scripts` leaves them out.
- `--allow-files` permits uploads of files outside the workspace.
- `--insecure-host <host>` accepts an invalid certificate from this host only.

In a workflow that runs for pull requests from strangers, leave these options out and provide no secrets.

## GitHub Actions

There are no published downloads yet, so this example builds the tool and caches it:

```yaml
name: API tests
on: [push]
permissions:
  contents: read
jobs:
  api:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: actions/cache@v4
        id: tool
        with: { path: ~/.cargo/bin/bakuapi-cli, key: "bakuapi-cli-0.1.0-${{ runner.os }}" }
      - if: steps.tool.outputs.cache-hit != 'true'
        run: cargo install --locked --git https://github.com/agbakwucharles/BakuAPI bakuapi-cli
      - run: bakuapi-cli run ./api -e Staging --report-junit report.xml --report-json report.json
        env:
          BAKUAPI_SECRET_TOKEN: ${{ secrets.STAGING_TOKEN }}
      - uses: actions/upload-artifact@v4
        if: always()
        with: { name: api-report, path: report.* }
```

Pin the installation to a commit with `--rev` if you do not want changes to arrive on their own.

To test a service without its dependencies, start a mock server first:

```yaml
      - run: bakuapi-cli mock ./api "Payments" &
```
