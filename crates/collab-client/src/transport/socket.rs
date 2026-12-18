//! The socket thread behind the seam: one [`Link`] in, [`Incoming`] answers out.
//!
//! [`Socket`] is a [`Transport`] over a byte link. The thread authenticates first, writes each
//! request the session hands it as one [`ClientMsg::Request`], and turns each [`ServerMsg`] into
//! an answer in the same [`Inbox`] a host bridge fills. The session, the driver and presence never
//! see a frame: a reconnect dials a new socket and the same outbox travels again.
//!
//! Events that are not answers — the identity the room resolved, a refusal, a close — go to a
//! separate [`Events`] queue a front end drains for the status bar and the participant role. The
//! seam itself is unchanged: [`Transport::send`] fails with [`TransportError::Closed`] and the
//! session keeps the request for the next socket.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cadcraft_collab::Change;

#[cfg(not(target_arch = "wasm32"))]
use super::link::LinkError;
use super::link::{Link, LinkEvent};
use super::wire::{APP, ClientMsg, ServerMsg, Token, WireError};
use super::{Inbox, Incoming, Transport, TransportError};
use crate::live::{LiveAnswer, LiveCall, LiveLink, LiveLinkError};
use crate::presence::Role;
use crate::snapshot::{SnapshotBytes, SnapshotReceiver};

/// How long the socket thread waits before polling the link and the outbox again.
const POLL_WAIT: Duration = Duration::from_millis(5);
/// How long a [`LiveSocket`] waits for the answer to one contract call. A closed link or an
/// expired wait is an error the caller retries with a fresh socket.
const LIVE_WAIT: Duration = Duration::from_secs(5);

/// Who the socket claims to be and which version its replica shows.
///
/// The token stays opaque; the room's [`Authenticator`](crate::Authenticator) resolves it.
/// `last_version` lets a reconnecting replica take a snapshot instead of replaying the journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Auth {
    /// The cabinet's token.
    pub token: Token,
    /// The window's id; a reconnect under the same id is the same participant.
    pub client_id: String,
    /// The document the token was issued for.
    pub doc: String,
    /// The version the replica already shows, when it is reconnecting.
    pub last_version: Option<u64>,
}

impl Auth {
    /// A fresh join: the replica starts from the room's snapshot.
    pub fn new(token: Token, client_id: impl Into<String>, doc: impl Into<String>) -> Self {
        Auth { token, client_id: client_id.into(), doc: doc.into(), last_version: None }
    }

    /// The same identity, resuming from the version its replica shows.
    pub fn resuming(self, version: u64) -> Self {
        Auth { last_version: Some(version), ..self }
    }
}

/// One thing the room told the socket that is not a change set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketEvent {
    /// The identity the room resolved from the token.
    Welcome {
        /// The cabinet subject.
        actor: String,
        /// The cabinet session id, unchanged across a reconnect.
        session_id: String,
        /// The role the room stamped on this participant.
        role: Role,
        /// The version the room is at.
        version: u64,
        /// The token's expiry on the room's clock, in seconds.
        expires_at: u64,
    },
    /// The room answered a ping.
    Pong {
        /// The tick the client sent.
        ts: u64,
    },
    /// The room refused something that answers no single request.
    Error {
        /// A stable word the client may match on.
        code: String,
        /// A sentence for the status bar.
        message: String,
        /// Whether a retry may succeed.
        retryable: bool,
    },
    /// The link is gone; a reconnect may dial again when `retryable`.
    Closed {
        /// Why the link closed.
        reason: String,
        /// Whether dialling again may help.
        retryable: bool,
    },
}

/// The socket's event queue, cloneable so a front end holds one while the session owns the link.
#[derive(Clone, Debug, Default)]
pub struct Events(Arc<Mutex<VecDeque<SocketEvent>>>);

impl Events {
    /// An empty queue.
    pub fn new() -> Self {
        Events::default()
    }

    /// Hand one event to the front end.
    pub fn push(&self, event: SocketEvent) {
        lock(&self.0).push_back(event);
    }

    /// Events pushed and not drained yet, oldest first.
    pub fn drain(&self) -> Vec<SocketEvent> {
        lock(&self.0).drain(..).collect()
    }

    /// How many events wait.
    pub fn len(&self) -> usize {
        lock(&self.0).len()
    }

    /// Whether no event waits.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn lock<T>(events: &Mutex<VecDeque<T>>) -> std::sync::MutexGuard<'_, VecDeque<T>> {
    // A panic while an event was being pushed must not lose the events already queued and must
    // not turn a closed link into a second panic: the queue is consistent when the lock drops.
    events.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Contract answers that arrived on the socket and were not taken yet. One reader (the
/// [`LiveSocket`]) owns them; the socket thread only pushes.
#[derive(Clone, Debug, Default)]
struct LiveAnswers(Arc<Mutex<VecDeque<(String, Vec<u8>)>>>);

impl LiveAnswers {
    fn push(&self, id: String, answer: Vec<u8>) {
        lock(&self.0).push_back((id, answer));
    }

    /// The answer to `id`, if it has arrived; other ids stay queued for their callers.
    fn take(&self, id: &str) -> Option<Vec<u8>> {
        let mut answers = lock(&self.0);
        let index = answers.iter().position(|(answered, _)| answered == id)?;
        answers.remove(index).map(|(_, answer)| answer)
    }
}

/// A [`Transport`] over a socket: the client's end of the wire.
///
/// The socket thread writes the auth frame as soon as the link opens, then every request in send
/// order, and never resends on its own: the session's outbox decides that. Dropping the socket
/// closes the link; a reconnect is a new [`Socket`].
pub struct Socket {
    outgoing: Option<mpsc::Sender<ClientMsg>>,
    inbox: Inbox,
    live: LiveAnswers,
    snapshots: SnapshotReceiver,
    events: Events,
    closed: Arc<AtomicBool>,
}

impl fmt::Debug for Socket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Socket").field("open", &self.outgoing.is_some()).field("answers", &self.inbox.len()).finish()
    }
}

impl Socket {
    /// A socket over `link`, authenticated as `auth`. The thread starts immediately; a link that
    /// opens later still gets the auth frame first.
    pub fn over<L: Link>(link: L, auth: Auth) -> Self {
        let (outgoing, requests) = mpsc::channel();
        let inbox = Inbox::new();
        let live = LiveAnswers::default();
        let snapshots = SnapshotReceiver::new();
        let events = Events::new();
        let closed = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            link,
            auth,
            inbox: inbox.clone(),
            live: live.clone(),
            snapshots: snapshots.clone(),
            events: events.clone(),
            closed: closed.clone(),
        };
        // A failed spawn leaves the receiver dropped, so every send reports a closed link and the
        // session keeps the outbox: the failure is visible, not silent.
        let spawned = thread::Builder::new().name("cadcraft-collab-socket".into()).spawn(move || worker.run(requests));
        std::mem::drop(spawned);
        Socket { outgoing: Some(outgoing), inbox, live, snapshots, events, closed }
    }

    /// Dial `ws://host[:port]/path` and start the socket thread. On wasm32 the browser host owns
    /// the link, so it builds a [`Socket::over`] link instead of dialling here.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn connect(url: &str, auth: Auth) -> Result<Self, LinkError> {
        Ok(Socket::over(super::ws::WsLink::connect(url)?, auth))
    }

    /// The event queue, to keep before the socket moves into a session.
    pub fn events(&self) -> Events {
        self.events.clone()
    }

    /// The contract seam over this socket: one `craft-live` envelope call at a time, in order,
    /// with the auth frame and the socket thread shared with the request seam.
    ///
    /// The caller keeps the returned link; dropping the `Socket` is safe while the link lives,
    /// because the link holds the outbox. A closed socket makes the next call fail, and the
    /// caller dials a new one.
    pub fn live_link(&self) -> LiveSocket {
        LiveSocket {
            outgoing: self.outgoing.clone(),
            answers: self.live.clone(),
            snapshots: self.snapshots.clone(),
            events: self.events.clone(),
            closed: self.closed.clone(),
            next: 0,
        }
    }
}

/// The `craft-live` envelope over a socket: a synchronous call for a synchronous contract.
///
/// Every call is one `ClientMsg::Live` carrying `LiveCall::encode`, answered by one
/// `ServerMsg::Live` with the id it completes and `LiveAnswer::encode`. The host decides how the
/// frame reaches the relay; this link only pairs the call and its answer, and never resends: the
/// contract's join and resume are the retry path.
#[derive(Debug)]
pub struct LiveSocket {
    outgoing: Option<mpsc::Sender<ClientMsg>>,
    answers: LiveAnswers,
    snapshots: SnapshotReceiver,
    events: Events,
    closed: Arc<AtomicBool>,
    next: u64,
}

impl LiveSocket {
    /// Dial `ws://host[:port]/path` and present `auth`. The auth frame is the first one the room
    /// sees, exactly as on the request seam.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn connect(url: &str, auth: Auth) -> Result<Self, LinkError> {
        Ok(Socket::connect(url, auth)?.live_link())
    }

    /// The socket's events, for the status bar and a reconnect decision.
    pub fn events(&self) -> Events {
        self.events.clone()
    }

    /// Whether the socket thread stopped.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

impl LiveLink for LiveSocket {
    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(LiveLinkError("the socket is closed".into()));
        }
        let Some(outgoing) = &self.outgoing else {
            return Err(LiveLinkError("the socket is closed".into()));
        };
        let id = format!("live-{}", self.next);
        self.next = self.next.saturating_add(1);
        let bytes = call.encode().map_err(|error| LiveLinkError(format!("cannot encode the call: {error}")))?;
        outgoing.send(ClientMsg::Live { id: id.clone(), call: bytes }).map_err(|_| LiveLinkError("the socket is closed".into()))?;
        let deadline = std::time::Instant::now() + LIVE_WAIT;
        loop {
            if let Some(answer) = self.answers.take(&id) {
                return LiveAnswer::decode(&answer).map_err(|error| LiveLinkError(format!("cannot decode the answer: {error}")));
            }
            if self.closed.load(Ordering::SeqCst) {
                return Err(LiveLinkError("the socket closed before the answer".into()));
            }
            if std::time::Instant::now() >= deadline {
                return Err(LiveLinkError("the relay did not answer the call".into()));
            }
            thread::sleep(POLL_WAIT);
        }
    }

    fn take_snapshot(&mut self) -> Option<SnapshotBytes> {
        self.snapshots.take()
    }
}

impl Transport for Socket {
    fn send(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(TransportError::Closed);
        }
        let Some(outgoing) = &self.outgoing else { return Err(TransportError::Closed) };
        outgoing.send(ClientMsg::Request { id: id.to_owned(), payload: payload.to_owned() }).map_err(|_| TransportError::Closed)
    }

    fn deliver(&mut self, version: u64, changes: &[Change], request: Option<&str>) {
        self.inbox.push(Incoming { version, changes: changes.to_vec(), request: request.map(str::to_owned) });
    }

    fn take(&mut self) -> Vec<Incoming> {
        self.inbox.drain()
    }
}

/// The socket thread: auth, requests out, answers and events in.
struct Worker<L: Link> {
    link: L,
    auth: Auth,
    inbox: Inbox,
    live: LiveAnswers,
    snapshots: SnapshotReceiver,
    events: Events,
    /// Set before the close event is queued, so a send observes the close even if the thread has
    /// not returned yet: no request is queued behind a link the session already knows is gone.
    closed: Arc<AtomicBool>,
}

impl<L: Link> Worker<L> {
    fn run(mut self, requests: Receiver<ClientMsg>) {
        let mut open = false;
        loop {
            if open && !self.drain(&requests) {
                return;
            }
            match self.link.poll() {
                Some(LinkEvent::Open) => {
                    open = true;
                    if let Err(reason) = self.write(&self.auth_message()) {
                        self.stopped(reason, true);
                        return;
                    }
                }
                Some(LinkEvent::Bytes(bytes)) => match self.receive(&bytes) {
                    Ok(None) => {}
                    Ok(Some((reason, retryable))) => {
                        self.link.close();
                        self.stopped(reason, retryable);
                        return;
                    }
                    Err(reason) => {
                        self.events.push(SocketEvent::Error { code: "wire".into(), message: reason.clone(), retryable: false });
                        self.link.close();
                        self.stopped(reason, false);
                        return;
                    }
                },
                Some(LinkEvent::Closed { reason }) => {
                    self.stopped(reason, true);
                    return;
                }
                None => thread::sleep(POLL_WAIT),
            }
        }
    }

    /// Send every request the session handed over since the last pass. `false` means the socket
    /// is gone: the caller returns, and the dropped receiver makes the next send report closed.
    fn drain(&mut self, requests: &Receiver<ClientMsg>) -> bool {
        loop {
            match requests.try_recv() {
                Ok(message) => {
                    if let Err(reason) = self.write(&message) {
                        self.stopped(reason, true);
                        return false;
                    }
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => {
                    self.closed.store(true, Ordering::SeqCst);
                    self.link.close();
                    return false;
                }
            }
        }
    }

    fn write(&mut self, message: &ClientMsg) -> Result<(), String> {
        let bytes = message.encode().map_err(|error| format!("cannot encode a frame: {error}"))?;
        self.link.send(bytes).map_err(|error| error.to_string())
    }

    /// Dispatch one frame. `Ok(Some(reason))` is the room retiring the socket; `Err` is a frame
    /// this client cannot read, which also ends the connection.
    fn receive(&self, bytes: &[u8]) -> Result<Option<(String, bool)>, String> {
        match ServerMsg::decode(bytes).map_err(|error| WireError::from(error).to_string())? {
            ServerMsg::Answer { version, changes, request } => {
                self.inbox.push(Incoming { version, changes, request });
            }
            ServerMsg::Welcome { actor, session_id, role, app: _, version, expires_at } => {
                self.events.push(SocketEvent::Welcome { actor, session_id, role, version, expires_at });
            }
            ServerMsg::Live { id, answer } => self.live.push(id, answer),
            ServerMsg::Snapshot(chunk) => {
                self.snapshots.push(chunk).map_err(|error| format!("the snapshot chunks do not fit: {error}"))?;
            }
            ServerMsg::Pong { ts } => self.events.push(SocketEvent::Pong { ts }),
            ServerMsg::Error { code, message, retryable } => self.events.push(SocketEvent::Error { code, message, retryable }),
            ServerMsg::Close { reason, retryable } => return Ok(Some((reason, retryable))),
        }
        Ok(None)
    }

    fn auth_message(&self) -> ClientMsg {
        ClientMsg::Auth {
            token: self.auth.token.clone(),
            client_id: self.auth.client_id.clone(),
            app: APP.to_string(),
            doc: self.auth.doc.clone(),
            last_version: self.auth.last_version,
        }
    }

    fn stopped(&self, reason: String, retryable: bool) {
        self.closed.store(true, Ordering::SeqCst);
        self.events.push(SocketEvent::Closed { reason, retryable });
    }
}
