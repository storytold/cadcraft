//! `cadcraft-relay`: the development host behind the live room, over a WebSocket listener.
//!
//! ```text
//! CADCRAFT_RELAY_BIND=127.0.0.1:8087 CADCRAFT_RELAY_ROOM=plan.dxf cadcraft-relay
//! ```
//!
//! `--bind`/`--room` override the variables. Tokens are the development host's own
//! (`edit.<subject>`, `view.<subject>`); a cabinet replaces that scheme when it embeds the relay.
//! The relay's room applies the change sets a window publishes, in its own order, and answers each
//! joining peer with the tail it has not received.

#[cfg(not(target_arch = "wasm32"))]
use std::process::ExitCode;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use cadcraft_collab::{Change, apply};
#[cfg(not(target_arch = "wasm32"))]
use cadcraft_collab_server::host;
#[cfg(not(target_arch = "wasm32"))]
use cadcraft_collab_server::{LiveRelay, Room};
#[cfg(not(target_arch = "wasm32"))]
use cadcraft_doc::Drawing;
#[cfg(not(target_arch = "wasm32"))]
use craft_live::DocumentId;

/// The browser build has no listener: the relay is the host's process, not a page.
#[cfg(target_arch = "wasm32")]
fn main() {
    eprintln!("cadcraft-relay is the native WebSocket host; it does not run in a browser");
}

/// The room's command layer: the payload is the change set the window published.
#[cfg(not(target_arch = "wasm32"))]
fn executor(drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
    let changes: Vec<Change> = serde_json::from_str(payload).map_err(|error| format!("the change set does not decode: {error}"))?;
    apply(drawing, &changes).map_err(|error| format!("the change set does not apply: {error}"))?;
    Ok(changes)
}

#[cfg(not(target_arch = "wasm32"))]
fn argument(name: &str) -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == name {
            return args.next();
        }
        if let Some(value) = arg.strip_prefix(&format!("{name}=")) {
            return Some(value.to_owned());
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> ExitCode {
    let bind = argument("--bind").or_else(|| std::env::var("CADCRAFT_RELAY_BIND").ok()).unwrap_or_else(|| "127.0.0.1:8087".to_owned());
    let room = argument("--room").or_else(|| std::env::var("CADCRAFT_RELAY_ROOM").ok()).unwrap_or_else(|| "plan.dxf".to_owned());
    let document = DocumentId::new(room);
    let relay = Arc::new(LiveRelay::new(document.clone(), Room::new(Drawing::new_metric(), executor)));
    let listener = match std::net::TcpListener::bind(&bind) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("cadcraft-relay: cannot bind {bind}: {error}");
            return ExitCode::from(2);
        }
    };
    let local = listener.local_addr().map(|addr| addr.to_string()).unwrap_or_else(|_| bind.clone());
    eprintln!("cadcraft-relay: serving {} on ws://{local}/ws", document.as_str());
    match host::serve(relay, document, listener) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cadcraft-relay: stopped: {error}");
            ExitCode::FAILURE
        }
    }
}
