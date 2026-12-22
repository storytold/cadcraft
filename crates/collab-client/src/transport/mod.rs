//! The seam a session sends requests through and receives the room's answers from.
//!
//! The driver speaks versions and change sets; something has to carry a request to the room and
//! bring the answer back. [`Transport`] is that seam. It names no frame, no encoding and no
//! socket, so a WebSocket, a browser event queue and the in-process [`Loopback`] can sit behind
//! the same session code, and the driver stays testable without a server.
//!
//! [`HostBridge`] is the host-bridge shape: the front end owns the frame and the link, the
//! transport only says where a request goes and collects answers from an [`Inbox`]. [`Channel`]
//! is the socket-thread shape: a writer drains requests, a reader pushes answers. Both are
//! `impl Transport`, so the driver and the session stay unchanged.
//!
//! [`ClientMsg`] and [`ServerMsg`] are the frame format a socket speaks: the same request id and opaque payload out, the
//! same version, change set and request id back, in one JSON envelope named after the suite
//! server. [`Socket`] is that envelope over a [`Link`]: native [`Socket::connect`] dials RFC 6455,
//! and the browser host builds [`Socket::over`] over its own link. Events that are not answers
//! (the resolved identity, a refusal, a close) go to [`Events`], so the session still sees only
//! requests and answers.
//!
//! A request is an opaque payload with an id: the room deduplicates requests by that id
//! (ADR 0003), and the driver, not the transport, decides when to resend one after a reconnect.
//! An answer is the version it produced, the change set and, when it answers a request, that
//! request's id.

mod link;
mod socket;
mod wire;
#[cfg(not(target_arch = "wasm32"))]
mod ws;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};

use cadcraft_collab::Change;

pub use link::{Link, LinkError, LinkEvent};
pub use socket::{Auth, Events, LiveSocket, Socket, SocketEvent};
pub use wire::{APP, AuthError, Authenticator, Claims, ClientMsg, ServerMsg, Token, WireError};

/// Why a request could not be handed to the link.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TransportError {
    /// The link is closed. The request stays in the outbox; a reconnect resends it.
    #[error("the link is closed")]
    Closed,
}

/// A request on its way to the room: the id the room deduplicates and the opaque payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    /// The request id, unique per participant for the life of the session.
    pub id: String,
    /// What the command layer sends; the transport never reads it.
    pub payload: String,
}

/// An answer on its way back: the version it produced, the change set and the request it answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    /// The version the authoritative drawing reached with this change set.
    pub version: u64,
    /// What changed between the previous version and this one.
    pub changes: Vec<Change>,
    /// The request this answer completes, when it answers one instead of broadcasting.
    pub request: Option<String>,
}

/// What carries a session's requests and brings the room's answers back.
///
/// The three methods are the whole seam. `send` hands one request to the link and reports a
/// closed link instead of dropping the request; `deliver` is the room's side, called with an
/// answer; `take` drains the answers delivered since the last call. A single-threaded
/// implementation can store them as [`Loopback`] does; a threaded one buffers on its reader and
/// hands the buffer over in `take`.
pub trait Transport {
    /// Hand one request to the link. On [`TransportError`] nothing is sent, and the caller keeps
    /// the request queued for a resend.
    fn send(&mut self, id: &str, payload: &str) -> Result<(), TransportError>;

    /// Hand one answer to the client: the version, the change set and the request it answers.
    fn deliver(&mut self, version: u64, changes: &[Change], request: Option<&str>);

    /// Answers delivered and not applied yet, oldest first.
    fn take(&mut self) -> Vec<Incoming>;
}

/// Both ends of a link inside one process, for tests and for a session without a server.
///
/// One object plays the client's end through [`Transport`] and the room's end through
/// [`Loopback::requests`] and [`Loopback::answer`]. Closing it makes `send` fail the way a
/// dropped socket does, while `requests` and `take` keep what already crossed.
#[derive(Debug)]
pub struct Loopback {
    requests: Vec<Outgoing>,
    answers: Vec<Incoming>,
    open: bool,
}

impl Loopback {
    /// An open link with nothing on it.
    pub fn new() -> Self {
        Loopback { requests: Vec::new(), answers: Vec::new(), open: true }
    }

    /// Close the link: `send` fails until [`Loopback::reopen`], and nothing already queued is lost.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Open the link again.
    pub fn reopen(&mut self) {
        self.open = true;
    }

    /// Whether requests still go through.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The room's end: requests that arrived and were not taken yet, oldest first.
    pub fn requests(&mut self) -> Vec<Outgoing> {
        std::mem::take(&mut self.requests)
    }

    /// The room's end: answer a participant, as the server would after applying its request.
    pub fn answer(&mut self, version: u64, changes: &[Change], request: Option<&str>) {
        self.deliver(version, changes, request);
    }
}

impl Default for Loopback {
    fn default() -> Self {
        Loopback::new()
    }
}

impl Transport for Loopback {
    fn send(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        self.requests.push(Outgoing { id: id.to_owned(), payload: payload.to_owned() });
        Ok(())
    }

    fn deliver(&mut self, version: u64, changes: &[Change], request: Option<&str>) {
        self.answers.push(Incoming { version, changes: changes.to_vec(), request: request.map(str::to_owned) });
    }

    fn take(&mut self) -> Vec<Incoming> {
        std::mem::take(&mut self.answers)
    }
}

/// The receiving half of a link: whoever reads the room's answers pushes them here, and the
/// session drains them in [`Transport::take`]. Cloneable, so a reader thread, a WebSocket reader
/// or a host callback can hold one while the session owns the other.
#[derive(Clone, Debug, Default)]
pub struct Inbox(Arc<Mutex<VecDeque<Incoming>>>);

impl Inbox {
    /// An empty inbox.
    pub fn new() -> Self {
        Inbox::default()
    }

    /// Hand one answer to the session. It is applied at the next [`Transport::take`].
    pub fn push(&self, answer: Incoming) {
        lock(&self.0).push_back(answer);
    }

    /// Answers pushed and not taken yet, oldest first.
    pub fn drain(&self) -> Vec<Incoming> {
        lock(&self.0).drain(..).collect()
    }

    /// How many answers wait to be taken.
    pub fn len(&self) -> usize {
        lock(&self.0).len()
    }

    /// Whether no answer waits.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn lock(inbox: &Mutex<VecDeque<Incoming>>) -> std::sync::MutexGuard<'_, VecDeque<Incoming>> {
    // A panic while an answer was being pushed must not lose the answers already queued and must
    // not turn a closed link into a second panic: the queue is consistent when the lock drops.
    inbox.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The host's end of a link: it takes one request and reports a closed link.
///
/// This is the seam a host bridge implements. The browser host posts the payload to the cabinet
/// (`cadcraft:session`), and a native front end can post it into its socket writer; neither the
/// session nor the driver knows which. The host hands answers back through
/// [`HostBridge::inbox`], so a callback, a reader thread or a browser event can fill it without
/// borrowing the session.
pub trait HostLink {
    /// Hand one request to the host. On [`TransportError`] nothing is sent, and the session keeps
    /// the request queued for a resend.
    fn post(&mut self, id: &str, payload: &str) -> Result<(), TransportError>;
}

impl<F> HostLink for F
where
    F: FnMut(&str, &str) -> Result<(), TransportError>,
{
    fn post(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        self(id, payload)
    }
}

impl HostLink for Box<dyn HostLink> {
    fn post(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        (**self).post(id, payload)
    }
}

/// A transport over a host-provided link and an answer inbox.
///
/// The host owns the frame, the socket and the handshake; [`HostBridge`] only fixes where a
/// request goes and where an answer enters the session. The host keeps an [`Inbox`] clone (from
/// [`HostBridge::inbox`]) and pushes each answer as it arrives, so an asynchronous reader needs
/// no access to the session.
#[derive(Debug)]
pub struct HostBridge<L: HostLink> {
    link: L,
    inbox: Inbox,
}

impl<L: HostLink> HostBridge<L> {
    /// A bridge over `link` with nothing received yet.
    pub fn new(link: L) -> Self {
        HostBridge { link, inbox: Inbox::new() }
    }

    /// The receiving half, to hand to a reader thread or a host callback.
    pub fn inbox(&self) -> Inbox {
        self.inbox.clone()
    }

    /// The host's end of the link.
    pub fn link(&self) -> &L {
        &self.link
    }

    /// The host's end of the link, for a front end that changes where it posts.
    pub fn link_mut(&mut self) -> &mut L {
        &mut self.link
    }
}

impl<L: HostLink> Transport for HostBridge<L> {
    fn send(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        self.link.post(id, payload)
    }

    fn deliver(&mut self, version: u64, changes: &[Change], request: Option<&str>) {
        self.inbox.push(Incoming { version, changes: changes.to_vec(), request: request.map(str::to_owned) });
    }

    fn take(&mut self) -> Vec<Incoming> {
        self.inbox.drain()
    }
}

/// A link whose two directions are channels: a writer drains [`Outgoing`] requests, a reader
/// pushes [`Incoming`] answers into the [`Inbox`].
///
/// This is the shape a socket reader and writer thread take. The frame format, the encoding and
/// the socket itself live in those threads; the session only crosses whole requests and answers.
/// A closed channel is a closed link: the request stays queued and a reconnect resends it.
#[derive(Debug)]
pub struct Channel {
    outbound: mpsc::Sender<Outgoing>,
    inbox: Inbox,
}

impl Channel {
    /// A link over an outbound queue and an answer inbox.
    pub fn new(outbound: mpsc::Sender<Outgoing>, inbox: Inbox) -> Self {
        Channel { outbound, inbox }
    }

    /// Both directions of a new link: the transport, the queue a writer drains and the inbox a
    /// reader fills.
    pub fn pair() -> (Self, mpsc::Receiver<Outgoing>, Inbox) {
        let (outbound, requests) = mpsc::channel();
        let inbox = Inbox::new();
        (Channel::new(outbound, inbox.clone()), requests, inbox)
    }
}

impl Transport for Channel {
    fn send(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        self.outbound.send(Outgoing { id: id.to_owned(), payload: payload.to_owned() }).map_err(|_| TransportError::Closed)
    }

    fn deliver(&mut self, version: u64, changes: &[Change], request: Option<&str>) {
        self.inbox.push(Incoming { version, changes: changes.to_vec(), request: request.map(str::to_owned) });
    }

    fn take(&mut self) -> Vec<Incoming> {
        self.inbox.drain()
    }
}
