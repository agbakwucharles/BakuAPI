# Third-party software

BakuAPI is MIT licensed. The app is built from the packages below and what they depend on. `Cargo.lock` and `yarn.lock` pin the exact versions.

The full list, with every license text, comes from:

```sh
node scripts/licenses.mjs > THIRD_PARTY_LICENSES.txt
```

The release workflow attaches this file to each release.

## Main dependencies

| Package | Used for | License |
| --- | --- | --- |
| Tauri and its plugins | Desktop shell | MIT or Apache-2.0 |
| Tokio, futures | Async runtime | MIT, or MIT or Apache-2.0 |
| reqwest, rustls | HTTP and TLS | MIT or Apache-2.0, rustls also ISC |
| React, Radix UI, Recharts, Zustand | Interface | MIT |
| Monaco Editor | Code editor | MIT |
| graphql, graphql-language-service | GraphQL completion and checks | MIT |
| Tailwind CSS, tailwind-merge, clsx, class-variance-authority | Styling | MIT, Apache-2.0 |
| Lucide | Icons | ISC |

## Licenses with extra conditions

- **MPL-2.0:** `cssparser`, `cssparser-macros`, `dtoa-short`, `selectors` and `option-ext`, which Tauri uses. BakuAPI does not modify them. Their source is on [crates.io](https://crates.io).
- **MPL-2.0 or Apache-2.0:** DOMPurify, inside Monaco Editor.
- **CDLA-Permissive-2.0:** `webpki-root-certs`, a list of certificate authorities.

No dependency is available only under the GPL, LGPL or AGPL.
