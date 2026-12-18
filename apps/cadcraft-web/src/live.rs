//! The page's live link (`collab` feature): the RFC-0020 envelope over the browser's WebSocket.
//!
//! A browser socket answers asynchronously: [`LiveLink::call`] writes one call and reports
//! [`LiveLinkError::pending`] until the matching answer arrives in a later event. The room keeps
//! each call it has not heard back, so the app's next beat retries the same call and this link
//! returns the answer it queued. Nothing here dials a second socket for a retry.
//!
//! The frames are the shared wire (`ClientMsg`/`ServerMsg`): `auth` first, then one `live` frame
//! per contract call, both binary JSON. The token stays in the first frame and never in the URL the
//! page logs after [`super::room_url`] read it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use cadcraft_collab_client::{ClientMsg, LiveAnswer, LiveCall, LiveLink, LiveLinkError, ServerMsg, SnapshotBytes, SnapshotReceiver, Token};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

/// The application name the relay checks a token against.
const APP: &str = "cadcraft";

struct Shared {
    open: bool,
    closed: Option<String>,
    /// Frames written before the socket opened, `auth` first.
    queue: Vec<Vec<u8>>,
    /// Calls written and not answered, by the call's own bytes.
    inflight: HashMap<Vec<u8>, String>,
    /// Answers that arrived, keyed by the call they answer.
    answers: HashMap<Vec<u8>, Vec<u8>>,
    /// The snapshot chunks a host sent ahead of a join answer, assembled as they arrive.
    snapshots: SnapshotReceiver,
    next: u64,
    /// The last frame the relay refused for no single call.
    last_error: Option<String>,
}

struct Callbacks {
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut(CloseEvent)>,
}

/// One page's socket to the relay. Cloneable so the app can retry a join with the same link while
/// the relay's answer is on its way; every clone shares the socket, the outbox and the answers.
#[derive(Clone)]
pub struct BrowserLink {
    shared: Rc<RefCell<Shared>>,
    socket: WebSocket,
    _callbacks: Rc<Callbacks>,
}

impl BrowserLink {
    /// Dial the relay and present `token`. The auth frame is queued first and goes out the moment
    /// the socket opens; a refused dial is reported before any call is made.
    pub fn connect(url: &str, token: &str, actor: &str, room: &str) -> Result<Self, String> {
        let socket = WebSocket::new(url).map_err(|error| format!("the relay socket cannot be opened: {}", describe(&error)))?;
        socket.set_binary_type(BinaryType::Arraybuffer);
        let shared = Rc::new(RefCell::new(Shared {
            open: false,
            closed: None,
            queue: Vec::new(),
            inflight: HashMap::new(),
            answers: HashMap::new(),
            snapshots: SnapshotReceiver::new(),
            next: 0,
            last_error: None,
        }));
        let auth =
            ClientMsg::Auth { token: Token::new(token), client_id: actor.to_owned(), app: APP.to_owned(), doc: room.to_owned(), last_version: None };
        let bytes = auth.encode().map_err(|error| format!("the auth frame does not encode: {error}"))?;
        shared.borrow_mut().queue.push(bytes);

        let opened = Rc::clone(&shared);
        let opening = socket.clone();
        let on_open = Closure::<dyn FnMut()>::new(move || {
            if let Ok(mut state) = opened.try_borrow_mut() {
                state.open = true;
                for frame in std::mem::take(&mut state.queue) {
                    let _ = opening.send_with_u8_array(&frame);
                }
            }
        });
        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));

        let received = Rc::clone(&shared);
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let Some(bytes) = bytes_of(&event) else { return };
            let Ok(message) = ServerMsg::decode(&bytes) else {
                log::warn!("the relay frame does not decode ({} bytes)", bytes.len());
                return;
            };
            let Ok(mut state) = received.try_borrow_mut() else { return };
            match message {
                ServerMsg::Live { id, answer } => {
                    // The id names the call the answer completes; the call's bytes key it for the
                    // retry that will ask again.
                    if let Some((call, _)) = state.inflight.iter().find(|(_, inflight)| **inflight == id) {
                        let call = call.clone();
                        state.inflight.remove(&call);
                        state.answers.insert(call, answer);
                    } else {
                        log::warn!("the relay answered an unknown call {id}");
                    }
                }
                ServerMsg::Snapshot(chunk) => {
                    if let Err(error) = state.snapshots.push(chunk) {
                        state.last_error = Some(format!("the snapshot chunks do not fit: {error}"));
                    }
                }
                ServerMsg::Welcome { .. } => {}
                ServerMsg::Error { code, message, .. } => state.last_error = Some(format!("{code}: {message}")),
                ServerMsg::Close { reason, .. } => state.closed = Some(reason),
                ServerMsg::Answer { .. } | ServerMsg::Pong { .. } => {}
            }
        });
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

        let closed = Rc::clone(&shared);
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
            if let Ok(mut state) = closed.try_borrow_mut() {
                state.closed = Some(if event.reason().is_empty() { "the relay closed the socket".to_owned() } else { event.reason() });
            }
        });
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        Ok(BrowserLink { shared, socket, _callbacks: Rc::new(Callbacks { _on_open: on_open, _on_message: on_message, _on_close: on_close }) })
    }

    /// Whether the socket is gone, for the app's reconnect decision.
    pub fn failure(&self) -> Option<String> {
        let state = self.shared.borrow();
        state.closed.clone().or_else(|| state.last_error.clone())
    }

    /// Leave the room: the relay drops this window's presence and locks; the sequence stays.
    pub fn close(&self) {
        let mut state = self.shared.borrow_mut();
        if state.open
            && let Ok(frame) = ClientMsg::Leave.encode()
        {
            let _ = self.socket.send_with_u8_array(&frame);
        }
        state.closed.get_or_insert_with(|| "left the room".to_owned());
        // The callbacks go before the socket: a closed page must not invoke a Rust closure that
        // its owner has already dropped.
        self.socket.set_onopen(None);
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
    }
}

impl LiveLink for BrowserLink {
    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        let call = call.encode().map_err(|error| LiveLinkError(format!("the call does not encode: {error}")))?;
        let mut state = self.shared.borrow_mut();
        if let Some(reason) = &state.closed {
            return Err(LiveLinkError(format!("the relay socket is closed: {reason}")));
        }
        // The retry of a call whose answer arrived is answered from here, without touching the
        // wire again.
        if let Some(answer) = state.answers.remove(&call) {
            return LiveAnswer::decode(&answer).map_err(|error| LiveLinkError(format!("the answer does not decode: {error}")));
        }
        // A retry of a call still on its way must not be written twice: the relay would answer two
        // joins or sequence two commands.
        if state.inflight.contains_key(&call) {
            return Err(LiveLinkError::pending());
        }
        let id = format!("live-{}", state.next);
        state.next += 1;
        state.inflight.insert(call.clone(), id.clone());
        let frame = ClientMsg::Live { id, call };
        let bytes = frame.encode().map_err(|error| LiveLinkError(format!("the frame does not encode: {error}")))?;
        if state.open {
            let _ = self.socket.send_with_u8_array(&bytes);
        } else {
            state.queue.push(bytes);
        }
        Err(LiveLinkError::pending())
    }

    fn take_snapshot(&mut self) -> Option<SnapshotBytes> {
        self.shared.borrow().snapshots.take()
    }
}

/// One message's bytes: the page sets `arraybuffer`, and a text frame is taken as its UTF-8.
fn bytes_of(event: &MessageEvent) -> Option<Vec<u8>> {
    let data = event.data();
    if let Some(buffer) = data.dyn_ref::<js_sys::ArrayBuffer>() {
        return Some(js_sys::Uint8Array::new(buffer).to_vec());
    }
    if let Some(array) = data.dyn_ref::<js_sys::Uint8Array>() {
        return Some(array.to_vec());
    }
    data.as_string().map(|text| text.into_bytes())
}

fn describe(error: &wasm_bindgen::JsValue) -> String {
    error
        .as_string()
        .or_else(|| js_sys::JSON::stringify(error).ok().and_then(|value| value.as_string()))
        .unwrap_or_else(|| "unknown error".to_owned())
}
