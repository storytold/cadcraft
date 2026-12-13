//! The cabinet's HTTP surface: health, version and a join token.
//!
//! The cabinet owns the service token and the ACL, the app only needs a room to join: this module
//! answers those three questions over a plain [`Listener`] or the [`TlsListener`](crate::TlsListener)
//! the host terminates. Routing, request parsing and the response bytes are here, so every host
//! serves the same JSON under the contract version in [`CONTRACT_VERSION`]. `GET /metrics` is the
//! same surface: a Prometheus text scrape, no token, before any WebSocket upgrade; its body is the
//! [`Metrics`] snapshot of the counters the host wired, never a drawing or a credential.
//!
//! What the host still owns is the answer: a [`Cabinet`] decides when a service token may mint a
//! join token and what the room's health is. Nothing here dials, signs or keeps a secret.
//!
//! ```
//! use cadcraft_collab_server::{Cabinet, Health, JoinToken, TokenRefusal, Request, Version, route};
//!
//! struct Host;
//! impl Cabinet for Host {
//!     fn health(&self) -> Health { Health { sequence: 7, version: 7, sessions: 2 } }
//!     fn version(&self) -> Version { Version { server: "0.22.0", contract: "1" } }
//!     fn join_token(&self, service: &str, session: &str) -> Result<JoinToken, TokenRefusal> {
//!         if service != "cabinet-service" { return Err(TokenRefusal::unauthorized()); }
//!         Ok(JoinToken { token: format!("{session}:editor"), expires_at_ms: 1_000 })
//!     }
//! }
//!
//! let request = Request::parse(b"GET /healthz HTTP/1.1\r\nHost: cad\r\n\r\n").expect("a request");
//! let response = route(&Host, &request);
//! assert_eq!(response.status, 200);
//! assert!(String::from_utf8(response.body).expect("json").contains("\"sessions\":2"));
//! ```

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, ToSocketAddrs};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::metrics::{Counters, Metrics};

/// The cabinet contract this endpoint speaks (`INTEGRATION.md` §4: contract `"1"`).
pub const CONTRACT_VERSION: &str = "1";

/// The most a request head may take. A larger one is refused with `431`, not read to the end.
pub const MAX_HEAD: usize = 8 * 1024;

/// How many connections a metered listener serves at once; beyond it a connection is refused with
/// `503` and counted. A host that needs more sets its own [`Limits`].
pub const DEFAULT_MAX_CONNECTIONS: usize = 64;

/// What a host reports about the room it serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Health {
    /// The durable sequence: the last change set accepted by the store.
    pub sequence: u64,
    /// The version the authoritative drawing shows.
    pub version: u64,
    /// How many windows are present in the room.
    pub sessions: usize,
}

/// The server and contract versions a host advertises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    /// The build serving the room.
    pub server: &'static str,
    /// [`CONTRACT_VERSION`], so the cabinet can refuse a build it does not know.
    pub contract: &'static str,
}

/// The credential an app presents when it joins a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinToken {
    /// The opaque token the app sends with its first frame.
    pub token: String,
    /// When the token stops being accepted, in milliseconds since the Unix epoch.
    pub expires_at_ms: u64,
}

/// A refusal from the host, already carrying the HTTP status it deserves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenRefusal {
    /// The status the cabinet reads, `401` or `403` for a refused token.
    pub status: u16,
    /// The sentence that goes into the JSON body.
    pub message: String,
}

impl TokenRefusal {
    /// The request carried no bearer token.
    pub fn unauthorized() -> Self {
        TokenRefusal { status: 401, message: "the cabinet's service token is required".into() }
    }

    /// The bearer token is not a token this host accepts.
    pub fn forbidden(message: impl Into<String>) -> Self {
        TokenRefusal { status: 403, message: message.into() }
    }
}

/// What the host answers behind the endpoint. The cabinet's ACL and token rules stay here.
pub trait Cabinet {
    /// The room's health.
    fn health(&self) -> Health;
    /// The versions the endpoint advertises.
    fn version(&self) -> Version;
    /// Mint a join token for `session` after checking the cabinet's `service` token.
    fn join_token(&self, service: &str, session: &str) -> Result<JoinToken, TokenRefusal>;
    /// What `GET /metrics` publishes. A host that wired no [`Counters`] answers zeros: the scrape
    /// stays well-formed and never carries a drawing or a token.
    fn metrics(&self) -> Metrics {
        Metrics::default()
    }
}

/// Which HTTP method a request used. The endpoint serves only these two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Read a status.
    Get,
    /// Ask the host to mint a token.
    Post,
}

/// A parsed request head: the method, the path and the bearer token when one was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// The method.
    pub method: Method,
    /// The path as sent, query string included.
    pub path: String,
    /// `Authorization: Bearer <token>`, when present.
    pub bearer: Option<String>,
}

/// Why a request head could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    /// The first line is not `METHOD PATH HTTP/1.x`.
    #[error("the request line is not `METHOD PATH HTTP/1.x`")]
    Line,
    /// The method is not served; the head is not a request this endpoint speaks.
    #[error("the method `{0}` is not served")]
    Method(String),
}

impl Request {
    /// Parse a request head: the request line and the headers, up to the empty line.
    pub fn parse(head: &[u8]) -> Result<Self, RequestError> {
        let text = std::str::from_utf8(head).map_err(|_| RequestError::Line)?;
        let mut lines = text.split("\r\n");
        let (method, path, version) = Self::line(lines.next().ok_or(RequestError::Line)?)?;
        if !version.starts_with("HTTP/1.") {
            return Err(RequestError::Line);
        }
        let mut bearer = None;
        for line in lines {
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("authorization")
            {
                bearer = bearer_token(value);
            }
        }
        Ok(Request { method, path, bearer })
    }

    fn line(line: &str) -> Result<(Method, String, &str), RequestError> {
        let mut parts = line.split(' ');
        let method = match parts.next().ok_or(RequestError::Line)? {
            "GET" => Method::Get,
            "POST" => Method::Post,
            other => return Err(RequestError::Method(other.to_owned())),
        };
        let path = parts.next().ok_or(RequestError::Line)?.to_owned();
        let version = parts.next().ok_or(RequestError::Line)?;
        if parts.next().is_some() {
            return Err(RequestError::Line);
        }
        Ok((method, path, version))
    }
}

/// The bearer value of an `Authorization` header, if the scheme is `Bearer`.
fn bearer_token(value: &str) -> Option<String> {
    let (scheme, token) = value.trim().split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim().to_owned())
}

/// One answer, ready to write to the socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    /// The HTTP status.
    pub status: u16,
    /// The media type of [`Response::body`].
    pub content_type: &'static str,
    /// The body bytes.
    pub body: Vec<u8>,
}

impl Response {
    /// A JSON response with `status`.
    pub fn json(status: u16, body: Value) -> Self {
        Response { status, content_type: "application/json", body: serde_json::to_vec(&body).unwrap_or_default() }
    }

    /// A Prometheus text response with `status`.
    pub fn text(status: u16, body: String) -> Self {
        Response { status, content_type: "text/plain; version=0.0.4", body: body.into_bytes() }
    }
}

/// Route one parsed request to the host, without touching a socket.
pub fn route<C: Cabinet>(cabinet: &C, request: &Request) -> Response {
    let path = request.path.split('?').next().unwrap_or("");
    match (request.method, path) {
        (Method::Get, "/healthz") => Response::json(200, health_json(cabinet.health())),
        (Method::Get, "/v1/version") => Response::json(200, version_json(cabinet.version())),
        (Method::Get, "/metrics") => Response::text(200, cabinet.metrics().render()),
        (Method::Post, route) => token_response(cabinet, request.bearer.as_deref(), route),
        _ => not_found(path),
    }
}

fn health_json(health: Health) -> Value {
    json!({ "status": "ok", "sequence": health.sequence, "version": health.version, "sessions": health.sessions })
}

fn version_json(version: Version) -> Value {
    json!({ "server": version.server, "contract": version.contract })
}

fn token_response<C: Cabinet>(cabinet: &C, bearer: Option<&str>, path: &str) -> Response {
    let session = path.strip_prefix("/v1/sessions/").and_then(|rest| rest.strip_suffix("/join-token"));
    let Some(session) = session else {
        return not_found(path);
    };
    let Some(service) = bearer else {
        return Response::json(401, json!({ "error": TokenRefusal::unauthorized().message }));
    };
    match cabinet.join_token(service, session) {
        Ok(token) => Response::json(200, json!({ "token": token.token, "expiresAt": token.expires_at_ms })),
        Err(refusal) => Response::json(refusal.status, json!({ "error": refusal.message })),
    }
}

fn not_found(path: &str) -> Response {
    Response::json(404, json!({ "error": format!("`{path}` is not served") }))
}

/// Answer one connection: read the head, route it and write the response. A request that does not
/// parse is a `400`; a head above [`MAX_HEAD`] is a `431`; an empty one is a client that left.
pub fn serve_one<C: Cabinet, S: Read + Write>(cabinet: &C, stream: S) -> io::Result<()> {
    serve_metered(cabinet, stream, None)
}

pub(crate) fn serve_metered<C: Cabinet, S: Read + Write>(cabinet: &C, mut stream: S, counters: Option<&Counters>) -> io::Result<()> {
    let head = match read_head(&mut stream)? {
        ReadHead::Closed => return Ok(()),
        ReadHead::Oversize => {
            return write_response(&mut stream, &Response::json(431, json!({ "error": "the request head is too large" })));
        }
        ReadHead::Head(head) => head,
    };
    let response = match Request::parse(&head) {
        Ok(request) => {
            let response = route(cabinet, &request);
            if let Some(counters) = counters
                && refused_ticket(&request, &response)
            {
                counters.ticket_refused();
            }
            response
        }
        Err(error) => Response::json(400, json!({ "error": error.to_string() })),
    };
    write_response(&mut stream, &response)
}

/// Whether the answer refused a join token the cabinet was asked for.
fn refused_ticket(request: &Request, response: &Response) -> bool {
    matches!(response.status, 401 | 403) && request.path.starts_with("/v1/sessions/") && request.path.contains("/join-token")
}

pub(crate) enum ReadHead {
    Head(Vec<u8>),
    Closed,
    Oversize,
}

pub(crate) fn read_head<S: Read>(stream: &mut S) -> io::Result<ReadHead> {
    let mut head = Vec::with_capacity(1024);
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return Ok(if head.is_empty() { ReadHead::Closed } else { ReadHead::Head(head) });
        }
        head.extend_from_slice(&buffer[..read]);
        if head.len() > MAX_HEAD {
            return Ok(ReadHead::Oversize);
        }
        if head.windows(4).any(|window| window == b"\r\n\r\n") {
            return Ok(ReadHead::Head(head));
        }
    }
}

fn write_response<S: Write>(stream: &mut S, response: &Response) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        response.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

/// Answer a connection the listener refused at its limit; the TLS listener uses the same bytes
/// after its handshake. The request head is read first: a refusal written over unread request
/// bytes can be lost to a reset when the socket closes.
pub(crate) fn refuse_over_limit<S: Read + Write>(stream: &mut S) -> io::Result<()> {
    let _ = read_head(stream);
    write_response(stream, &Response::json(503, json!({ "error": "the relay is at its connection limit" })))
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// A plain-TCP listener for hosts that terminate TLS in front of the process. [`TlsListener`]
/// (crate::TlsListener) is the same listener with the handshake in it.
pub struct Listener<C: Cabinet> {
    cabinet: Arc<C>,
    listener: TcpListener,
    counters: Option<Arc<Counters>>,
    limits: Limits,
}

/// The bounds a metered listener holds. A host that needs other values passes its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// How many connections the listener serves at once. A connection above it is answered with
    /// `503` and counted, not dropped.
    pub max_connections: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_connections: DEFAULT_MAX_CONNECTIONS }
    }
}

impl<C: Cabinet> Listener<C> {
    /// Listen on `addr` and answer with `cabinet`, counting nothing.
    pub fn bind(cabinet: C, addr: impl ToSocketAddrs) -> io::Result<Self> {
        Ok(Listener { cabinet: Arc::new(cabinet), listener: TcpListener::bind(addr)?, counters: None, limits: Limits::default() })
    }

    /// Listen and count into `counters`: peers, refused connections and refused tickets, under
    /// `limits`. The host hands the same counters to its [`Cabinet`] so `GET /metrics` publishes
    /// them.
    pub fn metered(cabinet: C, addr: impl ToSocketAddrs, counters: Arc<Counters>, limits: Limits) -> io::Result<Self> {
        Ok(Listener { cabinet: Arc::new(cabinet), listener: TcpListener::bind(addr)?, counters: Some(counters), limits })
    }

    /// The address the host reached: the port is resolved when it was `0`.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Accept and answer one connection, then return. The tests drive a single request through
    /// the same path `run` uses.
    pub fn accept_once(&self) -> io::Result<()> {
        let (stream, _) = self.listener.accept()?;
        self.serve(stream)
    }

    /// Answer one accepted socket, counting it as a peer and refusing it at the connection limit.
    pub fn serve(&self, mut stream: std::net::TcpStream) -> io::Result<()> {
        let Some(counters) = &self.counters else {
            return serve_one(self.cabinet.as_ref(), stream);
        };
        if counters.live_peers() >= self.limits.max_connections as u64 {
            counters.connection_refused();
            return refuse_over_limit(&mut stream);
        }
        let _peer = counters.peer();
        serve_metered(self.cabinet.as_ref(), stream, Some(counters))
    }

    /// Answer connections until the process stops. A refused connection is not fatal: the next
    /// one is accepted.
    pub fn run(&self) {
        loop {
            let _ = self.accept_once();
        }
    }
}
