//! A real tonic server whose service is described by a .proto file at run time.
mod common;
use bakuapi_core::{
    grpc,
    model::*,
    stream::{Command, Event, State, Streamer},
};
use common::*;
use futures::StreamExt;
use prost::Message as _;
use prost_reflect::{DescriptorPool, DynamicMessage, Value};
use std::{convert::Infallible, net::SocketAddr, path::Path, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tonic::{Status, Streaming, codec::*, codegen::*, server::Grpc};

const PROTO: &str = r#"syntax = "proto3"; package echo; import "part.proto";
message Msg { string text = 1; int32 n = 2; Part part = 3; }
service Echo {
  rpc Unary(Msg) returns (Msg);
  rpc Server(Msg) returns (stream Msg);
  rpc Client(stream Msg) returns (Msg);
  rpc Both(stream Msg) returns (stream Msg);
}"#;

#[derive(Clone)]
struct Raw(DescriptorPool);
impl Codec for Raw {
    type Encode = DynamicMessage;
    type Decode = DynamicMessage;
    type Encoder = Raw;
    type Decoder = Raw;
    fn encoder(&mut self) -> Raw {
        self.clone()
    }
    fn decoder(&mut self) -> Raw {
        self.clone()
    }
}
impl Encoder for Raw {
    type Item = DynamicMessage;
    type Error = Status;
    fn encode(&mut self, m: DynamicMessage, b: &mut EncodeBuf<'_>) -> Result<(), Status> {
        m.encode(b).map_err(|e| Status::internal(e.to_string()))
    }
}
impl Decoder for Raw {
    type Item = DynamicMessage;
    type Error = Status;
    fn decode(&mut self, b: &mut DecodeBuf<'_>) -> Result<Option<DynamicMessage>, Status> {
        DynamicMessage::decode(self.0.get_message_by_name("echo.Msg").unwrap(), b).map(Some).map_err(|e| Status::internal(e.to_string()))
    }
}

#[derive(Clone)]
struct Echo(DescriptorPool);
impl tonic::server::NamedService for Echo {
    const NAME: &'static str = "echo.Echo";
}
type Out = std::pin::Pin<Box<dyn futures::Stream<Item = Result<DynamicMessage, Status>> + Send>>;
#[derive(Clone)]
struct Handler(DescriptorPool, String);
impl tonic::server::StreamingService<DynamicMessage> for Handler {
    type Response = DynamicMessage;
    type ResponseStream = Out;
    type Future = BoxFuture<tonic::Response<Out>, Status>;
    fn call(&mut self, r: tonic::Request<Streaming<DynamicMessage>>) -> Self::Future {
        let Handler(pool, path) = self.clone();
        Box::pin(async move {
            let who = r.metadata().get("authorization").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
            let mut input = r.into_inner();
            let make = move |t: String, n: i32| {
                let mut m = DynamicMessage::new(pool.get_message_by_name("echo.Msg").unwrap());
                m.set_field_by_name("text", Value::String(t));
                m.set_field_by_name("n", Value::I32(n));
                m
            };
            let text = |m: &DynamicMessage| m.get_field_by_name("text").unwrap().as_str().unwrap().to_string();
            let out: Out = match path.as_str() {
                "/echo.Echo/Unary" => {
                    let m = input.message().await?.unwrap();
                    if text(&m) == "fail" {
                        return Err(Status::invalid_argument("bad text"));
                    }
                    Box::pin(futures::stream::iter([Ok(make(format!("{} {who}", text(&m)), 1))]))
                }
                "/echo.Echo/Server" => {
                    let t = text(&input.message().await?.unwrap());
                    Box::pin(futures::stream::iter((0..3).map(move |i| Ok(make(t.clone(), i))).collect::<Vec<_>>()))
                }
                "/echo.Echo/Client" => {
                    let mut all = vec![];
                    while let Some(m) = input.message().await? {
                        all.push(text(&m));
                    }
                    Box::pin(futures::stream::iter([Ok(make(all.join("+"), all.len() as i32))]))
                }
                _ => Box::pin(input.map(move |m| m.map(|m| make(text(&m).to_uppercase(), 0)))),
            };
            Ok(tonic::Response::new(out))
        })
    }
}
impl Service<http::Request<tonic::body::Body>> for Echo {
    type Response = http::Response<tonic::body::Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Self::Error>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, r: http::Request<tonic::body::Body>) -> Self::Future {
        let h = Handler(self.0.clone(), r.uri().path().into());
        let mut g = Grpc::new(Raw(self.0.clone()));
        Box::pin(async move { Ok(g.streaming(h, r).await) })
    }
}

fn protos(dir: &Path) -> std::path::PathBuf {
    std::fs::write(dir.join("part.proto"), "syntax = \"proto3\"; package echo; message Part { string x = 1; }").unwrap();
    let p = dir.join("echo.proto");
    std::fs::write(&p, PROTO).unwrap();
    p
}
async fn server(pool: DescriptorPool, reflection: u8) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    let mut b = tonic::transport::Server::builder().add_service(Echo(pool.clone()));
    let set = pool.encode_to_vec();
    let builder = || tonic_reflection::server::Builder::configure().register_encoded_file_descriptor_set(&set);
    match reflection {
        1 => b = b.add_service(builder().build_v1().unwrap()),
        2 => b = b.add_service(builder().build_v1alpha().unwrap()),
        _ => {}
    }
    let incoming = futures::stream::unfold(l, |l| async move { Some((l.accept().await.map(|c| c.0), l)) });
    tokio::spawn(b.serve_with_incoming(incoming));
    a
}
fn request(a: SocketAddr, method: &str, message: &str) -> Request {
    let mut r = Request { kind: RequestKind::Grpc, ..Request::http("t", "", &format!("http://{a}")) };
    r.grpc.method = format!("echo.Echo/{method}");
    r.grpc.message = message.into();
    r
}
/// Runs a call, sends `more`, and returns the answers and the final state.
async fn call(lab: &Lab, r: Request, more: &[&str]) -> (Vec<serde_json::Value>, State, String) {
    let (tx, mut events) = mpsc::channel(100);
    let (commands, rx) = mpsc::channel(10);
    tokio::spawn(lab.engine.clone().stream(lab.job(r), Streamer::new(tx), rx, CancellationToken::new()));
    let mut out = vec![];
    let run = async {
        loop {
            match events.recv().await.unwrap() {
                Event::State { state: State::Open, .. } => {
                    for m in more {
                        commands.send(Command::Text(m.to_string())).await.unwrap();
                    }
                    let _ = commands.send(Command::Finish).await;
                }
                Event::Item(i) if i.incoming() => out.push(serde_json::from_str(&i.data).unwrap()),
                Event::State { state: s @ (State::Closed | State::Failed), detail } => return (s, detail),
                _ => {}
            }
        }
    };
    let (s, d) = tokio::time::timeout(Duration::from_secs(5), run).await.expect("the call ends");
    (out, s, d)
}
fn texts(v: &[serde_json::Value]) -> Vec<&str> {
    v.iter().map(|m| m["text"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn all_four_call_types() {
    let lab = Lab::new();
    let file = protos(lab.dir.path());
    let a = server(grpc::from_files(&[file], &[]).unwrap(), 0).await;
    let go = |m: &str, t: &str| {
        let mut r = request(a, m, t);
        r.grpc.protos = vec!["echo.proto".into()];
        r.auth = Auth::Bearer { token: SecretField::text("tk"), prefix: "Bearer".into() };
        r
    };
    let (v, s, d) = call(&lab, go("Unary", r#"{"text": "hi"}"#), &[]).await;
    assert_eq!((texts(&v), s, d.starts_with("OK (0)")), (vec!["hi Bearer tk"], State::Closed, true));
    let (v, s, _) = call(&lab, go("Server", r#"{"text": "x"}"#), &[]).await;
    assert_eq!((v.iter().map(|m| m["n"].as_i64().unwrap()).collect::<Vec<_>>(), s), (vec![0, 1, 2], State::Closed));
    let (v, ..) = call(&lab, go("Client", r#"{"text": "a"}"#), &[r#"{"text": "b"}"#, "not json", r#"{"text": "c"}"#]).await;
    assert_eq!((texts(&v), v[0]["n"].as_i64()), (vec!["a+b+c"], Some(3)));
    let (v, ..) = call(&lab, go("Both", ""), &[r#"{"text": "a"}"#, r#"{"text": "b"}"#]).await;
    assert_eq!(texts(&v), ["A", "B"]);
    let (v, s, d) = call(&lab, go("Unary", r#"{"text": "fail"}"#), &[]).await;
    assert!(v.is_empty() && s == State::Failed && d.contains("InvalidArgument (3): bad text"), "{d}");
    let (_, s, d) = call(&lab, go("Unary", r#"{"nope": 1}"#), &[]).await;
    assert!(s == State::Failed && d.contains("does not fit echo.Msg"), "{d}");
}

#[tokio::test]
async fn reflection_in_both_versions() {
    let lab = Lab::new();
    let pool = grpc::from_files(&[protos(lab.dir.path())], &[]).unwrap();
    for version in [1, 2] {
        let a = server(pool.clone(), version).await;
        let (v, ..) = call(&lab, request(a, "Unary", r#"{"text": "hi"}"#), &[]).await;
        assert_eq!(texts(&v), ["hi "]);
        let found = lab.engine.grpc_pool(&lab.job(request(a, "Unary", "")), &CancellationToken::new()).await.unwrap();
        let s = grpc::describe(&found);
        let echo = s.iter().find(|s| s.name == "echo.Echo").unwrap();
        assert_eq!(echo.methods.len(), 4);
        assert!(echo.methods[0].template.contains("\"part\""), "imports are followed");
    }
    let a = server(pool, 0).await;
    let e = lab.engine.grpc_pool(&lab.job(request(a, "Unary", "")), &CancellationToken::new()).await.err().unwrap();
    assert!(e.message.contains("does not offer reflection"), "{e:?}");
}
