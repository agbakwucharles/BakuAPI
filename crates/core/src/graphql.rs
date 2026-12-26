//! GraphQL over HTTP, and subscriptions over WebSocket.

use crate::{
    error::{Error, Result},
    stream::{Command, Event, ItemKind, State, Streamer},
    websocket,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// `lenient` keeps variables that are not valid JSON as text, for previews with placeholders.
pub fn payload(query: &str, variables: &str, operation: &str, lenient: bool) -> Result<Value> {
    if query.trim().is_empty() && !lenient {
        return Err(Error::validation("Enter a GraphQL query"));
    }
    let mut out = json!({ "query": query });
    if !variables.trim().is_empty() {
        out["variables"] = match serde_json::from_str::<Value>(variables) {
            Ok(v) if v.is_object() => v,
            Ok(_) if !lenient => return Err(Error::validation("GraphQL variables must be a JSON object")),
            Err(e) if !lenient => return Err(Error::validation(format!("The GraphQL variables are not valid JSON: {e}"))),
            _ => Value::String(variables.into()),
        };
    }
    if !operation.trim().is_empty() {
        out["operationName"] = operation.trim().into();
    }
    Ok(out)
}

pub const INTROSPECTION: &str = "query IntrospectionQuery { __schema { description queryType { name } mutationType { name } subscriptionType { name } types { ...FullType } directives { name description locations args { ...InputValue } } } } fragment FullType on __Type { kind name description fields(includeDeprecated: true) { name description args { ...InputValue } type { ...TypeRef } isDeprecated deprecationReason } inputFields { ...InputValue } interfaces { ...TypeRef } enumValues(includeDeprecated: true) { name description isDeprecated deprecationReason } possibleTypes { ...TypeRef } } fragment InputValue on __InputValue { name description type { ...TypeRef } defaultValue } fragment TypeRef on __Type { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name } } } } } } } }";

/// Runs one subscription until the server completes it or the user stops it. Speaks
/// `graphql-transport-ws` (the graphql-ws library), or `graphql-ws` (the older Apollo protocol).
pub async fn subscribe(
    mut target: websocket::Target,
    payload: Value,
    legacy: bool,
    out: Streamer,
    mut commands: mpsc::Receiver<Command>,
    cancel: CancellationToken,
) -> Result<()> {
    let (protocol, start, stop, data) =
        if legacy { ("graphql-ws", "start", "stop", "data") } else { ("graphql-transport-ws", "subscribe", "complete", "next") };
    target.subprotocols = vec![protocol.into()];
    // The connection itself is an ordinary WebSocket. This task only adds the protocol on top.
    let (events_in, mut events) = mpsc::channel(256);
    let (cmd, cmd_rx) = mpsc::channel(16);
    let inner = cancel.child_token();
    let _guard = inner.clone().drop_guard();
    let socket = tokio::spawn(websocket::run(target, Streamer::new(events_in), cmd_rx, inner));
    let send = |v: Value| {
        let cmd = cmd.clone();
        async move { cmd.send(Command::Text(v.to_string())).await.map_err(|_| Error::protocol("The connection closed")) }
    };
    let mut started = false;
    loop {
        tokio::select! {
            c = commands.recv() => {
                if matches!(c, None | Some(Command::Close)) {
                    if started {
                        let _ = send(json!({ "id": "1", "type": stop })).await;
                    }
                    let _ = cmd.send(Command::Close).await;
                    out.state(State::Closed, "Stopped").await;
                    break;
                }
            }
            e = events.recv() => match e {
                None => break,
                Some(Event::State { state: State::Open, detail }) => {
                    out.state(State::Connecting, &detail).await;
                    send(json!({ "type": "connection_init", "payload": {} })).await?;
                }
                Some(Event::State { state, detail }) => {
                    out.state(state, &detail).await;
                    if matches!(state, State::Closed | State::Failed) {
                        break;
                    }
                }
                Some(Event::Item(i)) if i.incoming() && i.kind != ItemKind::Binary => {
                    let v: Value = serde_json::from_str(&i.data).unwrap_or_default();
                    match v["type"].as_str().unwrap_or("") {
                        "connection_ack" if !started => {
                            started = true;
                            send(json!({ "id": "1", "type": start, "payload": payload })).await?;
                            out.state(State::Open, "Subscribed").await;
                        }
                        "ping" => send(json!({ "type": "pong" })).await?,
                        t if t == data => out.incoming(ItemKind::Json, None, None, v["payload"].to_string().as_bytes()).await,
                        "error" | "connection_error" => {
                            out.error(&format!("The server refused the subscription: {}", v["payload"])).await;
                            let _ = cmd.send(Command::Close).await;
                            out.state(State::Failed, "The server refused the subscription").await;
                            break;
                        }
                        "complete" => {
                            let _ = cmd.send(Command::Close).await;
                            out.state(State::Closed, "The server completed the subscription").await;
                            break;
                        }
                        _ => {}
                    }
                }
                Some(Event::Item(i)) if !i.outgoing() => out.forward(i).await,
                Some(Event::Item(_)) => {}
            }
        }
    }
    // Lets the close handshake finish, but never waits for an unresponsive server.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), socket).await;
    Ok(())
}
