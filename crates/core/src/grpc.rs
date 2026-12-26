//! gRPC with messages described at run time, from .proto files or server reflection. All four call
//! types use the same wire format, so they share one code path.

use crate::{
    error::{Error, ErrorKind, Result},
    http::Transport,
    prepare::Prepared,
    stream::{Command, ItemKind, State, Streamer},
    tls::{self, Observed},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use prost::Message as _;
use prost_reflect::{Cardinality, DescriptorPool, DynamicMessage, Kind, MessageDescriptor, MethodDescriptor, SerializeOptions};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tonic::{
    Request, Status,
    codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder},
    metadata::{Ascii, Binary, MetadataKey, MetadataMap, MetadataValue},
    transport::{Channel, Endpoint},
};

const MAX_MESSAGE: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Service {
    pub name: String,
    pub methods: Vec<Method>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Method {
    pub name: String,
    /// `package.Service/Method`
    pub path: String,
    pub input: String,
    pub output: String,
    pub client_streaming: bool,
    pub server_streaming: bool,
    /// JSON with every field at its default, to start from
    pub template: String,
}

pub fn from_files(files: &[PathBuf], includes: &[PathBuf]) -> Result<DescriptorPool> {
    let mut dirs = includes.to_vec();
    dirs.extend(files.iter().filter_map(|f| f.parent().map(Into::into)));
    dirs.dedup();
    let bad = |e: protox::Error| Error::validation(format!("The .proto files could not be read: {e}"));
    let mut c = protox::Compiler::new(&dirs).map_err(bad)?;
    c.include_imports(true).include_source_info(false);
    c.open_files(files).map_err(bad)?;
    Ok(c.descriptor_pool())
}

pub fn describe(pool: &DescriptorPool) -> Vec<Service> {
    pool.services()
        .map(|s| Service {
            name: s.full_name().into(),
            methods: s
                .methods()
                .map(|m| Method {
                    name: m.name().into(),
                    path: format!("{}/{}", s.full_name(), m.name()),
                    input: m.input().full_name().into(),
                    output: m.output().full_name().into(),
                    client_streaming: m.is_client_streaming(),
                    server_streaming: m.is_server_streaming(),
                    template: serde_json::to_string_pretty(&template(&m.input(), &mut vec![])).unwrap_or_default(),
                })
                .collect(),
        })
        .collect()
}

fn template(m: &MessageDescriptor, stack: &mut Vec<String>) -> Value {
    match m.full_name() {
        "google.protobuf.Timestamp" => return json!("2025-01-01T00:00:00Z"),
        "google.protobuf.Duration" => return json!("1s"),
        "google.protobuf.Struct" | "google.protobuf.Empty" => return json!({}),
        "google.protobuf.ListValue" => return json!([]),
        "google.protobuf.Any" => return json!({ "@type": "" }),
        "google.protobuf.FieldMask" => return json!(""),
        n if n.starts_with("google.protobuf.") => return Value::Null,
        _ => {}
    }
    if stack.iter().any(|s| s == m.full_name()) || stack.len() > 6 {
        return json!({});
    }
    stack.push(m.full_name().into());
    let mut out = Map::new();
    let mut unions = HashSet::new();
    for f in m.fields() {
        // Only one field of a oneof may be set.
        if let Some(o) = f.containing_oneof()
            && !o.is_synthetic()
            && !unions.insert(o.name().to_string())
        {
            continue;
        }
        let v = if f.is_map() {
            json!({})
        } else {
            let v = match f.kind() {
                Kind::Message(m) => template(&m, stack),
                Kind::Enum(e) => json!(e.default_value().name()),
                Kind::String => json!(""),
                Kind::Bytes => json!(""),
                Kind::Bool => json!(false),
                Kind::Int64 | Kind::Uint64 | Kind::Sint64 | Kind::Fixed64 | Kind::Sfixed64 => json!("0"),
                _ => json!(0),
            };
            if f.cardinality() == Cardinality::Repeated { json!([v]) } else { v }
        };
        out.insert(f.json_name().into(), v);
    }
    stack.pop();
    Value::Object(out)
}

pub fn method(pool: &DescriptorPool, path: &str) -> Result<MethodDescriptor> {
    let (service, name) = path.trim().trim_start_matches('/').split_once('/').ok_or_else(|| Error::validation("Choose a gRPC method"))?;
    pool.get_service_by_name(service)
        .and_then(|s| s.methods().find(|m| m.name() == name))
        .ok_or_else(|| Error::not_found(format!("The service description has no method {path}")))
}

pub fn encode(m: &MessageDescriptor, text: &str) -> Result<DynamicMessage> {
    let text = if text.trim().is_empty() { "{}" } else { text };
    let mut d = serde_json::Deserializer::from_str(text);
    let msg = DynamicMessage::deserialize(m.clone(), &mut d)
        .map_err(|e| Error::validation(format!("The message does not fit {}: {e}", m.full_name())))?;
    d.end().map_err(|e| Error::validation(format!("The message is not valid JSON: {e}")))?;
    Ok(msg)
}
fn to_json(m: &DynamicMessage) -> String {
    let o = SerializeOptions::new().skip_default_fields(false).stringify_64_bit_integers(true);
    let mut out = vec![];
    match m.serialize_with_options(&mut serde_json::Serializer::new(&mut out), &o) {
        Ok(()) => String::from_utf8_lossy(&out).into_owned(),
        Err(e) => json!({ "undecodable": e.to_string() }).to_string(),
    }
}

#[derive(Clone)]
struct Dynamic(MessageDescriptor);
impl Codec for Dynamic {
    type Encode = DynamicMessage;
    type Decode = DynamicMessage;
    type Encoder = Self;
    type Decoder = Self;
    fn encoder(&mut self) -> Self {
        self.clone()
    }
    fn decoder(&mut self) -> Self {
        self.clone()
    }
}
impl Encoder for Dynamic {
    type Item = DynamicMessage;
    type Error = Status;
    fn encode(&mut self, m: DynamicMessage, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        m.encode(dst).map_err(|e| Status::internal(e.to_string()))
    }
}
impl Decoder for Dynamic {
    type Item = DynamicMessage;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<DynamicMessage>, Status> {
        DynamicMessage::decode(self.0.clone(), src)
            .map(Some)
            .map_err(|e| Status::internal(format!("The answer does not fit {}: {e}", self.0.full_name())))
    }
}

pub async fn channel(p: &Prepared, t: &Transport) -> Result<Channel> {
    if p.digest.is_some() {
        return Err(Error::unsupported("Digest authentication is not available for gRPC"));
    }
    let secure = matches!(p.url.scheme(), "https" | "grpcs");
    let host = p.url.host_str().unwrap_or("");
    let port = p.url.port().unwrap_or(if secure { 443 } else { 80 });
    let uri = format!("{}://{host}:{port}", if secure { "https" } else { "http" });
    let limit = Duration::from_millis(t.connect_timeout_ms);
    let endpoint = Endpoint::from_shared(uri)
        .map_err(|e| Error::validation(format!("The address is not valid: {e}")))?
        .connect_timeout(limit)
        .user_agent(format!("BakuAPI/{}", crate::VERSION))
        .map_err(|e| Error::internal(e.to_string()))?;
    let mut settings = t.tls.clone();
    if p.identity.is_some() {
        settings.identity = p.identity.clone();
    }
    let seen = Arc::new(Observed::default());
    let connector = hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(tls::config(&settings, &[], seen.clone())?)
        .https_or_http()
        .enable_http2()
        .build();
    match tokio::time::timeout(limit, endpoint.connect_with_connector(connector)).await {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(e)) => {
            if let Some(why) = seen.refusal() {
                return Err(Error::new(ErrorKind::Tls, format!("The connection to {host} is not secure: {why}")));
            }
            let mut cause: &dyn std::error::Error = &e;
            while let Some(s) = cause.source() {
                cause = s;
            }
            Err(Error::new(ErrorKind::Connect, format!("{host}:{port} could not be reached: {cause}")))
        }
        Err(_) => Err(Error::new(ErrorKind::Timeout, format!("{host}:{port} did not accept a connection in time"))),
    }
}

pub fn metadata(p: &Prepared) -> Result<MetadataMap> {
    let mut m = MetadataMap::new();
    for (n, v) in &p.headers {
        let n = n.to_ascii_lowercase();
        // These describe HTTP bodies, which gRPC manages itself.
        if ["accept", "accept-encoding", "content-type", "user-agent", "te", "host"].contains(&n.as_str()) {
            continue;
        }
        let bad = || Error::validation(format!("The metadata {n} is not valid"));
        if n.ends_with("-bin") {
            let raw = BASE64_STANDARD
                .decode(v.trim())
                .map_err(|_| Error::validation(format!("The metadata {n} must be Base64, because its name ends with -bin")))?;
            m.append_bin(MetadataKey::<Binary>::from_bytes(n.as_bytes()).map_err(|_| bad())?, MetadataValue::from_bytes(&raw));
        } else {
            m.append(MetadataKey::<Ascii>::from_bytes(n.as_bytes()).map_err(|_| bad())?, v.parse().map_err(|_| bad())?);
        }
    }
    Ok(m)
}

fn status_text(s: &Status) -> String {
    format!("{:?} ({}){}", s.code(), s.code() as i32, if s.message().is_empty() { String::new() } else { format!(": {}", s.message()) })
}

macro_rules! reflection {
    ($name:ident, $version:ident) => {
        mod $name {
            use super::*;
            use tonic_reflection::pb::$version::{
                ServerReflectionRequest, server_reflection_client::ServerReflectionClient,
                server_reflection_request::MessageRequest as Ask, server_reflection_response::MessageResponse as Answer,
            };

            /// Asks one question per call. Servers may close a longer stream at any time.
            async fn ask(c: &mut ServerReflectionClient<Channel>, md: &MetadataMap, q: Ask) -> Result<Answer, Status> {
                let r = ServerReflectionRequest { host: String::new(), message_request: Some(q) };
                let mut r = Request::new(futures::stream::iter([r]));
                *r.metadata_mut() = md.clone();
                let mut s = c.server_reflection_info(r).await?.into_inner();
                match s.message().await?.and_then(|m| m.message_response) {
                    Some(Answer::ErrorResponse(e)) => Err(Status::new(e.error_code.into(), e.error_message)),
                    Some(a) => Ok(a),
                    None => Err(Status::internal("The server sent no answer")),
                }
            }

            pub async fn pool(ch: Channel, md: &MetadataMap) -> Result<DescriptorPool, Status> {
                let mut c = ServerReflectionClient::new(ch).max_decoding_message_size(MAX_MESSAGE);
                let Answer::ListServicesResponse(list) = ask(&mut c, md, Ask::ListServices(String::new())).await? else {
                    return Err(Status::internal("The server did not list its services"));
                };
                let mut files: HashMap<String, prost_reflect::prost_types::FileDescriptorProto> = HashMap::new();
                let mut queue: VecDeque<Ask> = list.service.into_iter().map(|s| Ask::FileContainingSymbol(s.name)).collect();
                let mut asked = HashSet::new();
                while let Some(q) = queue.pop_front() {
                    if files.len() > 5000 {
                        return Err(Status::internal("The server describes too many files"));
                    }
                    let Answer::FileDescriptorResponse(r) = ask(&mut c, md, q).await? else { continue };
                    for bytes in r.file_descriptor_proto {
                        let f = prost_reflect::prost_types::FileDescriptorProto::decode(&*bytes)
                            .map_err(|e| Status::internal(e.to_string()))?;
                        for d in &f.dependency {
                            if !files.contains_key(d) && asked.insert(d.clone()) {
                                queue.push_back(Ask::FileByFilename(d.clone()));
                            }
                        }
                        asked.insert(f.name().to_string());
                        files.insert(f.name().to_string(), f);
                    }
                }
                let mut pool = DescriptorPool::new();
                pool.add_file_descriptor_protos(files.into_values()).map_err(|e| Status::internal(e.to_string()))?;
                Ok(pool)
            }
        }
    };
}
reflection!(reflect_v1, v1);
reflection!(reflect_v1alpha, v1alpha);

/// Reads the service description from the server, with the current or the older reflection protocol.
pub async fn reflect(p: &Prepared, t: &Transport) -> Result<DescriptorPool> {
    let (ch, md) = (channel(p, t).await?, metadata(p)?);
    let limit = Duration::from_millis(t.timeout_ms.max(1000));
    let run = async {
        match reflect_v1::pool(ch.clone(), &md).await {
            Err(s) if s.code() == tonic::Code::Unimplemented => reflect_v1alpha::pool(ch, &md).await,
            r => r,
        }
    };
    match tokio::time::timeout(limit, run).await {
        Ok(Ok(p)) => Ok(p),
        Ok(Err(s)) if s.code() == tonic::Code::Unimplemented => {
            Err(Error::unsupported("This server does not offer reflection").hint("Add the service's .proto files instead."))
        }
        Ok(Err(s)) => Err(Error::protocol(format!("Reflection failed: {}", status_text(&s)))),
        Err(_) => Err(Error::new(ErrorKind::Timeout, "The server did not describe its services in time")),
    }
}

/// Makes one call. The first message is sent at once, unless it is `None`. For client streams, more
/// messages come through `commands`, and `Finish` ends them.
pub async fn call(
    p: Prepared,
    t: Transport,
    m: MethodDescriptor,
    first: Option<String>,
    out: Streamer,
    mut commands: mpsc::Receiver<Command>,
    cancel: CancellationToken,
) {
    let result = tokio::select! {
        r = exchange(&p, &t, m, first, &out, &mut commands) => r,
        _ = cancel.cancelled() => Ok((State::Closed, "Cancelled".into())),
    };
    match result {
        Ok((s, d)) => out.state(s, &d).await,
        Err(e) => out.state(State::Failed, &e.message).await,
    }
}

async fn exchange(
    p: &Prepared,
    t: &Transport,
    m: MethodDescriptor,
    first: Option<String>,
    out: &Streamer,
    commands: &mut mpsc::Receiver<Command>,
) -> Result<(State, String)> {
    let (tx, rx) = mpsc::channel::<DynamicMessage>(16);
    let mut tx = Some(tx);
    let first = first.map(|f| encode(&m.input(), &f)).transpose()?;
    out.state(State::Connecting, "Connecting").await;
    for w in &p.warnings {
        out.note(w).await;
    }
    let mut c =
        tonic::client::Grpc::new(channel(p, t).await?).max_decoding_message_size(MAX_MESSAGE).max_encoding_message_size(MAX_MESSAGE);
    c.ready().await.map_err(|e| Error::new(ErrorKind::Connect, e.to_string()))?;
    let path = format!("/{}/{}", m.parent_service().full_name(), m.name());
    let mut r = Request::new(futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|m| (m, rx)) }));
    *r.metadata_mut() = metadata(p)?;
    if let Some(ms) = p.options.timeout_ms.filter(|m| *m > 0) {
        r.set_timeout(Duration::from_millis(ms));
    }
    if let Some(f) = first {
        out.outgoing(ItemKind::Json, to_json(&f).as_bytes()).await;
        if let Some(tx) = &tx {
            let _ = tx.send(f).await;
        }
    }
    if !m.is_client_streaming() {
        tx = None;
    }
    let started = std::time::Instant::now();
    let done = |s: &Status| {
        let ms = started.elapsed().as_millis();
        if s.code() == tonic::Code::Ok {
            (State::Closed, format!("OK (0) in {ms} ms"))
        } else {
            (State::Failed, format!("{} in {ms} ms", status_text(s)))
        }
    };
    let path = path.parse().map_err(|_| Error::validation("The method name is not valid"))?;
    // Some servers send their headers only with the first answer, so messages must flow while this waits.
    let codec = Dynamic(m.output());
    let answer = c.streaming(r, path, codec);
    tokio::pin!(answer);
    out.state(State::Open, if m.is_client_streaming() { "Open for messages" } else { "Waiting for the answer" }).await;
    let input = m.input();
    let mut stream = loop {
        tokio::select! {
            a = &mut answer => match a {
                Ok(r) => {
                    describe_metadata(out, "Headers", r.metadata()).await;
                    break r.into_inner();
                }
                Err(s) => {
                    describe_metadata(out, "Trailers", s.metadata()).await;
                    return Ok(done(&s));
                }
            },
            cmd = commands.recv() => if !send(cmd, &input, &mut tx, out).await { return Ok((State::Closed, "Cancelled".into())) },
        }
    };
    loop {
        tokio::select! {
            r = stream.message() => match r {
                Ok(Some(m)) => out.incoming(ItemKind::Json, None, None, to_json(&m).as_bytes()).await,
                Ok(None) => {
                    if let Ok(Some(t)) = stream.trailers().await {
                        describe_metadata(out, "Trailers", &t).await;
                    }
                    return Ok(done(&Status::ok("")));
                }
                Err(s) => {
                    describe_metadata(out, "Trailers", s.metadata()).await;
                    return Ok(done(&s));
                }
            },
            cmd = commands.recv() => if !send(cmd, &input, &mut tx, out).await { return Ok((State::Closed, "Cancelled".into())) },
        }
    }
}

/// Returns false when the call should end.
async fn send(c: Option<Command>, input: &MessageDescriptor, tx: &mut Option<mpsc::Sender<DynamicMessage>>, out: &Streamer) -> bool {
    match c {
        None | Some(Command::Close) => return false,
        Some(Command::Finish) => {
            if tx.take().is_some() {
                out.note("Finished sending").await;
            }
        }
        Some(Command::Binary(_)) => out.error("gRPC messages are written as JSON").await,
        Some(Command::Text(t)) => match (&tx, encode(input, &t)) {
            (None, _) => out.error("This call does not accept more messages").await,
            (_, Err(e)) => out.error(&e.message).await,
            (Some(tx), Ok(m)) => {
                let text = to_json(&m);
                if tx.send(m).await.is_ok() {
                    out.outgoing(ItemKind::Json, text.as_bytes()).await;
                } else {
                    out.error("The server has stopped reading messages").await;
                }
            }
        },
    }
    true
}

async fn describe_metadata(out: &Streamer, label: &str, m: &MetadataMap) {
    let lines: Vec<String> = m
        .clone()
        .into_headers()
        .iter()
        .filter(|(n, _)| *n != "grpc-status" && *n != "grpc-message")
        .map(|(n, v)| format!("{n}: {}", crate::redact::header(n.as_str(), &String::from_utf8_lossy(v.as_bytes()), &[])))
        .collect();
    if !lines.is_empty() {
        out.note(&format!("{label}\n{}", lines.join("\n"))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROTO: &str = r#"syntax = "proto3"; package t; import "google/protobuf/timestamp.proto";
        enum Color { RED = 0; BLUE = 1; }
        message Node { string name = 1; repeated Node children = 2; int64 big = 3; map<string, int32> tags = 4; google.protobuf.Timestamp at = 5; Color color = 6; oneof pick { string a = 7; bytes b = 8; } }
        service S { rpc Unary(Node) returns (Node); rpc Watch(Node) returns (stream Node); }"#;

    #[test]
    fn describes_proto_files() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("t.proto");
        std::fs::write(&f, PROTO).unwrap();
        let pool = from_files(&[f], &[]).unwrap();
        let s = describe(&pool);
        assert_eq!(
            s[0].methods.iter().map(|m| (m.path.as_str(), m.server_streaming)).collect::<Vec<_>>(),
            [("t.S/Unary", false), ("t.S/Watch", true)]
        );
        let m = method(&pool, "t.S/Unary").unwrap();
        let msg = encode(&m.input(), &s[0].methods[0].template).expect("the template is a valid message");
        assert_eq!(serde_json::from_str::<Value>(&to_json(&msg)).unwrap()["color"], "RED");
        assert!(encode(&m.input(), r#"{"nope": 1}"#).unwrap_err().message.contains("t.Node"));
        assert!(encode(&m.input(), "{} x").is_err());
        assert!(method(&pool, "t.S/Nope").is_err());
        std::fs::write(d.path().join("bad.proto"), "message {").unwrap();
        assert!(from_files(&[d.path().join("bad.proto")], &[]).is_err());
    }
}
