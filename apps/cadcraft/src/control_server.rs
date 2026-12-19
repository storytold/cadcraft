//! Loopback JSON-lines control server: one request per line, one reply per line.
//! It keeps clients inside no folders, so `cadcraft-cli mcp --connect` doesn't use it: that takes
//! only the window's agent server, which keeps agents to its agent folders.
//!
//! The server only reads requests: a line that is not a JSON object with a string `method` (an
//! HTTP request line, a stray `nc`, binary data) gets one error reply and the connection is
//! closed, so nothing sent after it runs. Every resource a client can hold is bounded
//! ([`Limits`]): simultaneous connections, request line length (shorter until a request on the
//! connection has carried the token), queued requests, how long a connection may stay open before
//! it has shown the token, and how long a socket may sit idle or blocked on a write.
//!
//! A `hello` with a nonce is answered before the token check with a proof that the server holds
//! the token ([`cadcraft_mcp::control_token::server_proof`]), so a client can tell the app from
//! another program on the port before it sends anything else (#1925).

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

use cadcraft_ui_egui::ControlRequest;
use serde_json::{Value, json};

/// Resource bounds for the control server.
#[derive(Clone, Copy, Debug)]
struct Limits {
    /// Connections served at once; more get an error line and are closed.
    max_clients: usize,
    /// Longest request line in bytes (newline excluded); a longer one closes the connection.
    max_line: usize,
    /// Longest request line until a request on the connection has carried the right token; a
    /// longer one closes the connection (#1925).
    preauth_line: usize,
    /// Request-line bytes buffered at once across all connections; a request that would pass it
    /// is refused with an error reply.
    total_bytes: usize,
    /// Requests waiting for the app at once; more are answered `busy`.
    queue: usize,
    /// How long a connection may stay open before a request on it has carried the right token; it
    /// is closed then, so peers without the token can't hold the connection slots (#1925).
    preauth_time: Duration,
    /// How long a connection may go without sending a byte before it is closed.
    idle_timeout: Duration,
    /// How long a reply write may block before the connection is closed.
    write_timeout: Duration,
    /// How long a request waits for the app's answer.
    reply_timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_clients: 16,
            // Generous, so requests that carry whole drawings or images as base64 still fit.
            max_line: 256 * 1024 * 1024,
            preauth_line: cadcraft_mcp::control_token::MAX_UNAUTHENTICATED_LINE,
            // Room for one maximal request plus smaller ones, not `max_clients` maximal ones.
            total_bytes: 512 * 1024 * 1024,
            queue: 64,
            preauth_time: cadcraft_mcp::control_token::MAX_UNAUTHENTICATED_TIME,
            idle_timeout: Duration::from_secs(600),
            write_timeout: Duration::from_secs(30),
            reply_timeout: Duration::from_secs(60),
        }
    }
}

/// Start the loopback server with a fresh session token and a bounded request queue.
/// Binding or token-issuance failure returns a disconnected receiver.
pub fn start(port: u16, ctx: egui::Context) -> Receiver<ControlRequest> {
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => {
            // Loopback TCP cannot tell local users apart, so issue an unguessable per-session
            // token in an owner-only file and require it on every request (CWE-306). A client
            // (the MCP bridge) reads it from the file, which needs the desktop user's filesystem
            // access; another local account cannot.
            let token = match cadcraft_mcp::control_token::issue(port) {
                Ok(t) => Arc::new(t),
                Err(e) => {
                    log::error!("control server not started: could not write the control token: {e}");
                    return sync_channel::<ControlRequest>(0).1;
                }
            };
            if let Ok(path) = cadcraft_mcp::control_token::token_path(port) {
                log::info!("control server listening on 127.0.0.1:{port} (token in {})", path.display());
            }
            serve_listener(l, Limits::default(), ctx, token)
        }
        Err(e) => {
            log::error!("control server failed to bind 127.0.0.1:{port}: {e}");
            sync_channel::<ControlRequest>(0).1
        }
    }
}

/// How long the accepting thread waits after a failed accept. Accepting can keep failing, for
/// example while the process has no file descriptors left, and retrying at once would keep a
/// core busy until it recovers.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// The connections `incoming` accepts, calling `wait` after each failed accept.
fn accepted<T>(incoming: impl Iterator<Item = std::io::Result<T>>, mut wait: impl FnMut()) -> impl Iterator<Item = T> {
    incoming.filter_map(move |stream| stream.map_err(|_| wait()).ok())
}

/// Accept connections on `listener` under `limits`; requests arrive on the returned receiver.
fn serve_listener(listener: TcpListener, limits: Limits, ctx: egui::Context, token: Arc<String>) -> Receiver<ControlRequest> {
    let (tx, rx) = sync_channel::<ControlRequest>(limits.queue.max(1));
    std::thread::spawn(move || accept_loop(listener, tx, ctx, limits, token));
    rx
}

/// A connection's place among [`Limits::max_clients`], given back when the connection ends (also
/// when its thread can't be started, or panics).
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Accept clients within the connection limit and give each worker the same session token.
fn accept_loop(listener: TcpListener, tx: SyncSender<ControlRequest>, ctx: egui::Context, limits: Limits, token: Arc<String>) {
    let open = Arc::new(AtomicUsize::new(0));
    let budget = Budget::new(limits.total_bytes);
    for mut stream in accepted(listener.incoming(), || std::thread::sleep(ACCEPT_RETRY)) {
        let _ = stream.set_write_timeout(Some(limits.write_timeout));
        if open.fetch_add(1, Ordering::SeqCst) >= limits.max_clients {
            open.fetch_sub(1, Ordering::SeqCst);
            let _ = writeln!(stream, "{}", json!({"ok": false, "error": "too many control connections"}));
            continue;
        }
        let slot = Slot(Arc::clone(&open));
        let tx = tx.clone();
        let ctx = ctx.clone();
        let token = Arc::clone(&token);
        let budget = budget.clone();
        if let Err(e) = std::thread::Builder::new().spawn(move || {
            let _slot = slot;
            serve(stream, &tx, &ctx, limits, &token, budget);
        }) {
            log::warn!("control server: could not start a connection thread: {e}");
        }
    }
}

/// A total-bytes budget for request lines buffered across all connections, so
/// [`Limits::max_clients`] peers can't each hold a [`Limits::max_line`] line at once (#1925).
#[derive(Clone, Debug)]
struct Budget {
    used: Arc<AtomicUsize>,
    total: usize,
}

impl Budget {
    fn new(total: usize) -> Self {
        Self { used: Arc::new(AtomicUsize::new(0)), total }
    }

    /// Reserve `n` more bytes, or `false` (nothing reserved) when that would pass the total.
    fn reserve(&self, n: usize) -> bool {
        self.used.try_update(Ordering::SeqCst, Ordering::SeqCst, |u| u.checked_add(n).filter(|&t| t <= self.total)).is_ok()
    }
}

/// Bytes a connection holds from the [`Budget`] for its current request line; given back when the
/// next line starts or the connection ends.
struct Held {
    budget: Budget,
    bytes: usize,
}

impl Held {
    fn new(budget: Budget) -> Self {
        Self { budget, bytes: 0 }
    }

    fn release(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::SeqCst);
        self.bytes = 0;
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.release();
    }
}

/// Read one `\n`-terminated line of at most `max` bytes into `buf` (newline stripped), charging
/// the bytes buffered to `held`. `Ok(false)` at end of stream; `Err` when the line is too long,
/// the shared budget is used up, or the read fails.
fn read_bounded_line(reader: &mut impl BufRead, buf: &mut Vec<u8>, max: usize, held: &mut Held) -> Result<bool, String> {
    buf.clear();
    held.release();
    // A line is at most `max` bytes plus its newline; never buffer more than that.
    let cap = max.saturating_add(1);
    loop {
        let chunk = match reader.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(match e.kind() {
                    // The idle timeout ran out (Windows reports it as TimedOut, Unix as WouldBlock).
                    ErrorKind::TimedOut | ErrorKind::WouldBlock => "request line not completed in time; closing the connection".to_string(),
                    _ => e.to_string(),
                });
            }
        };
        if chunk.is_empty() {
            // End of stream: nothing read, or a last line without a newline.
            return Ok(!buf.is_empty());
        }
        let line_end = chunk.iter().position(|&b| b == b'\n').map(|i| i + 1);
        let n = line_end.unwrap_or(chunk.len()).min(cap.saturating_sub(buf.len()));
        buf.extend_from_slice(chunk.get(..n).unwrap_or(chunk));
        reader.consume(n);
        // The chunk is already buffered (a few KiB), so it is added before it is charged: a
        // refusal still leaves `buf` non-empty and the connection gets an error reply.
        if !held.budget.reserve(n) {
            return Err("too many large requests in flight; try again later".to_string());
        }
        held.bytes += n;
        if buf.last() == Some(&b'\n') {
            buf.pop();
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(true);
        }
        if buf.len() > max {
            return Err(format!("request line longer than {max} bytes; closing the connection"));
        }
    }
}

/// Longest request `id` (it is copied into the reply).
const MAX_ID_BYTES: usize = 4096;

/// One request line, parsed.
enum Line<'a> {
    Request {
        id: Value,
        method: String,
        /// Left as text until the token is checked: decoding it first would let an unauthenticated
        /// peer turn a flat array into many owned JSON values.
        params: Option<&'a serde_json::value::RawValue>,
        token: Option<String>,
    },
    Blank,
    /// Not a request: reply with this error and close the connection.
    Reject(String),
}

/// Parse a UTF-8 JSON request and its optional token, distinguishing blank lines from rejected input.
fn parse_line(bytes: &[u8]) -> Line<'_> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Line::Reject("not a control request (invalid UTF-8); closing the connection".into());
    };
    let text = text.trim();
    if text.is_empty() {
        return Line::Blank;
    }
    if is_http_request_line(text) {
        return Line::Reject("HTTP is not served here: this port takes JSON lines; closing the connection".into());
    }
    // Checked without building values; then only the object's own keys are read, each value kept as text.
    if let Err(e) = serde_json::from_str::<&serde_json::value::RawValue>(text) {
        return Line::Reject(format!("bad JSON ({e}); expected one JSON request object per line; closing the connection"));
    }
    let Ok(obj) = serde_json::from_str::<Fields<'_>>(text) else {
        return Line::Reject("not a control request (expected a JSON object); closing the connection".into());
    };
    // `method` and `token` are decoded as strings only (anything else is no string); `id` is echoed back
    // in replies, so it is decoded but bounded.
    let string = |v: Option<&serde_json::value::RawValue>| v.and_then(|r| serde_json::from_str::<String>(r.get()).ok());
    let Some(method) = string(obj.method) else {
        return Line::Reject("not a control request (missing string `method`); closing the connection".into());
    };
    let id = match obj.id {
        None => Value::Null,
        Some(r) if r.get().len() <= MAX_ID_BYTES => match serde_json::from_str(r.get()) {
            Ok(v) => v,
            Err(e) => return Line::Reject(format!("bad `id` ({e}); closing the connection")),
        },
        Some(_) => return Line::Reject(format!("`id` is longer than {MAX_ID_BYTES} bytes; closing the connection")),
    };
    Line::Request { id, method, params: obj.params, token: string(obj.token) }
}

/// The request object's own keys, each value kept as JSON text. Other keys are skipped without
/// being stored: collecting them (in a map) would let an unauthenticated peer turn a line of many
/// short distinct keys into many owned strings and map nodes. A repeated key takes the last value.
#[derive(Default)]
struct Fields<'a> {
    id: Option<&'a serde_json::value::RawValue>,
    method: Option<&'a serde_json::value::RawValue>,
    params: Option<&'a serde_json::value::RawValue>,
    token: Option<&'a serde_json::value::RawValue>,
}

impl<'de> serde::Deserialize<'de> for Fields<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(field_identifier, rename_all = "lowercase")]
        enum Key {
            Id,
            Method,
            Params,
            Token,
            #[serde(other)]
            Other,
        }
        struct Object;
        impl<'de> serde::de::Visitor<'de> for Object {
            type Value = Fields<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fields = Fields::default();
                while let Some(key) = map.next_key::<Key>()? {
                    let slot = match key {
                        Key::Id => &mut fields.id,
                        Key::Method => &mut fields.method,
                        Key::Params => &mut fields.params,
                        Key::Token => &mut fields.token,
                        Key::Other => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                            continue;
                        }
                    };
                    *slot = Some(map.next_value()?);
                }
                Ok(fields)
            }
        }
        d.deserialize_map(Object)
    }
}

/// An HTTP/1 request line (`POST / HTTP/1.1`) or the HTTP/2 preface (`PRI * HTTP/2.0`).
fn is_http_request_line(text: &str) -> bool {
    const METHODS: [&str; 10] = ["GET", "HEAD", "POST", "PUT", "DELETE", "CONNECT", "OPTIONS", "TRACE", "PATCH", "PRI"];
    text.split_once(' ').is_some_and(|(method, _)| METHODS.contains(&method))
        || text.rsplit_once(' ').is_some_and(|(_, version)| version.starts_with("HTTP/"))
}

/// The method a client sends, before any request with the token, to have the server prove it holds
/// the token.
const HELLO: &str = "hello";

/// `hello`'s parameters.
#[derive(serde::Deserialize)]
struct HelloParams {
    nonce: String,
}

/// The proof answering a `hello` with `params`, or the error that closes the connection.
fn hello_proof(params: Option<&serde_json::value::RawValue>, token: &str) -> Result<String, String> {
    let nonce = params.and_then(|p| serde_json::from_str::<HelloParams>(p.get()).ok()).map(|p| p.nonce).unwrap_or_default();
    if !cadcraft_mcp::control_token::valid_nonce(&nonce) {
        let digits = &cadcraft_mcp::control_token::NONCE_DIGITS;
        return Err(format!("`hello` needs a `nonce` of {} to {} hexadecimal digits; closing the connection", digits.start(), digits.end()));
    }
    Ok(cadcraft_mcp::control_token::server_proof(token, &nonce))
}

/// A connection's read side. Until `until` (the end of [`Limits::preauth_time`]), each read waits
/// at most until then, however the bytes trickle in; after it, reads fail as timed out.
struct Timed {
    stream: TcpStream,
    idle: Duration,
    until: Option<Instant>,
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(until) = self.until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::Error::new(ErrorKind::TimedOut, "no request with the control token in time"));
            }
            self.stream.set_read_timeout(Some(left.min(self.idle)))?;
        }
        self.stream.read(buf)
    }
}

/// A connection's write side. While `until` is `Some` (the connection has not shown the token), each
/// write waits at most the time left before it, however much of the reply has gone, so a peer that
/// stops reading can't hold the connection past `preauth_time`; otherwise each write waits
/// `write_timeout`.
struct Replies<'a> {
    out: &'a mut TcpStream,
    until: Option<Instant>,
    write_timeout: Duration,
}

impl Write for Replies<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let wait = match self.until {
            Some(until) => until.saturating_duration_since(Instant::now()).min(self.write_timeout),
            None => self.write_timeout,
        };
        if wait.is_zero() {
            return Err(std::io::Error::new(ErrorKind::TimedOut, "no time left to reply before the control token is due"));
        }
        self.out.set_write_timeout(Some(wait))?;
        self.out.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

/// Serve bounded JSON lines, authenticating each request before enqueueing it for the UI.
/// Invalid credentials close the connection; queue and reply limits report whether a request ran.
fn serve(stream: TcpStream, tx: &SyncSender<ControlRequest>, ctx: &egui::Context, limits: Limits, token: &str, budget: Budget) {
    if stream.set_read_timeout(Some(limits.idle_timeout)).is_err() || stream.set_write_timeout(Some(limits.write_timeout)).is_err() {
        return;
    }
    let read = match stream.try_clone() {
        Ok(read) => read,
        Err(e) => {
            log::warn!("control server: could not clone the connection: {e}");
            return;
        }
    };
    let mut out = stream;
    let mut until = Instant::now().checked_add(limits.preauth_time);
    let mut reader = BufReader::new(Timed { stream: read, idle: limits.idle_timeout, until });
    let mut buf = Vec::new();
    let mut held = Held::new(budget);
    // The token is checked only after the whole line is read, so until a request here has carried
    // it a line is kept short: a peer without it can't make the app buffer `max_line` (#1925).
    let mut authenticated = false;
    loop {
        let max = if authenticated { limits.max_line } else { limits.preauth_line.min(limits.max_line) };
        let reject = match read_bounded_line(&mut reader, &mut buf, max, &mut held) {
            Ok(false) => break,
            // Nothing of a line arrived (idle timeout, or the peer is gone): close without a word.
            // A line nobody asked for would be read as the reply to the client's next request.
            Err(_) if buf.is_empty() => break,
            // Only an overlong line leaves more than `max` bytes buffered.
            Err(_) if !authenticated && buf.len() > max => format!(
                "request line longer than {max} bytes before a request with the control token on this connection; \
                 send a short request with the token (such as `ping`) first; closing the connection"
            ),
            Err(e) => e,
            Ok(true) => match parse_line(&buf) {
                Line::Blank => continue,
                Line::Reject(e) => e,
                // Answered without the token and without authenticating the connection: the proof
                // shows the token is known here, not that the peer knows it.
                Line::Request { id, method, params, .. } if method == HELLO => match hello_proof(params, token) {
                    Ok(proof) => {
                        let reply = json!({"id": id, "ok": true, "result": {"proof": proof}});
                        if writeln!(Replies { out: &mut out, until, write_timeout: limits.write_timeout }, "{reply}").is_err() {
                            break;
                        }
                        continue;
                    }
                    Err(e) => e,
                },
                Line::Request { id, method, params, token: given } => {
                    // Authenticate the peer before dispatching: loopback TCP does not identify the
                    // OS user, so only a client holding the owner-only session token may drive the
                    // desktop user's commands (CWE-306).
                    if !given.map(|g| cadcraft_mcp::control_token::matches(token, &g)).unwrap_or(false) {
                        let mut r = json!({"ok": false, "error": "unauthorized: missing or invalid control token", "state": "not-run"});
                        if let Some(o) = r.as_object_mut() {
                            o.insert("id".into(), id);
                        }
                        let _ = writeln!(Replies { out: &mut out, until, write_timeout: limits.write_timeout }, "{r}");
                        break;
                    }
                    if !authenticated {
                        authenticated = true;
                        until = None;
                        let timed = reader.get_mut();
                        timed.until = None;
                        if timed.stream.set_read_timeout(Some(limits.idle_timeout)).is_err() {
                            break;
                        }
                    }
                    // Absent `params` is `{}`; ones that cannot be decoded (an unpaired surrogate escape) are an
                    // error, not a request run with defaults.
                    let params = match params.map(|r| serde_json::from_str::<Value>(r.get())) {
                        None => json!({}),
                        Some(Ok(v)) => v,
                        Some(Err(e)) => {
                            let reply = json!({"ok": false, "error": format!("bad params ({e}); closing the connection"), "id": id});
                            let _ = writeln!(Replies { out: &mut out, until, write_timeout: limits.write_timeout }, "{reply}");
                            break;
                        }
                    };
                    let (req, pending) = ControlRequest::new(method, params);
                    let mut r = match tx.try_send(req) {
                        Ok(()) => {
                            ctx.request_repaint();
                            // On timeout the request is cancelled if the app hasn't started it, and
                            // the reply's `state` says whether it can still have run.
                            pending.wait(limits.reply_timeout)
                        }
                        Err(TrySendError::Full(_)) => json!({"ok": false, "error": "busy: too many queued requests", "state": "not-run"}),
                        Err(TrySendError::Disconnected(_)) => break,
                    };
                    if let Some(o) = r.as_object_mut() {
                        o.insert("id".into(), id);
                    }
                    if writeln!(Replies { out: &mut out, until, write_timeout: limits.write_timeout }, "{r}").is_err() {
                        break;
                    }
                    continue;
                }
            },
        };
        // The connection closes either way; a peer that can't read the reason loses nothing.
        let _ = writeln!(Replies { out: &mut out, until, write_timeout: limits.write_timeout }, "{}", json!({"ok": false, "error": reject}));
        break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// A failed accept is followed by a wait before the next one, so a listener that keeps
    /// failing does not spin, and the connections around the failures still come through.
    #[test]
    fn a_failed_accept_waits_before_the_next() {
        let failed = || Err(std::io::Error::other("no file descriptors left"));
        let incoming = vec![failed(), Ok(1), failed(), failed(), Ok(2)];
        let mut waits = 0;
        let connections: Vec<i32> = super::accepted(incoming.into_iter(), || waits += 1).collect();
        assert_eq!(connections, [1, 2]);
        assert_eq!(waits, 3, "one wait per failed accept");
    }

    #[test]
    fn lines_are_read_up_to_the_limit() {
        let mut buf = Vec::new();
        let mut input: &[u8] = b"aaaaaaaaaa\nbb\r\ncc";
        assert_eq!(read_bounded_line(&mut input, &mut buf, 10, &mut held()), Ok(true));
        assert_eq!(buf, b"aaaaaaaaaa", "a line exactly at the limit is accepted");
        assert_eq!(read_bounded_line(&mut input, &mut buf, 10, &mut held()), Ok(true));
        assert_eq!(buf, b"bb", "CRLF is stripped");
        assert_eq!(read_bounded_line(&mut input, &mut buf, 10, &mut held()), Ok(true));
        assert_eq!(buf, b"cc", "a last line without a newline is still read");
        assert_eq!(read_bounded_line(&mut input, &mut buf, 10, &mut held()), Ok(false), "then end of stream");
    }

    #[test]
    fn an_overlong_line_is_refused_without_reading_the_rest() {
        let mut buf = Vec::new();
        let long = [b'x'; 100];
        let mut input: &[u8] = &long;
        assert!(read_bounded_line(&mut input, &mut buf, 10, &mut held()).is_err());
        assert!(buf.len() <= 11, "at most limit + 1 bytes are buffered, got {}", buf.len());
        assert_eq!(input.len(), 100 - 11, "the rest of the line is left unread");
    }

    /// The parameters stay text until the token is checked, and a request decodes as before.
    #[test]
    fn params_are_decoded_only_as_text_by_the_parser() {
        let line = br#"{"id":7,"method":"m","token":"t","params":[1,2,{"a":[3]}],"extra":null}"#;
        let Line::Request { id, method, params, token } = parse_line(line) else { panic!("a request") };
        assert_eq!((id, method.as_str(), token.as_deref()), (json!(7), "m", Some("t")));
        assert_eq!(params.map(|p| p.get()), Some(r#"[1,2,{"a":[3]}]"#));
        assert!(matches!(parse_line(b"[1,2,3]"), Line::Reject(e) if e.contains("expected a JSON object")));
        assert!(matches!(parse_line(b"{\"method\":"), Line::Reject(e) if e.contains("bad JSON")));
        assert!(matches!(parse_line(br#"{"id":[1],"method":5}"#), Line::Reject(e) if e.contains("missing string `method`")));
        let long_id = format!(r#"{{"id":"{}","method":"m"}}"#, "x".repeat(MAX_ID_BYTES));
        assert!(matches!(parse_line(long_id.as_bytes()), Line::Reject(e) if e.contains("`id` is longer")));
        assert!(matches!(parse_line(br#"{"id":"\ud800","method":"m"}"#), Line::Reject(e) if e.contains("bad `id`")));
        assert!(matches!(parse_line(br#"{"id":1}"#), Line::Reject(e) if e.contains("missing string `method`")));
    }

    /// Keys other than the request's own are skipped, not kept, however many there are; a repeated
    /// key still takes the last value, and an escaped key name is the same key.
    #[test]
    fn unknown_keys_are_skipped_and_the_last_repeated_key_wins() {
        let mut line = String::from(r#"{"method":"first","#);
        for i in 0..100_000 {
            line.push_str(&format!(r#""k{i}":{i},"#));
        }
        line.push_str(r#""method":"m","params":{"a":1},"params":[2],"token":"t"}"#);
        let Line::Request { id, method, params, token } = parse_line(line.as_bytes()) else { panic!("a request") };
        assert_eq!((id, method.as_str(), token.as_deref()), (Value::Null, "m", Some("t")));
        assert_eq!(params.map(|p| p.get()), Some("[2]"));
    }

    fn held() -> Held {
        Held::new(Budget::new(usize::MAX))
    }

    fn short() -> Limits {
        Limits {
            queue: 1,
            idle_timeout: Duration::from_millis(300),
            write_timeout: Duration::from_millis(300),
            reply_timeout: Duration::from_millis(300),
            ..Limits::default()
        }
    }

    /// A fixed token for tests; real tokens are random (see `cadcraft_mcp::control_token`).
    const TEST_TOKEN: &str = "test-control-token";

    /// The control server on a loopback port under `limits`; requests arrive on the receiver.
    fn serve_with(limits: Limits) -> (std::net::SocketAddr, Receiver<ControlRequest>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        (addr, serve_listener(listener, limits, egui::Context::default(), Arc::new(TEST_TOKEN.to_string())))
    }

    /// The control server on a loopback port, with a stand-in UI that echoes each method.
    fn serve_echo() -> std::net::SocketAddr {
        serve_echo_with(Limits::default())
    }

    /// [`serve_echo`] under `limits`.
    fn serve_echo_with(limits: Limits) -> std::net::SocketAddr {
        let (addr, rx) = serve_with(limits);
        std::thread::spawn(move || {
            for req in rx {
                let _ = req.reply.send(json!({"ok": true, "method": req.method}));
            }
        });
        addr
    }

    /// A request line carrying the test token, so it authenticates.
    fn req_line(id: i64, method: &str) -> String {
        json!({"id": id, "method": method, "token": TEST_TOKEN}).to_string() + "\n"
    }

    /// Send `input` on a new connection and read reply lines until the server closes it.
    fn exchange(addr: std::net::SocketAddr, input: &[u8]) -> Vec<Value> {
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(input).unwrap();
        let mut replies = Vec::new();
        for line in BufReader::new(c).lines() {
            // A read timeout here means the server kept the connection open.
            let line = line.unwrap();
            replies.push(serde_json::from_str(&line).unwrap());
        }
        replies
    }

    /// A browser can POST to the port: its request line closes the connection before the JSON
    /// line in its body is read, so nothing is dispatched.
    #[test]
    fn an_http_request_closes_the_connection_before_its_body_is_dispatched() {
        let (addr, rx) = serve_with(short());
        let http = b"POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\n\r\n\
            {\"id\":1,\"method\":\"cmdline.input\",\"params\":{\"text\":\"circle 0,0 5\"}}\n";
        let replies = exchange(addr, http);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(replies[0]["ok"], false);
        assert!(replies[0]["error"].as_str().unwrap().contains("closing the connection"), "{replies:?}");
        assert!(rx.try_recv().is_err(), "the body was dispatched");
    }

    #[test]
    fn a_line_that_is_not_a_request_closes_the_connection() {
        for junk in [&b"hello\n"[..], b"[1,2]\n", b"{\"id\":1}\n", b"{\"method\":5}\n", b"\xff\xfe\n", b"GET /x HTTP/1.1\n"] {
            let addr = serve_echo();
            let mut input = junk.to_vec();
            input.extend_from_slice(b"{\"id\":2,\"method\":\"ping\"}\n");
            let replies = exchange(addr, &input);
            assert_eq!(replies.len(), 1, "{replies:?}");
            assert_eq!(replies[0]["ok"], false);
        }
        assert!(is_http_request_line("OPTIONS * HTTP/1.1"));
        assert!(is_http_request_line("PRI * HTTP/2.0"));
        assert!(!is_http_request_line("{\"method\":\"GET /\"}"));
    }

    #[test]
    fn an_idle_connection_is_closed() {
        let (addr, _rx) = serve_with(short());
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let t = std::time::Instant::now();
        let mut got = Vec::new();
        c.read_to_end(&mut got).unwrap();
        assert!(got.is_empty(), "{}", String::from_utf8_lossy(&got));
        assert!(t.elapsed() < Duration::from_secs(4));
    }

    /// Authenticated requests rejected by a full queue retain their IDs and report that they did not run.
    #[test]
    fn a_full_queue_answers_busy() {
        let (addr, rx) = serve_with(short());
        // No UI drains the one-place queue: the first request fills it, the second finds it full.
        let first = std::thread::spawn(move || exchange(addr, req_line(1, "m").as_bytes()));
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        let busy = loop {
            let mut c = TcpStream::connect(addr).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            c.write_all(req_line(2, "m").as_bytes()).unwrap();
            let mut line = String::new();
            BufReader::new(c).read_line(&mut line).unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["error"].as_str().is_some_and(|e| e.starts_with("busy")) || std::time::Instant::now() > deadline {
                break v;
            }
        };
        assert_eq!((busy["id"].as_i64(), busy["state"].as_str()), (Some(2), Some("not-run")), "{busy}");
        assert_eq!(first.join().unwrap()[0]["state"], "not-run");
        drop(rx);
    }

    /// Connections can't together buffer more request-line bytes than the budget: a second large
    /// request is refused with an error reply while the first still holds its bytes (#1925).
    #[test]
    fn requests_past_the_total_budget_are_refused() {
        let (addr, _rx) = serve_with(Limits { max_line: 1000, total_bytes: 300, idle_timeout: Duration::from_secs(5), ..short() });
        // The first peer sends 200 bytes of an unfinished line and keeps the connection open.
        let mut first = TcpStream::connect(addr).unwrap();
        first.write_all(&[b'a'; 200]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        // The second would take 200 more, past the 300 byte total.
        let mut second = TcpStream::connect(addr).unwrap();
        second.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        second.write_all(&[b'b'; 200]).unwrap();
        let mut line = String::new();
        BufReader::new(second).read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(v["error"].as_str().unwrap_or("").contains("too many large requests"), "{line}");
        drop(first);
    }

    /// Small bounds for the pre-authentication tests: lines up to 1000 bytes until the connection
    /// has shown the token, up to 100 000 after.
    fn preauth() -> Limits {
        Limits { max_line: 100_000, preauth_line: 1000, idle_timeout: Duration::from_secs(5), ..short() }
    }

    /// A request line carrying the test token whose parameters make it `len` bytes or longer.
    fn long_req_line(id: i64, len: usize) -> String {
        json!({"id": id, "method": "long", "params": {"text": "x".repeat(len)}, "token": TEST_TOKEN}).to_string() + "\n"
    }

    /// A peer without the token is refused once its line passes the pre-authentication bound,
    /// while it is still sending: the app doesn't buffer the rest of the line to find the token
    /// at its end (#1925).
    #[test]
    fn an_unauthenticated_long_line_is_refused_at_the_preauth_bound() {
        let (addr, rx) = serve_with(preauth());
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        // Well under `max_line`, and unfinished: without the pre-authentication bound the server
        // keeps reading and waiting for the rest of it. One write, so it all reaches the server's
        // buffer at once and the close after the refusal leaves nothing unread to reset the reply.
        let unfinished = format!(r#"{{"id":1,"method":"m","params":"{}"#, "x".repeat(5000));
        c.write_all(unfinished.as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(&mut c).read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(v["error"].as_str().unwrap_or("").contains("longer than 1000 bytes before a request with the control token"), "{line}");
        assert!(rx.try_recv().is_err(), "nothing was dispatched");
    }

    /// A long request with the token is taken once a shorter request with the token has been
    /// answered on the same connection; as a connection's first line it is refused, since its
    /// token comes only at the end.
    #[test]
    fn a_long_request_is_taken_once_the_connection_has_shown_the_token() {
        let addr = serve_echo_with(preauth());
        let long = long_req_line(2, 5000);
        let first = exchange(addr, long.as_bytes());
        assert_eq!(first.len(), 1, "{first:?}");
        assert!(first[0]["error"].as_str().unwrap_or("").contains("before a request with the control token"), "{first:?}");
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(format!("{}{long}", req_line(1, "ping")).as_bytes()).unwrap();
        let mut r = BufReader::new(c);
        for (id, method) in [(1, "ping"), (2, "long")] {
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!((v["id"].as_i64(), v["ok"].as_bool(), v["method"].as_str()), (Some(id), Some(true), Some(method)), "{line}");
        }
    }

    #[test]
    fn the_budget_is_given_back_when_the_connection_ends() {
        let budget = Budget::new(100);
        {
            let mut h = Held::new(budget.clone());
            let mut buf = Vec::new();
            let mut input: &[u8] = &[b'x'; 80];
            assert_eq!(read_bounded_line(&mut input, &mut buf, 1000, &mut h), Ok(true));
            assert!(!budget.reserve(30), "80 of 100 bytes are held");
        }
        assert!(budget.reserve(100), "all given back on drop");
    }

    /// Replies on one authenticated connection preserve the ID of each request.
    #[test]
    fn requests_are_answered_with_their_ids() {
        let addr = serve_echo();
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let input = format!("{}\n{}", req_line(3, "ping").trim_end(), req_line(4, "pong"));
        c.write_all(input.as_bytes()).unwrap();
        let mut r = BufReader::new(c);
        for (id, method) in [(3, "ping"), (4, "pong")] {
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!((v["id"].as_i64(), v["method"].as_str()), (Some(id), Some(method)), "{line}");
        }
    }

    /// Missing and incorrect session tokens are rejected before dispatch.
    #[test]
    fn a_request_without_the_token_is_unauthorized() {
        // A local peer that does not hold the session token cannot drive the app (CWE-306).
        let addr = serve_echo();
        let replies = exchange(addr, b"{\"id\":9,\"method\":\"ping\"}\n");
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(replies[0]["ok"], false);
        assert!(replies[0]["error"].as_str().unwrap().contains("unauthorized"), "{replies:?}");
        // A wrong token is also refused.
        let wrong = exchange(addr, b"{\"id\":9,\"method\":\"ping\",\"token\":\"nope\"}\n");
        assert_eq!(wrong[0]["ok"], false);
        assert!(wrong[0]["error"].as_str().unwrap().contains("unauthorized"), "{wrong:?}");
    }

    /// A request carrying the session token reaches the control dispatcher.
    #[test]
    fn a_request_with_the_token_is_dispatched() {
        let addr = serve_echo();
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(req_line(10, "ping").as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(c).read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((v["ok"].as_bool(), v["method"].as_str()), (Some(true), Some("ping")), "{line}");
    }

    /// A `hello` line with `nonce` and no token.
    fn hello_line(nonce: &str) -> String {
        json!({"id": "h", "method": "hello", "params": {"nonce": nonce}}).to_string() + "\n"
    }

    /// A `hello` is answered with a proof of the token before any token has been shown, and the
    /// connection stays open for requests; the `hello` itself authenticates nothing.
    #[test]
    fn a_hello_is_answered_with_a_proof_of_the_token() {
        let addr = serve_echo_with(preauth());
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(c.try_clone().unwrap());
        let nonce = cadcraft_mcp::control_token::new_nonce().unwrap();
        c.write_all(hello_line(&nonce).as_bytes()).unwrap();
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], "h", "{line}");
        let proof = v["result"]["proof"].as_str().unwrap();
        assert!(cadcraft_mcp::control_token::verify_server_proof(TEST_TOKEN, &nonce, proof), "{line}");
        assert!(!line.contains(TEST_TOKEN), "the token itself is never sent");
        // Still unauthenticated: a line past the preauth bound is refused…
        let refused = exchange(addr, format!("{}{}", hello_line(&nonce), long_req_line(1, 2000)).as_bytes());
        assert_eq!(refused.len(), 2, "{refused:?}");
        assert!(refused[1]["error"].as_str().unwrap().contains("longer than 1000 bytes"), "{refused:?}");
        // …and a request with the token after the hello goes through on the same connection.
        c.write_all(req_line(2, "ping").as_bytes()).unwrap();
        line.clear();
        r.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((v["id"].as_i64(), v["method"].as_str()), (Some(2), Some("ping")), "{line}");
    }

    /// A `hello` without a usable nonce gets an error and the connection is closed.
    #[test]
    fn a_hello_without_a_usable_nonce_closes_the_connection() {
        let addr = serve_echo();
        for bad in [r#"{"method":"hello"}"#.to_string(), hello_line("abc").trim_end().to_string(), hello_line(&"z".repeat(64)).trim_end().to_string()]
        {
            let replies = exchange(addr, format!("{bad}\n{}", req_line(1, "ping")).as_bytes());
            assert_eq!(replies.len(), 1, "{bad}: {replies:?}");
            assert!(replies[0]["error"].as_str().unwrap().contains("`nonce`"), "{bad}: {replies:?}");
        }
    }

    /// A connection that doesn't show the token within `preauth_time` is closed even while it keeps
    /// sending (a byte at a time, or `hello`s), so peers without the token can't hold the slots;
    /// one that has shown it stays open past that time.
    #[test]
    fn a_connection_that_never_shows_the_token_is_closed_in_time() {
        let limits = Limits { preauth_time: Duration::from_millis(400), idle_timeout: Duration::from_secs(5), ..short() };
        let addr = serve_echo_with(limits);
        let nonce = cadcraft_mcp::control_token::new_nonce().unwrap();
        for trickle in [b"{".to_vec(), hello_line(&nonce).into_bytes()] {
            let mut c = TcpStream::connect(addr).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let reader = std::thread::spawn({
                let c = c.try_clone().unwrap();
                move || BufReader::new(c).lines().count()
            });
            let t = std::time::Instant::now();
            while c.write_all(&trickle).is_ok() && t.elapsed() < Duration::from_secs(4) && !reader.is_finished() {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(reader.is_finished() && t.elapsed() < Duration::from_secs(3), "still open after {:?}", t.elapsed());
            let _ = reader.join();
        }
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(c.try_clone().unwrap());
        let mut line = String::new();
        c.write_all(req_line(1, "ping").as_bytes()).unwrap();
        r.read_line(&mut line).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        c.write_all(req_line(2, "pong").as_bytes()).unwrap();
        line.clear();
        r.read_line(&mut line).unwrap();
        assert!(line.contains("pong"), "an authenticated connection outlives the preauth time: {line:?}");
    }

    /// A peer that sends `hello`s and never reads the replies is cut off at `preauth_time`: its
    /// unread replies fill the socket and the reply write blocks, and that wait is bounded by the
    /// time left, not by `write_timeout` (#1925).
    #[test]
    fn a_peer_that_never_reads_its_hello_replies_is_closed_in_time() {
        let limits =
            Limits { preauth_time: Duration::from_secs(2), write_timeout: Duration::from_secs(8), idle_timeout: Duration::from_secs(20), ..short() };
        let addr = serve_echo_with(limits);
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_write_timeout(Some(Duration::from_secs(20))).unwrap();
        let line = hello_line(&cadcraft_mcp::control_token::new_nonce().unwrap());
        let t = std::time::Instant::now();
        // Send `hello`s without reading any reply until the server closes the connection.
        while c.write_all(line.as_bytes()).is_ok() && t.elapsed() < Duration::from_secs(15) {}
        let closed = t.elapsed();
        assert!(closed < Duration::from_secs(6), "still open after {closed:?}, past the preauth time");
    }

    #[test]
    fn extra_connections_are_refused() {
        let addr = serve_echo();
        // Idle connections are accepted in order and held open.
        let held: Vec<TcpStream> = (0..Limits::default().max_clients).map(|_| TcpStream::connect(addr).unwrap()).collect();
        let mut extra = TcpStream::connect(addr).unwrap();
        extra.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut line = String::new();
        BufReader::new(&mut extra).read_line(&mut line).unwrap();
        assert!(line.contains("too many control connections"), "{line}");
        drop(held);
    }
}
