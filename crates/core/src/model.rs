//! The documents that make up a workspace. The same types are written to YAML files and sent to the
//! user interface. Fields at their default value are left out, which keeps files and diffs short.

use serde::{Deserialize, Serialize};

fn yes() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// A name and value that can be switched off: header, query parameter, form field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}
impl Pair {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into(), enabled: true, description: String::new() }
    }
}

/// A sensitive field. Files hold either a `{{variable}}` reference or a marker that this computer's
/// credential store has the value. A literal only exists in memory, between typing and saving.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SecretField {
    Stored { stored: bool },
    Text(String),
}
impl Default for SecretField {
    fn default() -> Self {
        Self::Text(String::new())
    }
}
impl SecretField {
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(s.into())
    }
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Text(t) if t.is_empty())
    }
    /// Text that would put a credential into a file.
    pub fn literal(&self) -> Option<&str> {
        match self {
            Self::Text(t) if !t.is_empty() && !crate::vars::is_reference(t) => Some(t),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    /// Always empty in files when `secret` is set.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub secret: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}
impl Variable {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into(), secret: false, enabled: true, description: String::new() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Body {
    #[default]
    None,
    Json {
        text: String,
    },
    Xml {
        text: String,
    },
    Text {
        text: String,
    },
    Html {
        text: String,
    },
    Raw {
        text: String,
        #[serde(default)]
        content_type: String,
    },
    Graphql {
        query: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        variables: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        operation: String,
    },
    Form {
        fields: Vec<Pair>,
    },
    Multipart {
        parts: Vec<Part>,
    },
    Binary {
        path: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        content_type: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// Path of a file to upload. When set, `value` is ignored.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_type: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Auth {
    #[default]
    Inherit,
    None,
    Basic {
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: SecretField,
    },
    Bearer {
        #[serde(default)]
        token: SecretField,
        #[serde(default = "bearer", skip_serializing_if = "is_bearer")]
        prefix: String,
    },
    ApiKey {
        #[serde(default)]
        name: String,
        #[serde(default)]
        value: SecretField,
        #[serde(default)]
        location: KeyLocation,
    },
    Digest {
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: SecretField,
    },
    Oauth2(OAuth2),
    Mtls {
        /// PEM text of the certificate chain. It is public, so it may be in a file.
        #[serde(default)]
        certificate: String,
        #[serde(default)]
        private_key: SecretField,
    },
}
fn bearer() -> String {
    "Bearer".into()
}
fn is_bearer(s: &str) -> bool {
    s == "Bearer"
}

impl Auth {
    /// The sensitive fields and their stable names in the credential store.
    pub fn secrets_mut(&mut self) -> Vec<(&'static str, &mut SecretField)> {
        match self {
            Auth::Basic { password, .. } | Auth::Digest { password, .. } => vec![("password", password)],
            Auth::Bearer { token, .. } => vec![("token", token)],
            Auth::ApiKey { value, .. } => vec![("api_key", value)],
            Auth::Oauth2(o) => vec![("client_secret", &mut o.client_secret)],
            Auth::Mtls { private_key, .. } => vec![("private_key", private_key)],
            Auth::Inherit | Auth::None => vec![],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyLocation {
    #[default]
    Header,
    Query,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuth2 {
    pub grant: Grant,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub auth_url: String,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: SecretField,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub scope: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub audience: String,
    /// Port of the loopback redirect address. 0 picks a free one.
    #[serde(skip_serializing_if = "is_default")]
    pub redirect_port: u16,
    #[serde(skip_serializing_if = "is_default")]
    pub client_auth: ClientAuth,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grant {
    #[default]
    AuthorizationCode,
    ClientCredentials,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientAuth {
    #[default]
    Basic,
    Body,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scripts {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub after: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    Status,
    Time,
    Size,
    Header,
    Body,
    Json,
    Schema,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    #[default]
    Equals,
    NotEquals,
    Contains,
    NotContains,
    Matches,
    LessThan,
    GreaterThan,
    OneOf,
    Exists,
    NotExists,
    IsType,
    HasLength,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assertion {
    pub subject: Subject,
    /// Header name or JSONPath.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default)]
    pub op: Op,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub expected: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpVersion {
    #[default]
    Auto,
    Http1,
    Http2,
}

/// Unset fields fall back to the application's settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_redirects: Option<u32>,
    #[serde(skip_serializing_if = "is_default")]
    pub http_version: HttpVersion,
    /// Do not send or keep cookies for this request.
    #[serde(skip_serializing_if = "is_false")]
    pub no_cookies: bool,
    /// Do not add User-Agent, Accept and Accept-Encoding.
    #[serde(skip_serializing_if = "is_false")]
    pub no_default_headers: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    #[default]
    Http,
    Graphql,
    Websocket,
    Sse,
    Grpc,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamOptions {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subprotocols: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub reconnect: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_reconnects: Option<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_event_id: String,
    /// Message texts kept with the connection profile.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<SavedMessage>,
    /// GraphQL only: use the older `graphql-ws` subprotocol.
    #[serde(skip_serializing_if = "is_false")]
    pub legacy_graphql: bool,
    /// GraphQL only: subscription address, when it differs from the request URL.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subscription_url: String,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedMessage {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grpc {
    /// Paths of .proto files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub protos: Vec<String>,
    /// Folders that imports are looked up in.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub includes: Vec<String>,
    /// `package.Service/Method`
    pub method: String,
    pub message: String,
}

/// A saved response. Mock servers and documentation are built from these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Example {
    pub name: String,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Pair>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub order: f64,
    pub kind: RequestKind,
    pub method: String,
    pub url: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Pair>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path_params: Vec<Pair>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Pair>,
    #[serde(skip_serializing_if = "is_default")]
    pub body: Body,
    #[serde(skip_serializing_if = "is_default")]
    pub auth: Auth,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(skip_serializing_if = "is_default")]
    pub scripts: Scripts,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<Assertion>,
    #[serde(skip_serializing_if = "is_default")]
    pub options: RequestOptions,
    #[serde(skip_serializing_if = "is_default")]
    pub stream: StreamOptions,
    #[serde(skip_serializing_if = "is_default")]
    pub grpc: Grpc,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<Example>,
}
impl Request {
    pub fn http(name: &str, method: &str, url: &str) -> Self {
        Self { name: name.into(), method: method.into(), url: url.into(), ..Default::default() }
    }
}

/// A collection is a folder at the top level. Both pass their settings on to what they contain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub order: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Pair>,
    #[serde(skip_serializing_if = "is_default")]
    pub auth: Auth,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(skip_serializing_if = "is_default")]
    pub scripts: Scripts,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<Assertion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum Item {
    Folder(Folder),
    Request(Request),
}
impl Item {
    pub fn id(&self) -> &str {
        match self {
            Item::Folder(f) => &f.id,
            Item::Request(r) => &r.id,
        }
    }
    pub fn id_mut(&mut self) -> &mut String {
        match self {
            Item::Folder(f) => &mut f.id,
            Item::Request(r) => &mut r.id,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Item::Folder(f) => &f.name,
            Item::Request(r) => &r.name,
        }
    }
    pub fn name_mut(&mut self) -> &mut String {
        match self {
            Item::Folder(f) => &mut f.name,
            Item::Request(r) => &mut r.name,
        }
    }
    pub fn order(&self) -> f64 {
        match self {
            Item::Folder(f) => f.order,
            Item::Request(r) => r.order,
        }
    }
    pub fn order_mut(&mut self) -> &mut f64 {
        match self {
            Item::Folder(f) => &mut f.order,
            Item::Request(r) => &mut r.order,
        }
    }
    pub fn auth_mut(&mut self) -> &mut Auth {
        match self {
            Item::Folder(f) => &mut f.auth,
            Item::Request(r) => &mut r.auth,
        }
    }
    pub fn variables_mut(&mut self) -> &mut Vec<Variable> {
        match self {
            Item::Folder(f) => &mut f.variables,
            Item::Request(r) => &mut r.variables,
        }
    }
    pub fn headers_mut(&mut self) -> &mut Vec<Pair> {
        match self {
            Item::Folder(f) => &mut f.headers,
            Item::Request(r) => &mut r.headers,
        }
    }
    pub fn scripts(&self) -> &Scripts {
        match self {
            Item::Folder(f) => &f.scripts,
            Item::Request(r) => &r.scripts,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentKind {
    Local,
    Testing,
    Staging,
    Production,
    #[default]
    Custom,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub kind: EnvironmentKind,
    pub variables: Vec<Variable>,
}

pub const FORMAT: &str = "bakuapi/1";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub format: String,
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    /// Defaults for every request of the workspace.
    #[serde(skip_serializing_if = "is_default")]
    pub options: RequestOptions,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mock {
    pub id: String,
    pub name: String,
    pub port: u16,
    /// Listen on every network interface. Starting such a server needs a confirmation on each computer.
    #[serde(skip_serializing_if = "is_false")]
    pub lan: bool,
    /// Answer browsers from any origin.
    #[serde(skip_serializing_if = "is_false")]
    pub cors: bool,
    pub routes: Vec<Route>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Route {
    /// `ANY` matches every method.
    pub method: String,
    /// `/users/:id`, or a trailing `/*` for everything below a path.
    pub path: String,
    #[serde(skip_serializing_if = "is_false")]
    pub disabled: bool,
    /// The first response whose conditions all hold is sent.
    pub responses: Vec<MockResponse>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MockResponse {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
    pub status: u16,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Pair>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(skip_serializing_if = "is_default")]
    pub delay_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Condition {
    pub part: MockPart,
    /// Parameter or header name, or a JSONPath for `json`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub op: Op,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MockPart {
    Path,
    Query,
    Header,
    Body,
    Json,
}
