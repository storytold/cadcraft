//! The client half of the cabinet's HTTP endpoint: mint a join token and use it as identity.
//!
//! The cabinet serves `POST /v1/sessions/{id}/join-token` beside `GET /healthz` and
//! `GET /v1/version` (see `cadcraft_collab_server`); a request that carries the cabinet's service
//! token is answered with `{ "token": "...", "expiresAt": <ms> }`, a refusal with `{ "error":
//! "..." }` and `401`, `403` or `404`. This module builds that request, parses that answer and
//! turns the ticket into the [`Auth`] the socket already sends: the join token is the identity the
//! relay resolves, and a ticket the cabinet minted for another session is simply not used here.
//!
//! The socket stays on the host's side of the seam: [`Cabinet::join_token`] dials the plain
//! listener (a host terminates TLS in front of it and the app's own link owns `wss://`), while
//! [`Cabinet::request_head`] and [`JoinTicket::parse`] let a host that owns its transport compose
//! the same exchange. Neither a token nor the endpoint's query string is ever formatted into an
//! error: [`Token`]'s `Debug` is redacted and [`CabinetError`] carries only status and the
//! cabinet's own sentence.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::transport::{Auth, Token};

/// How long one exchange with the cabinet may take: the head, the answer and the body.
pub const JOIN_TOKEN_WAIT: Duration = Duration::from_secs(5);

/// The most one answer from the cabinet may take. It is three fields of JSON; a larger one is a
/// different endpoint or a fault, not something this client should buffer.
pub const ANSWER_LIMIT: usize = 16 * 1024;

/// A token the cabinet minted for one session, with the moment it stops being accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinTicket {
    token: Token,
    expires_at_ms: u64,
}

impl JoinTicket {
    /// A ticket over an already minted token.
    pub fn new(token: Token, expires_at_ms: u64) -> Self {
        JoinTicket { token, expires_at_ms }
    }

    /// When the cabinet stops accepting the token, in milliseconds since the Unix epoch.
    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    /// The token itself, for a host that keeps it until it dials.
    pub fn token(&self) -> &Token {
        &self.token
    }

    /// The socket identity this ticket grants for `document`, or [`CabinetError::Expired`] when
    /// the cabinet's clock has already passed the token's own.
    ///
    /// The role and the subject are inside the opaque token and are resolved by the relay; this
    /// half only refuses a ticket it already knows is stale before a socket is dialled.
    pub fn auth(self, now_ms: u64, client_id: impl Into<String>, document: impl Into<String>) -> Result<Auth, CabinetError> {
        if now_ms >= self.expires_at_ms {
            return Err(CabinetError::Expired { expires_at_ms: self.expires_at_ms });
        }
        Ok(Auth::new(self.token, client_id, document))
    }

    /// Read one answer of the cabinet: `200` with `{token, expiresAt}`, or a refusal with
    /// `{error}`. Nothing here reads the clock; [`JoinTicket::auth`] is where a ticket expires.
    pub fn parse(status: u16, body: &[u8]) -> Result<Self, CabinetError> {
        let value: Value = serde_json::from_slice(body).map_err(|_| CabinetError::Protocol("the answer is not JSON".into()))?;
        if status != 200 {
            let message = value.get("error").and_then(Value::as_str).unwrap_or("the cabinet refused the request").to_owned();
            return Err(match status {
                401 | 403 | 404 => CabinetError::Refused { status, message },
                _ => CabinetError::Protocol(format!("the cabinet answered status {status}: {message}")),
            });
        }
        let token = value.get("token").and_then(Value::as_str).filter(|token| !token.is_empty());
        let expires_at_ms = value.get("expiresAt").and_then(Value::as_u64);
        match (token, expires_at_ms) {
            (Some(token), Some(expires_at_ms)) => Ok(JoinTicket { token: Token::new(token), expires_at_ms }),
            _ => Err(CabinetError::Protocol("the answer names no token or no expiry".into())),
        }
    }
}

/// The cabinet's endpoint and the service token it accepts.
///
/// `Debug` prints the URL and a redacted token, so a config dump never carries a credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cabinet {
    url: String,
    service: Token,
}

impl Cabinet {
    /// The cabinet at `url` (`http://host[:port][/prefix]`) and its service token.
    pub fn new(url: impl Into<String>, service: Token) -> Self {
        Cabinet { url: url.into(), service }
    }

    /// The request head that asks the cabinet for `session`'s join token.
    ///
    /// A host that owns its socket writes these bytes itself; [`Cabinet::join_token`] is the same
    /// head over a plain [`TcpStream`]. A session id or token that cannot travel in a path or a
    /// header is refused before it is formatted.
    pub fn request_head(&self, session: &str) -> Result<String, CabinetError> {
        let target = Target::parse(&self.url)?;
        let session = path_segment(session)?;
        let service = header_value(self.service.expose())?;
        let path = format!("{}/v1/sessions/{session}/join-token", target.prefix);
        Ok(format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {service}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            target.authority
        ))
    }

    /// Ask the cabinet for a join token for `session` over its plain listener.
    pub fn join_token(&self, session: &str) -> Result<JoinTicket, CabinetError> {
        let target = Target::parse(&self.url)?;
        let head = self.request_head(session)?;
        let mut stream = target.dial()?;
        stream.write_all(head.as_bytes()).map_err(|error| CabinetError::Io(error.to_string()))?;
        stream.flush().map_err(|error| CabinetError::Io(error.to_string()))?;
        let answer = read_answer(&mut stream)?;
        JoinTicket::parse(answer.status, &answer.body)
    }
}

/// Why the cabinet's endpoint did not yield a ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CabinetError {
    /// The URL is not a plain `http://host[:port][/prefix]` this client dials.
    Url(String),
    /// A caller-supplied value cannot travel in a request path or header.
    Request(String),
    /// The socket failed before an answer arrived.
    Io(String),
    /// The answer is not the cabinet's JSON under the contract.
    Protocol(String),
    /// The cabinet said no, with the sentence it put in `error`.
    Refused {
        /// The HTTP status, `401`, `403` or `404`.
        status: u16,
        /// The cabinet's own sentence.
        message: String,
    },
    /// The token's `expiresAt` is not ahead of this client's clock.
    Expired {
        /// The moment the cabinet stops accepting the token, in milliseconds.
        expires_at_ms: u64,
    },
}

impl std::fmt::Display for CabinetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CabinetError::Url(message) | CabinetError::Request(message) | CabinetError::Io(message) | CabinetError::Protocol(message) => {
                f.write_str(message)
            }
            CabinetError::Refused { status, message } => write!(f, "the cabinet refused the join token ({status}): {message}"),
            CabinetError::Expired { expires_at_ms } => write!(f, "the join token expired at {expires_at_ms} ms"),
        }
    }
}

impl std::error::Error for CabinetError {}

/// The current Unix time in milliseconds, the unit of `expiresAt`.
pub fn now_ms() -> u64 {
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis());
    u64::try_from(millis).unwrap_or(u64::MAX)
}

/// One parsed HTTP answer: the status and the body bytes.
struct Answer {
    status: u16,
    body: Vec<u8>,
}

/// Read one answer to its end. The request says `Connection: close`, so the cabinet closes the
/// socket after the body, and the read timeout bounds a cabinet that does not.
fn read_answer(stream: &mut TcpStream) -> Result<Answer, CabinetError> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let read = stream.read(&mut chunk).map_err(|error| CabinetError::Io(error.to_string()))?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.len() > ANSWER_LIMIT {
            return Err(CabinetError::Protocol("the cabinet's answer is larger than one contract answer".into()));
        }
    }
    let split =
        bytes.windows(4).position(|window| window == b"\r\n\r\n").ok_or_else(|| CabinetError::Protocol("the cabinet sent no answer head".into()))?
            + 4;
    let status = status_of(&String::from_utf8_lossy(&bytes[..split]))?;
    Ok(Answer { status, body: bytes[split..].to_vec() })
}

fn status_of(head: &str) -> Result<u16, CabinetError> {
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|status| status.parse::<u16>().ok())
        .filter(|status| (100..600).contains(status));
    status.ok_or_else(|| CabinetError::Protocol("the answer has no HTTP status".into()))
}

/// The scheme, host, port and path prefix of the cabinet's listener.
struct Target {
    host: String,
    port: u16,
    prefix: String,
    /// The `Host` header: host and port, bracketed when the host is IPv6.
    authority: String,
}

impl Target {
    fn parse(url: &str) -> Result<Self, CabinetError> {
        let rest = url
            .strip_prefix("http://")
            .ok_or_else(|| CabinetError::Url("only a plain http:// endpoint is dialled here; TLS termination is the host's".into()))?;
        if rest.contains('@') || rest.contains('?') || rest.contains('#') {
            return Err(CabinetError::Url("the endpoint carries credentials or a query; neither belongs in the cabinet's URL".into()));
        }
        let (authority, prefix) = match rest.find('/') {
            Some(index) => (&rest[..index], rest[index..].trim_end_matches('/')),
            None => (rest, ""),
        };
        let (host, port) = split_authority(authority)?;
        let authority = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
        Ok(Target { host: host.to_owned(), port, prefix: prefix.to_owned(), authority })
    }

    fn dial(&self) -> Result<TcpStream, CabinetError> {
        let addresses = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|error| CabinetError::Io(format!("the cabinet's host does not resolve: {error}")))?;
        let mut last = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, JOIN_TOKEN_WAIT) {
                Ok(stream) => {
                    let _ = stream.set_read_timeout(Some(JOIN_TOKEN_WAIT));
                    let _ = stream.set_write_timeout(Some(JOIN_TOKEN_WAIT));
                    return Ok(stream);
                }
                Err(error) => last = Some(error),
            }
        }
        let reason = last.map_or_else(|| "the cabinet's host has no address".to_owned(), |error| error.to_string());
        Err(CabinetError::Io(format!("the cabinet could not be reached: {reason}")))
    }
}

fn split_authority(authority: &str) -> Result<(&str, u16), CabinetError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']').ok_or_else(|| CabinetError::Url("the IPv6 host is not closed".into()))?;
        let port = match after.strip_prefix(':') {
            Some(port) => parse_port(port)?,
            None if after.is_empty() => 80,
            None => return Err(CabinetError::Url("the endpoint has trailing characters after its host".into())),
        };
        return Ok((host, port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => {
            if host.is_empty() {
                return Err(CabinetError::Url("the endpoint's host is empty".into()));
            }
            Ok((host, parse_port(port)?))
        }
        None if authority.is_empty() => Err(CabinetError::Url("the endpoint's host is empty".into())),
        None => Ok((authority, 80)),
    }
}

fn parse_port(port: &str) -> Result<u16, CabinetError> {
    port.parse::<u16>().map_err(|_| CabinetError::Url("the endpoint's port is not a number".into()))
}

fn path_segment(session: &str) -> Result<&str, CabinetError> {
    let characters = session.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'));
    let valid = !session.is_empty() && session != "." && session != ".." && characters;
    if valid { Ok(session) } else { Err(CabinetError::Request("the session id is not one path segment".into())) }
}

fn header_value(service: &str) -> Result<&str, CabinetError> {
    let valid = !service.is_empty() && service.chars().all(|c| !c.is_control() && c != ' ');
    if valid { Ok(service) } else { Err(CabinetError::Request("the service token cannot travel in a header".into())) }
}
