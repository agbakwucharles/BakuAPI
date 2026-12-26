// Mirrors of the Rust types. Files leave out defaults, so `model.ts` fills them in.
export interface AppError {
  kind: string;
  message: string;
  hint?: string | null;
}
export interface Pair {
  name: string;
  value: string;
  enabled: boolean;
  description: string;
}
export type SecretField = string | { stored: true };
export interface Variable {
  name: string;
  value: string;
  secret: boolean;
  enabled: boolean;
  description: string;
}
export interface Part {
  name: string;
  value: string;
  file: string;
  content_type: string;
  enabled: boolean;
}
export type Body =
  | { type: "none" }
  | { type: "json" | "xml" | "text" | "html"; text: string }
  | { type: "raw"; text: string; content_type: string }
  | { type: "graphql"; query: string; variables: string; operation: string }
  | { type: "form"; fields: Pair[] }
  | { type: "multipart"; parts: Part[] }
  | { type: "binary"; path: string; content_type: string };
export interface OAuth2 {
  type: "oauth2";
  grant: "authorization_code" | "client_credentials";
  auth_url: string;
  token_url: string;
  client_id: string;
  client_secret: SecretField;
  scope: string;
  audience: string;
  redirect_port: number;
  client_auth: "basic" | "body";
}
export type Auth =
  | { type: "inherit" }
  | { type: "none" }
  | { type: "basic" | "digest"; username: string; password: SecretField }
  | { type: "bearer"; token: SecretField; prefix: string }
  | { type: "api_key"; name: string; value: SecretField; location: "header" | "query" }
  | OAuth2
  | { type: "mtls"; certificate: string; private_key: SecretField };
export interface Scripts {
  before: string;
  after: string;
}
export type Subject = "status" | "time" | "size" | "header" | "body" | "json" | "schema";
export type Op = "equals" | "not_equals" | "contains" | "not_contains" | "matches" | "less_than" | "greater_than" | "one_of" | "exists" | "not_exists" | "is_type" | "has_length";
export interface Assertion {
  subject: Subject;
  path: string;
  op: Op;
  expected: string;
  enabled: boolean;
}
export interface RequestOptions {
  timeout_ms: number | null;
  follow_redirects: boolean | null;
  max_redirects: number | null;
  http_version: "auto" | "http1" | "http2";
  no_cookies: boolean;
  no_default_headers: boolean;
}
export type RequestKind = "http" | "graphql" | "websocket" | "sse" | "grpc";
export interface StreamOptions {
  subprotocols: string[];
  reconnect: boolean;
  max_reconnects: number | null;
  last_event_id: string;
  messages: { name: string; text: string }[];
  legacy_graphql: boolean;
  subscription_url: string;
}
export interface Grpc {
  protos: string[];
  includes: string[];
  method: string;
  message: string;
}
export interface Example {
  name: string;
  status: number;
  headers: Pair[];
  body: string;
}
export interface Request {
  id: string;
  name: string;
  description: string;
  order: number;
  kind: RequestKind;
  method: string;
  url: string;
  params: Pair[];
  path_params: Pair[];
  headers: Pair[];
  body: Body;
  auth: Auth;
  variables: Variable[];
  scripts: Scripts;
  tests: Assertion[];
  options: RequestOptions;
  stream: StreamOptions;
  grpc: Grpc;
  examples: Example[];
}
export interface Folder {
  id: string;
  name: string;
  description: string;
  order: number;
  headers: Pair[];
  auth: Auth;
  variables: Variable[];
  scripts: Scripts;
  tests: Assertion[];
}
export type Item = ({ node: "folder" } & Folder) | ({ node: "request" } & Request);
export interface Node {
  item: Item;
  parent: string | null;
  revision: string;
}
export type EnvironmentKind = "local" | "testing" | "staging" | "production" | "custom";
export interface Environment {
  id: string;
  name: string;
  kind: EnvironmentKind;
  variables: Variable[];
}
export interface Manifest {
  format: string;
  id: string;
  name: string;
  description: string;
  variables: Variable[];
  options: RequestOptions;
}
export interface Condition {
  part: "path" | "query" | "header" | "body" | "json";
  name: string;
  op: Op;
  value: string;
}
export interface MockResponse {
  when: Condition[];
  status: number;
  headers: Pair[];
  body: string;
  delay_ms: number;
}
export interface Route {
  method: string;
  path: string;
  disabled: boolean;
  responses: MockResponse[];
}
export interface Mock {
  id: string;
  name: string;
  port: number;
  lan: boolean;
  cors: boolean;
  routes: Route[];
}
export interface Doc<T> {
  item: T;
  revision: string;
}
export interface Workspace {
  id: string;
  path: string;
  manifest: Doc<Manifest>;
  nodes: Node[];
  environments: Doc<Environment>[];
  mocks: Doc<Mock>[];
  specs: string[];
  problems: { file: string; message: string }[];
  favorites: string[];
}
export interface Changed {
  id: string;
  workspace: Workspace;
}
export interface Known {
  id: string;
  path: string;
  name: string;
}
export type Proxy = { mode: "system" | "off" } | { mode: "custom"; url: string; username: string; bypass: string };
export interface Settings {
  theme: "dark" | "light" | "system";
  font_size: number;
  word_wrap: boolean;
  timeout_ms: number;
  connect_timeout_ms: number;
  follow_redirects: boolean;
  max_redirects: number;
  memory_limit_mb: number;
  body_limit_mb: number;
  proxy: Proxy;
  insecure_hosts: string[];
  authorities: { name: string; pem: string }[];
  history_limit: number;
  confirm_production: boolean;
  shortcuts: Record<string, string>;
}
export interface Info {
  version: string;
  os: string;
  data_dir: string;
  settings: Settings;
  layout: unknown;
  workspaces: Known[];
  dynamic: [string, string][];
  languages: { id: string; label: string }[];
}
export interface Draft {
  workspace: string;
  request: Request;
  parent: string | null;
  environment: string | null;
  skip_scripts?: boolean;
}
export interface Used {
  name: string;
  source: string;
  value: string | null;
  secret: boolean;
  error: string | null;
}
export interface Preview {
  method: string;
  url: string;
  headers: [string, string][];
  body: string;
  used: Used[];
  error: string | null;
  auth: string;
}
export interface Cookie {
  name: string;
  value: string;
  domain: string;
  path: string;
  expires: string | null;
  secure: boolean;
  http_only: boolean;
}
export interface Timing {
  dns: number | null;
  connect: number | null;
  tls: number | null;
  first_byte: number | null;
  download: number | null;
  total: number;
  connections: number;
  notes: Record<string, string>;
}
export interface Certificate {
  subject: string;
  issuer: string;
  not_before: string;
  not_after: string;
  names: string[];
}
export interface ResponseInfo {
  url: string;
  status: number;
  status_text: string;
  version: string;
  headers: [string, string][];
  cookies: Cookie[];
  hops: { status: number; method: string; url: string; location: string }[];
  timing: Timing;
  transferred: number;
  size: number;
  header_size: number;
  kind: "empty" | "json" | "xml" | "html" | "text" | "image" | "binary";
  content_type: string;
  incomplete: string | null;
  remote: string | null;
  tls: { certificate: Certificate | null; exception: string | null } | null;
  sent: { method: string; url: string; headers: [string, string][]; body: string };
  warnings: string[];
}
export interface TestResult {
  name: string;
  source: string;
  passed: boolean;
  message: string;
}
export interface Sent {
  id: string;
  response: ResponseInfo;
  tests: TestResult[];
  logs: string[];
  script_error: string | null;
  used: Used[];
}
export type StreamState = "connecting" | "open" | "reconnecting" | "closed" | "failed";
export interface StreamItem {
  seq: number;
  at: string;
  direction: "in" | "out" | "info" | "error";
  kind: "text" | "json" | "binary" | "event" | "note";
  name?: string;
  id?: string;
  data: string;
  size: number;
  truncated: boolean;
}
export type StreamEvent = ({ type: "item" } & StreamItem) | { type: "state"; state: StreamState; detail: string };
export interface GrpcMethod {
  name: string;
  path: string;
  input: string;
  output: string;
  client_streaming: boolean;
  server_streaming: boolean;
  template: string;
}
export interface GrpcService {
  name: string;
  methods: GrpcMethod[];
}
export interface TokenStatus {
  present: boolean;
  expires_at: number | null;
  refreshable: boolean;
  scope: string | null;
}
export interface HistoryEntry {
  id: number;
  at: string;
  item: string | null;
  name: string;
  method: string;
  url: string;
  status: number | null;
  ms: number | null;
  size: number | null;
  error: string | null;
  environment: string | null;
}
export interface Plan {
  requests: string[];
  iterations: number;
  data: Record<string, string>[];
  parallel: number;
  delay_ms: number;
  per_second: number;
  stop_on_failure: boolean;
  skip_scripts: boolean;
}
export interface RunResult {
  index: number;
  iteration: number;
  id: string;
  name: string;
  method: string;
  url: string;
  status: number | null;
  ms: number;
  size: number;
  passed: boolean;
  error: string | null;
  tests: TestResult[];
  logs: string[];
}
export interface Report {
  name: string;
  environment: string | null;
  started: string;
  duration_ms: number;
  planned: number;
  passed: number;
  failed: number;
  tests_passed: number;
  tests_failed: number;
  stopped: string | null;
  results: RunResult[];
}
export interface RunSummary {
  id: number;
  at: string;
  name: string;
  environment: string | null;
  passed: number;
  failed: number;
  tests_failed: number;
  duration_ms: number;
  stopped: string | null;
}
export interface Target {
  id: string;
  label: string;
  method: string;
  url: string;
  runnable: boolean;
  problem: string | null;
}
export interface MockEntry {
  at: string;
  method: string;
  path: string;
  status: number;
  route: string | null;
  ms: number;
  body: string;
}
export interface ImportNote {
  level: "changed" | "unsupported";
  item: string;
  message: string;
}
export interface Found {
  id: string;
  format: string;
  collections: string[];
  requests: number;
  scripts: number;
  environments: string[];
  mocks: number;
  variables: number;
  has_spec: boolean;
  notes: ImportNote[];
}
export interface Media {
  content_type: string;
  schema: unknown;
  example: unknown;
}
export interface Operation {
  method: string;
  path: string;
  id: string;
  summary: string;
  description: string;
  deprecated: boolean;
  tag: string;
  parameters: { name: string; place: string; required: boolean; kind: string; description: string; example: unknown }[];
  body: Media[];
  responses: { status: string; description: string; content: Media[] }[];
  security: string[];
}
export interface Overview {
  title: string;
  version: string;
  description: string;
  format: string;
  servers: string[];
  security: [string, string][];
  operations: Operation[];
  schemas: Record<string, unknown>;
  issues: { error: boolean; at: string; message: string }[];
  observed: boolean;
}
export interface Monitor {
  id: string;
  workspace: string;
  item: string;
  environment: string | null;
  seconds: number;
  enabled: boolean;
}
export interface Check {
  at: number;
  ok: boolean;
  status: number | null;
  ms: number | null;
  error: string | null;
}
