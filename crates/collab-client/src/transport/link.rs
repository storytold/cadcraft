//! The byte link a socket transport is driven by: RFC 6455 over `std::net` on native, and an
//! in-memory pipe in the conformance tests.

/// What a socket tells its owner. `Open` is the moment the first auth frame may be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    /// The connection is established and the handshake (if any) is done.
    Open,
    /// One complete message from the room.
    Bytes(Vec<u8>),
    /// The socket is gone; `retryable` says whether dialling again may help.
    Closed {
        /// Why the link closed, for the status bar.
        reason: String,
    },
}

/// Why a link call failed. The token and the url's query string never appear here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// The url is not an endpoint this link can dial (`wss://` is TLS termination, which the
    /// host's link owns).
    Url(String),
    /// The connection could not be established or the socket is gone.
    Io(String),
    /// The caller asked to send on a closed link.
    Closed,
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::Url(message) => write!(f, "unsupported url: {message}"),
            LinkError::Io(message) => write!(f, "socket error: {message}"),
            LinkError::Closed => f.write_str("the link is closed"),
        }
    }
}

impl std::error::Error for LinkError {}

/// A duplex byte link. `send` queues or writes one complete message; `poll` returns the next
/// event without blocking; `close` ends the socket.
pub trait Link: Send + 'static {
    /// Write one complete message. On [`LinkError`] nothing is sent.
    fn send(&mut self, bytes: Vec<u8>) -> Result<(), LinkError>;

    /// The next event, or `None` when the poll window elapsed without one.
    fn poll(&mut self) -> Option<LinkEvent>;

    /// End the socket; events already queued stay readable.
    fn close(&mut self);
}
