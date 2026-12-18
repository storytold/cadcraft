//! The frame format under a socket: one JSON envelope around the seam's requests and answers.
//!
//! The seam speaks in an opaque request payload and in a version plus a change set; the wire is
//! the same values with names, so the session, the driver and the tests never see bytes. The
//! envelope follows the suite server (`auth`, `welcome`, `ping`, `pong`, `error`, `close`) and
//! adds the two data frames this seam needs: `request` carries an id and the command layer's
//! untouched payload, `answer` carries the version, the change set and the request it completes.
//! Adding an application to the suite is an `app` claim, not a second protocol.
//!
//! The token is opaque here: signing and verification stay with the host behind
//! [`Authenticator`], and neither `Debug` nor an error ever contains it.

use std::fmt;

use cadcraft_collab::Change;
use serde::{Deserialize, Serialize};

use crate::presence::Role;
use crate::snapshot::SnapshotChunk;

/// The application a token and a room belong to; a room refuses another app's token.
pub const APP: &str = "cadcraft";

/// A bearer token. `Debug` and `Display` are redacted: a token never reaches a log or an error.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Token(String);

impl Token {
    /// A token the host issued; this layer never reads it.
    pub fn new(value: impl Into<String>) -> Self {
        Token(value.into())
    }

    /// The bytes the host hands to its verifier. Never format this into a message.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// What the host resolved from a token. `sid` is the cabinet session id: the same `sub` and `sid`
/// keeps the actor's locks across a reconnect. `exp` is the token's expiry in the same seconds as
/// the authenticator's clock, so the room can retire a connection that outlives its token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Claims {
    /// The cabinet subject; every change set from this socket must carry it.
    pub sub: String,
    /// The application the token was issued for.
    pub app: String,
    /// The document the token was issued for.
    pub doc: String,
    /// The role the server stamps on this participant.
    pub role: Role,
    /// The cabinet session id; a reconnect under the same id keeps the actor's place.
    pub sid: String,
    /// Expiry, in seconds since the Unix epoch, on the authenticator's clock.
    pub exp: u64,
}

/// The host's token verifier. Signing and keys stay with the host; `identify` must not log or
/// return the token. `now` is the socket loop's clock in seconds since the Unix epoch, the unit
/// of the JWT `exp` claim; the room passes the same tick to its frames.
pub trait Authenticator {
    /// Resolve the identity behind `token`, or refuse it.
    fn identify(&self, token: &Token, now: u64) -> Result<Claims, AuthError>;
}

/// A refused identity, in the wire's own terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthError {
    /// A stable word the client may match on.
    pub code: &'static str,
    /// A sentence for the log; it never contains the token.
    pub message: &'static str,
    /// Whether the same client may retry with a fresh token.
    pub retryable: bool,
}

impl AuthError {
    /// The token is not one this host issued.
    pub fn invalid(message: &'static str) -> Self {
        AuthError { code: "invalid", message, retryable: false }
    }

    /// The token was valid but its `exp` is behind the room's clock. The same token cannot be
    /// retried; the cabinet must issue a fresh one and the client reconnects with it.
    pub fn expired() -> Self {
        AuthError { code: "expired", message: "the token has expired; the cabinet must issue a new one", retryable: false }
    }

    /// The token belongs to another application.
    pub fn wrong_app() -> Self {
        AuthError { code: "wrong_app", message: "the token is for another application", retryable: false }
    }

    /// The token belongs to another document.
    pub fn wrong_doc() -> Self {
        AuthError { code: "wrong_doc", message: "the token is for another document", retryable: false }
    }

    /// The identity is valid but cannot be served by this room.
    pub fn unsupported(message: &'static str) -> Self {
        AuthError { code: "unsupported", message, retryable: false }
    }

    /// The token signature does not verify.
    pub fn signature() -> Self {
        AuthError { code: "signature", message: "the token signature does not verify", retryable: false }
    }
}

/// What a client sends on the socket. The first frame is always `Auth`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ClientMsg {
    /// The first frame: who the socket is and which version the replica already shows.
    Auth {
        /// The cabinet's token; opaque to this layer.
        token: Token,
        /// The window's id; a resend after a reconnect keeps it.
        client_id: String,
        /// The application, checked against the room.
        app: String,
        /// The document, checked against the room.
        doc: String,
        /// The version the replica shows, so the room can answer a gap with a snapshot.
        last_version: Option<u64>,
    },
    /// One request from the command layer: the id the room deduplicates and the untouched payload.
    Request {
        /// The request id, unique per participant for the life of the session.
        id: String,
        /// What the command layer sends; the wire never reads it.
        payload: String,
    },
    /// One `craft-live` envelope call, opaque to this wire: the id pairs the answer and the bytes
    /// are the host's contract frame (`LiveCall::encode`).
    Live {
        /// The request id the answer names.
        id: String,
        /// The host's contract frame; the wire never reads it.
        call: Vec<u8>,
    },
    /// A liveness probe on the same clock as `Welcome::expires_at`.
    Ping {
        /// The client's tick, echoed by `Pong`.
        ts: u64,
    },
    /// The explicit end of the session; a socket close alone is a disconnect.
    Leave,
}

impl ClientMsg {
    /// The bytes of one frame.
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Decode one frame; an unknown tag or shape is a protocol error, not a guess.
    pub fn decode(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }
}

/// What the room sends on the socket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ServerMsg {
    /// The identity the host resolved from the token, before any request is answered. The name
    /// matches the suite server's `welcome`, so a relay keeps one vocabulary. `actor` is the
    /// cabinet subject every request the room accepts must carry; `expires_at` lets the client
    /// refresh the token before the room retires the socket.
    Welcome {
        /// The cabinet subject behind the token.
        actor: String,
        /// The cabinet session id, unchanged across a reconnect.
        session_id: String,
        /// The role the server stamped on this participant.
        role: Role,
        /// The application the token belongs to.
        app: String,
        /// The version the room is at; a joining replica takes a snapshot of it.
        version: u64,
        /// The token's expiry on the room's clock, in seconds.
        expires_at: u64,
    },
    /// One chunk of the snapshot a joining replica behind the compacted journal needs. Chunks
    /// precede the `Live` answer to that join; the joining side assembles them and opens at the
    /// snapshot's version.
    Snapshot(SnapshotChunk),
    /// One change set the room applied: the version it produced and the request it completes.
    Answer {
        /// The version the authoritative drawing reached with this change set.
        version: u64,
        /// What changed between the previous version and this one.
        changes: Vec<Change>,
        /// The request this answer completes, when it answers one instead of broadcasting.
        request: Option<String>,
    },
    /// The answer to a `Live` frame: the id it completes and the host's contract frame
    /// (`LiveAnswer::encode`).
    Live {
        /// The id of the call this answers.
        id: String,
        /// The host's contract frame; the wire never reads it.
        answer: Vec<u8>,
    },
    /// The reply to `Ping`, on the same tick.
    Pong {
        /// The tick the client sent.
        ts: u64,
    },
    /// A refusal that answers no single request: a malformed frame, a closed room, a limit.
    Error {
        /// A stable word the client may match on.
        code: String,
        /// A sentence for the status bar; it never contains the token.
        message: String,
        /// Whether a retry may succeed without changing anything.
        retryable: bool,
    },
    /// The room retires this connection; a reconnect is allowed when `retryable`.
    Close {
        /// Why the room closes the socket.
        reason: String,
        /// Whether the same participant may dial again.
        retryable: bool,
    },
}

impl ServerMsg {
    /// The bytes of one frame.
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Decode one frame; an unknown tag or shape is a protocol error, not a guess.
    pub fn decode(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }
}

/// Anything that can go wrong on the wire. It never carries the token.
#[derive(Clone, Debug, PartialEq)]
pub enum WireError {
    /// The frame is not one this protocol defines.
    Protocol(String),
    /// The host refused the identity.
    Auth(AuthError),
    /// The caller used the socket out of order.
    State(&'static str),
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::Protocol(message) => write!(f, "protocol error: {message}"),
            WireError::Auth(error) => write!(f, "{}: {}", error.code, error.message),
            WireError::State(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for WireError {}

impl From<serde_json::Error> for WireError {
    fn from(error: serde_json::Error) -> Self {
        WireError::Protocol(format!("cannot decode the frame: {error}"))
    }
}

impl From<AuthError> for WireError {
    fn from(error: AuthError) -> Self {
        WireError::Auth(error)
    }
}
