# Security policy

## Report a vulnerability

Please do not open a public issue. Use **Security → Report a vulnerability** on the GitHub repository, which starts a private conversation with the maintainers. Include the version, the system, the steps, and what an attacker could gain.

We aim to reply within a week. Fixes go into the latest release. Older versions are not patched.

## What BakuAPI protects

A workspace from a stranger, a file to import and the response of a server are all treated as untrusted.

| Area | Approach |
| --- | --- |
| Credentials | Kept in Keychain, Windows Credential Manager or Secret Service. Files only say that a value exists. The interface can replace a stored value but cannot read it. History, logs, exports, reports and generated code are redacted. |
| Scripts | Run in an embedded engine without files, processes, network or timers, for at most 3 seconds and 64 MB. They cannot read secret variables. A script that you did not type runs only after you have allowed that exact text. |
| Files | A request may upload files of its own workspace. Any other file needs your approval on this computer. |
| TLS | Certificates are always checked by the operating system's verifier. An exception applies to one named host, is a local setting, and is shown with each response. |
| OAuth | Authorization code with PKCE and a state value, in the system browser, with a redirect to loopback. |
| Mock servers | Listen on loopback. Listening on the network needs a confirmation on each computer. They send fixed answers and never execute request data. |
| Interface | May only call BakuAPI's own commands. A content security policy blocks remote code. HTML responses are previewed without scripts and without network access. |
| Imports | Parsed with size and depth limits. Nothing is sent or executed. |

## Known limits

- Redaction recognizes stored secrets and names that usually hold credentials. An unusual name with a credential typed directly into a header or body is not recognized. Use a secret variable.
- Response bodies are shown and can be saved as they are. If a server returns a credential, it is in the response, and in any example you save from it.
- History is stored unencrypted in your user folder. It has requests without credentials, but not without other private data.
- An approved script can put any variable that is not secret into the request it belongs to.
- Release files are not signed yet.
