//! The BakuAPI engine. It has no user interface and no database, so the desktop app, the command
//! line tool and the tests all run exactly the same code.

// Requests are larger than folders. Boxing them would only complicate the code.
#![allow(clippy::large_enum_variant)]

pub mod assertions;
pub mod auth;
pub mod codegen;
pub mod engine;
pub mod error;
pub mod graphql;
pub mod grpc;
pub mod http;
pub mod import;
pub mod mock;
pub mod model;
pub mod openapi;
pub mod prepare;
pub mod redact;
pub mod report;
pub mod runner;
pub mod script;
pub mod secrets;
pub mod sse;
pub mod stream;
pub mod tls;
pub mod vars;
pub mod websocket;
pub mod workspace;

pub use error::{Error, ErrorKind, Result};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
