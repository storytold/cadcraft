//! The seam a session sends requests through and receives the room's answers from.
//!
//! The driver speaks versions and change sets; something has to carry a request to the room and
//! bring the answer back. [`Transport`] is that seam. It names no frame, no encoding and no
//! socket, so a WebSocket, a browser event queue and the in-process [`Loopback`] can sit behind
//! the same session code, and the driver stays testable without a server.
//!
//! A request is an opaque payload with an id: the room deduplicates requests by that id
//! (ADR 0003), and the driver, not the transport, decides when to resend one after a reconnect.
//! An answer is the version it produced, the change set and, when it answers a request, that
//! request's id.

use cadcraft_collab::Change;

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
        self.answers.push(Incoming {
            version,
            changes: changes.to_vec(),
            request: request.map(str::to_owned),
        });
    }

    fn take(&mut self) -> Vec<Incoming> {
        std::mem::take(&mut self.answers)
    }
}
