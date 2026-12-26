# Workspace files

A workspace is a folder. Its files are the only source of truth: BakuAPI reads them when you open the workspace and when its window gets the focus again, and does not keep a copy. The app's database only holds what belongs to one computer, such as history, open tabs and script approvals.

```text
bakuapi.yaml                                      name, variables and defaults
environments/<name>.yaml
mocks/<name>.yaml
specs/<name>.yaml or .json                        OpenAPI documents, as they were imported
collections/<collection>/folder.yaml
collections/<collection>/<folder>/folder.yaml
collections/<collection>/<folder>/<request>.request.yaml
```

- A folder inside another folder inherits its authentication, headers, variables, scripts and tests, and so does a request. A collection is a folder at the top.
- File names follow the item names, but only the `id` and `name` inside the file count. You may rename and move files.
- `order` sorts items. Fields at their default value are left out.
- A file with a misspelled or unknown field is not loaded, and BakuAPI says which field it is. Otherwise the next save would drop it.
- Other files in the folder are left alone.

## Example

[examples/demo](../examples/demo) is a small workspace with every kind of file. A request looks like this:

```yaml
id: demo-create
name: Create a pet
order: 1
kind: http                # http, graphql, websocket, sse or grpc
method: POST
url: '{{base}}/pets'
headers:
- name: x-request-id
  value: '{{$uuid}}'
body:
  type: json              # none, json, xml, text, html, raw, graphql, form, multipart or binary
  text: '{"name": "Mia"}'
auth:
  type: bearer            # inherit (default), none, basic, bearer, api_key, digest, oauth2 or mtls
  token: '{{token}}'
tests:
- subject: status         # status, time, size, header, body, json or schema
  op: equals
  expected: '201'
```

## Variables

Write `{{name}}` in any field. If a name exists more than once, the first of these wins: a value set by a script, the row of a data file, the request, its folders from the inside out, the environment, the collection, the workspace, and the global variables of this computer. `\{{name}}` sends the braces themselves.

Built-in values start with a dollar sign: `$uuid`, `$timestamp`, `$timestampMs`, `$isoTimestamp`, `$date`, `$randomInt`, `$randomHex`, `$randomString`, `$randomEmail` and `$randomBoolean`.

## Credentials

A secret variable is listed without its value:

```yaml
- name: token
  secret: true
```

A credential typed into the authentication settings becomes `stored: true` in the file. In both cases the value is in the credential store of the computer where it was entered. BakuAPI warns you when a header or parameter that looks like a credential would be saved as readable text.

## Compatibility

`format: bakuapi/1` in `bakuapi.yaml` is the version of the format. BakuAPI refuses to open a workspace with a version it does not know, instead of guessing.
