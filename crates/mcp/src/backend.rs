//! Where MCP tool calls end up: a control-channel method call.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_engine::file_access::{self, AutomationRoots};
use serde_json::{Value, json};

/// Something that answers control-channel methods (`engine.execute`, `cmdline.input`,
/// `drawing.inspect`, `ui.render`…). See `cadcraft_ui_egui::control` for the full list.
pub trait Backend {
    /// Invoke a control method and return its result or a descriptive error.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
    /// True when a real UI is attached (`ui.screenshot` works).
    fn has_ui(&self) -> bool;
    /// Describe the backend connection for client-facing status.
    fn describe(&self) -> String;
    /// The `agent_folders` tool's answer: the folders this session may open from and save to, and
    /// whether files outside them are refused ([`crate::live::folders_reply`]).
    fn agent_folders(&mut self) -> Result<Value, String>;
}

/// A running CADCraft app reached through its loopback control port.
pub struct Remote {
    addr: String,
    conn: Option<(BufReader<TcpStream>, TcpStream)>,
    next_id: u64,
    /// Open the app when nothing answers (see [`Remote::lazy`]).
    launch: bool,
    /// The per-session control token for this port, read from the owner-only token file on first
    /// use so requests can authenticate (CWE-306).
    token: Option<String>,
    /// Whether a request on the current connection has passed the server's token check, so the
    /// server takes lines longer than `MAX_UNAUTHENTICATED_LINE` on it (#1925).
    authed: bool,
    /// Longest reply line accepted (`MAX_REPLY_LINE`; smaller in tests).
    max_reply: usize,
    /// How long the `hello` exchange may take ([`HELLO_WAIT`]; shorter in tests).
    hello_wait: Duration,
    /// When the current connection was opened: the server closes one that hasn't shown the token
    /// within `MAX_UNAUTHENTICATED_TIME`.
    opened: Option<Instant>,
    /// The open window's agent server ([`Remote::signed_in`]): each connection signs in once with
    /// the challenge handshake and this token, which never crosses the wire. `None`: the `--control`
    /// server, which takes the token from its token file on every request.
    handshake: Option<String>,
}

/// The port component of a `HOST:PORT` address, for locating the token file.
fn port_of(addr: &str) -> Option<u16> {
    addr.rsplit(':').next().and_then(|p| p.parse::<u16>().ok())
}

/// How long a reply may take; the app answers a request within its own 60 s deadline.
const REPLY_WAIT: Duration = Duration::from_secs(90);

/// How long each sign-in reply of the agent server may take.
const SIGN_IN_WAIT: Duration = Duration::from_secs(10);

/// Longest sign-in reply read (two nonces and a proof).
const SIGN_IN_REPLY: usize = 64 * 1024;

/// How long a launched app has to open its control port.
const LAUNCH_WAIT: Duration = Duration::from_secs(30);

/// Longest reply line in bytes the client will buffer. It matches the control server's request
/// cap (256 MiB, room for whole drawings and images as base64), so a peer squatting on the port
/// can't make the client allocate without bound (#1925).
const MAX_REPLY_LINE: usize = 256 * 1024 * 1024;

/// Longest reply to a `hello` the client reads: it comes before the peer has proved anything.
const MAX_HELLO_REPLY: usize = 4096;

/// How long the whole `hello` exchange may take, from sending it to the end of its reply. Bytes
/// that trickle in do not extend it: a peer that squats on the port can't hold the client here (#1925).
const HELLO_WAIT: Duration = Duration::from_secs(10);

/// A connection's reader for an exchange that must end by `until`: each read waits at most the time
/// left, so bytes that arrive one at a time can't stretch the exchange past it.
struct UntilDeadline<'a> {
    reader: &'a mut BufReader<TcpStream>,
    until: Instant,
}

impl UntilDeadline<'_> {
    fn arm(&self) -> std::io::Result<()> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "no reply within the time allowed"));
        }
        self.reader.get_ref().set_read_timeout(Some(left))
    }
}

impl Read for UntilDeadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.arm()?;
        self.reader.read(buf)
    }
}

impl BufRead for UntilDeadline<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.arm()?;
        self.reader.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        self.reader.consume(amt);
    }
}

/// How long before the server's `MAX_UNAUTHENTICATED_TIME` runs out an unauthenticated connection
/// is replaced instead of used, so a request is never written to a connection about to close.
const PREAUTH_MARGIN: Duration = Duration::from_secs(2);

/// Read one `\n`-terminated reply of at most `max` bytes (newline excluded). `Ok(0)` is end of
/// stream; a longer line is an `InvalidData` error and the rest of it stays unread.
fn read_reply_line(reader: &mut impl BufRead, reply: &mut String, max: usize) -> std::io::Result<usize> {
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let n = reader.take(limit).read_line(reply)?;
    if n > max && !reply.ends_with('\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("reply from the control port is longer than {max} bytes; is that CADCraft's control server?"),
        ));
    }
    Ok(n)
}

impl Remote {
    /// Connect to a running control server; its session token is read lazily when the first request is sent.
    pub fn connect(addr: &str) -> std::io::Result<Self> {
        let mut r = Self::lazy(addr, false);
        r.reconnect()?;
        Ok(r)
    }
    /// The open window's agent server at `addr` (`127.0.0.1:<port>` from the connection file the
    /// app publishes while the ArtCraft Launcher's switch lets agents in), signed in with the
    /// challenge handshake and `token` from the token file it names: the app proves it holds the
    /// token before anything derived from it is sent, so a program that took the port of an app
    /// that quit learns nothing.
    pub fn signed_in(addr: &str, token: String) -> std::io::Result<Self> {
        let mut r = Self { handshake: Some(token), ..Self::lazy(addr, false) };
        r.reconnect()?;
        Ok(r)
    }
    /// The app at `addr`, reached at the first call instead of now, so an MCP client can start
    /// the server before the app is open. With `launch`, a call that finds nothing at `addr`
    /// opens the app with that control port first (macOS) and waits for it.
    pub fn lazy(addr: &str, launch: bool) -> Self {
        Self {
            addr: addr.to_string(),
            conn: None,
            next_id: 1,
            launch,
            token: None,
            authed: false,
            max_reply: MAX_REPLY_LINE,
            hello_wait: HELLO_WAIT,
            opened: None,
            handshake: None,
        }
    }

    /// The per-session token for this port, read (and cached) from the owner-only token file
    /// (`None` when there is none; then nothing is sent, see [`Remote::prove_server`]).
    ///
    /// The desktop app listens only on `127.0.0.1:PORT`, so the token goes only to that exact
    /// peer: a name that also resolves elsewhere (`localhost` → `::1`, where another local account
    /// may listen on the same port) must not be handed the desktop's credential (CWE-522).
    fn token(&mut self) -> Option<&str> {
        // The agent server took the handshake: no request carries the token.
        if self.handshake.is_some() {
            return None;
        }
        let port = port_of(&self.addr)?;
        let peer = self.conn.as_ref().and_then(|(_, s)| s.peer_addr().ok());
        if peer != Some(SocketAddr::from((Ipv4Addr::LOCALHOST, port))) {
            return None;
        }
        if self.token.is_none()
            && let Ok(t) = crate::control_token::read(port)
        {
            self.token = Some(t);
        }
        self.token.as_deref()
    }
    /// Connect, opening the app first when asked to and nothing answers.
    fn reach(&mut self) -> std::io::Result<()> {
        let first = match self.reconnect() {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        if !self.launch || !matches!(first.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::TimedOut) {
            return Err(not_open(&self.addr, first));
        }
        launch_app(&self.addr)?;
        let start = std::time::Instant::now();
        while start.elapsed() < LAUNCH_WAIT {
            std::thread::sleep(Duration::from_millis(500));
            if self.reconnect().is_ok() {
                return Ok(());
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!(
                "CADCraft was opened but its control port {} did not answer; if it was already open without the port, quit it and try again",
                self.addr
            ),
        ))
    }
    fn reconnect(&mut self) -> std::io::Result<()> {
        self.conn = None;
        self.authed = false;
        let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, format!("cannot resolve {}", self.addr));
        for sa in self.addr.to_socket_addrs()? {
            match TcpStream::connect_timeout(&sa, Duration::from_millis(800)) {
                Ok(s) => {
                    s.set_nodelay(true).ok();
                    s.set_read_timeout(Some(REPLY_WAIT)).ok();
                    let read = s.try_clone()?;
                    self.conn = Some((BufReader::new(read), s));
                    self.opened = Some(Instant::now());
                    if let Some(token) = self.handshake.clone() {
                        return self.sign_in(&token).inspect_err(|_| self.conn = None);
                    }
                    // A peer that can't prove it is the app gets nothing; another address may be.
                    match self.prove_server() {
                        Ok(()) => return Ok(()),
                        Err(e) => {
                            self.conn = None;
                            last = e;
                        }
                    }
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }
    /// Have the peer just connected to prove it holds this port's session token before anything
    /// else is sent to it: any program that listens on the port first would otherwise receive the
    /// requests and could answer them (#1925). The `hello` carries a fresh nonce and no token; the
    /// app answers with [`crate::control_token::server_proof`]. A proof made with another token is
    /// checked once more against the token file, which a restarted app has rewritten.
    fn prove_server(&mut self) -> std::io::Result<()> {
        let refused = |addr: &str, why: &str| {
            std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "the program listening at {addr} {why}, so nothing was sent to it; is CADCraft running with its control port under this account?"
                ),
            )
        };
        if self.token().is_none() {
            return Err(refused(&self.addr, "is not a CADCraft session whose control token this account can read"));
        }
        let nonce = crate::control_token::new_nonce()?;
        let hello = json!({"method": "hello", "params": {"nonce": nonce}}).to_string();
        let until = Instant::now().checked_add(self.hello_wait).ok_or_else(|| std::io::Error::other("the hello wait is too long"))?;
        // The app closes an unauthenticated connection MAX_UNAUTHENTICATED_TIME after it opened. The
        // proof must come back with PREAUTH_MARGIN of that to spare, so a request is never written to
        // a connection about to close; a reply that comes later is not waited for.
        let budget = self.opened.and_then(|t| t.checked_add(crate::control_token::MAX_UNAUTHENTICATED_TIME - PREAUTH_MARGIN)).unwrap_or(until);
        let until = until.min(budget);
        let reply = self.roundtrip_within(&hello, MAX_HELLO_REPLY, Some(until)).map_err(|(e, _)| e)?;
        let reply = serde_json::from_str::<Value>(&reply).unwrap_or_default();
        let Some(proof) = reply.pointer("/result/proof").and_then(Value::as_str) else {
            // The app refuses a connection past its limit before reading anything: say why.
            return Err(match reply.get("error").and_then(Value::as_str) {
                Some(e) => std::io::Error::other(e.to_string()),
                None => refused(&self.addr, "did not answer as CADCraft's control server does"),
            });
        };
        let holds = |token: Option<&str>| token.is_some_and(|t| crate::control_token::verify_server_proof(t, &nonce, proof));
        if holds(self.token.as_deref()) {
            return Ok(());
        }
        self.token = None;
        if holds(self.token()) {
            return Ok(());
        }
        Err(refused(&self.addr, "could not prove it holds this account's control token"))
    }
    /// The challenge handshake of the agent server (`craft_automation::security`) on the new
    /// connection: send a nonce, check the app's proof that it holds the token, then send this
    /// side's proof.
    fn sign_in(&mut self, token: &str) -> std::io::Result<()> {
        use craft_automation::security::{AUTH_METHOD, CHALLENGE_METHOD, ProofRole, generate_nonce, handshake_proof, proof_matches};
        let addr = self.addr.clone();
        let refused =
            |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("CADCraft at {addr} refused the agent connection: {why}"));
        let client_nonce = generate_nonce().map_err(|e| std::io::Error::other(e.to_string()))?;
        let challenge = self.sign_in_frame(CHALLENGE_METHOD, json!({"clientNonce": client_nonce}))?;
        if challenge.get("ok") != Some(&Value::Bool(true)) {
            return Err(refused(challenge.get("error").and_then(Value::as_str).unwrap_or("no challenge")));
        }
        let field = |key: &str| challenge.pointer(&format!("/result/{key}")).and_then(Value::as_str).unwrap_or_default().to_string();
        let (server_nonce, server_proof) = (field("serverNonce"), field("serverProof"));
        if !proof_matches(token, ProofRole::Server, &client_nonce, &server_nonce, &server_proof) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("the program on {addr} did not prove it is the CADCraft that published the agent connection; start CADCraft again"),
            ));
        }
        let proof = handshake_proof(token, ProofRole::Client, &client_nonce, &server_nonce).map_err(|e| std::io::Error::other(e.to_string()))?;
        let signed = self.sign_in_frame(AUTH_METHOD, json!({"proof": proof}))?;
        if signed.get("ok") != Some(&Value::Bool(true)) {
            return Err(refused(signed.get("error").and_then(Value::as_str).unwrap_or("authentication failed")));
        }
        self.authed = true;
        Ok(())
    }
    /// One sign-in frame (id 0; requests count from 1) and its reply, within [`SIGN_IN_WAIT`].
    fn sign_in_frame(&mut self, method: &str, params: Value) -> std::io::Result<Value> {
        let addr = self.addr.clone();
        let Some((reader, writer)) = self.conn.as_mut() else { return Err(std::io::Error::other("not connected")) };
        writer.set_read_timeout(Some(SIGN_IN_WAIT)).ok();
        writeln!(writer, "{}", json!({"id": 0, "method": method, "params": params}))?;
        writer.flush()?;
        let mut reply = String::new();
        let n = read_reply_line(reader, &mut reply, SIGN_IN_REPLY)?;
        writer.set_read_timeout(Some(REPLY_WAIT)).ok();
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, format!("{addr} closed the connection during the sign-in")));
        }
        serde_json::from_str(&reply).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{addr} did not answer the sign-in; is that CADCraft's agent connection?"))
        })
    }
    /// On failure the flag says whether the request may already have reached the server.
    fn roundtrip(&mut self, line: &str) -> Result<String, (std::io::Error, bool)> {
        self.roundtrip_within(line, self.max_reply, None)
    }
    /// [`Remote::roundtrip`], reading a reply of at most `max` bytes, all of it by `until` when given.
    fn roundtrip_within(&mut self, line: &str, max: usize, until: Option<Instant>) -> Result<String, (std::io::Error, bool)> {
        if self.conn.is_none() {
            self.reach().map_err(|e| (e, false))?;
        }
        let Some((reader, writer)) = self.conn.as_mut() else { return Err((std::io::Error::other("not connected"), false)) };
        let sent = writer.write_all(line.as_bytes()).and_then(|()| writer.write_all(b"\n")).and_then(|()| writer.flush());
        if let Err(e) = sent {
            self.conn = None;
            // write_all can fail after partial delivery. The server may have received the full
            // JSON before the newline write failed, so a mutation must not be retried blindly.
            return Err((e, true));
        }
        let mut reply = String::new();
        let read = match until {
            Some(until) => {
                let read = read_reply_line(&mut UntilDeadline { reader, until }, &mut reply, max);
                // The socket's read timeout now holds the time that was left; restore the one requests use.
                writer.set_read_timeout(Some(REPLY_WAIT)).ok();
                read
            }
            None => read_reply_line(reader, &mut reply, max),
        };
        match read {
            Ok(0) => {
                self.conn = None;
                Err((std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "connection closed"), true))
            }
            Ok(_) => Ok(reply),
            Err(e) => {
                self.conn = None;
                Err((e, true))
            }
        }
    }
}

/// The `window` of a `ui.render` request: two finite corners [[x0, y0], [x1, y1]] around an area
/// (`None` when absent or unusable).
fn render_window(p: &Value) -> Option<cadcraft_engine::geom::Bounds2> {
    let a = p.get("window")?.as_array().filter(|a| a.len() == 2)?;
    let pt = |v: &Value| -> Option<cadcraft_engine::geom::Vec2> {
        let c = v.as_array().filter(|c| c.len() == 2)?;
        let (x, y) = (c[0].as_f64()?, c[1].as_f64()?);
        (x.is_finite() && y.is_finite()).then(|| cadcraft_engine::geom::Vec2::new(x, y))
    };
    let b = cadcraft_engine::geom::Bounds2::new(pt(&a[0])?, pt(&a[1])?);
    (b.width() > 0.0 && b.height() > 0.0).then_some(b)
}

/// The error for an app that doesn't answer: what to do about it.
fn not_open(addr: &str, e: std::io::Error) -> std::io::Error {
    std::io::Error::new(
        e.kind(),
        format!(
            "CADCraft is not answering at {addr} ({e}). Open CADCraft with its control port (`--control PORT` or CADCRAFT_CONTROL_PORT), then try again"
        ),
    )
}

/// Open the app with the control port of `addr` (macOS: `open -a CADCraft`).
fn launch_app(addr: &str) -> std::io::Result<()> {
    let port = addr.rsplit(':').next().filter(|p| p.parse::<u16>().is_ok()).ok_or_else(|| std::io::Error::other(format!("no port in {addr}")))?;
    if cfg!(target_os = "macos") {
        let ok = std::process::Command::new("open").args(["-a", "CADCraft", "--args", "--control", port]).status()?.success();
        if ok { Ok(()) } else { Err(std::io::Error::other("could not open CADCraft (is it in Applications?)")) }
    } else {
        Err(std::io::Error::other(format!("CADCraft is not running; start it with `cadcraft --control {port}`")))
    }
}

/// Methods that only read state, so resending them after a lost reply cannot change the drawing twice.
fn is_read_only(method: &str) -> bool {
    matches!(
        method,
        "drawing.inspect"
            | "document.inspect"
            | "engine.commands"
            | "cmdline.state"
            | "control.methods"
            | "ping"
            | "ui.inspect"
            | "ui.render"
            | "ui.screenshot"
    )
}

impl Remote {
    /// Connect if needed, put the token for the peer actually connected to on `req`, and send it.
    /// The server reads the token only at the end of a line and keeps lines short until one has
    /// passed the check (#1925), so a long request on a new connection goes after a `ping` with the
    /// token; when the `ping` is refused its reply comes back instead and the request isn't sent.
    fn sign_and_send(&mut self, req: &mut Value) -> Result<String, (std::io::Error, bool)> {
        // The app closes a connection that hasn't shown the token in time; a request written to it
        // then would be lost with its fate unknown, so such a connection is replaced first.
        if !self.authed && self.opened.is_some_and(|t| t.elapsed() + PREAUTH_MARGIN >= crate::control_token::MAX_UNAUTHENTICATED_TIME) {
            self.conn = None;
        }
        if self.conn.is_none() {
            self.reach().map_err(|e| (e, false))?;
        }
        self.set_token(req);
        let line = req.to_string();
        // The agent server refuses a longer line and closes the connection; nothing was sent.
        if self.handshake.is_some() && line.len() > craft_automation::security::MAX_REQUEST_BYTES {
            let why = format!("the request is longer than the {} bytes the agent connection takes", craft_automation::security::MAX_REQUEST_BYTES);
            return Err((std::io::Error::new(std::io::ErrorKind::InvalidInput, why), false));
        }
        if !self.authed && line.len() > crate::control_token::MAX_UNAUTHENTICATED_LINE {
            let mut ping = json!({"id": req.get("id").cloned().unwrap_or(Value::Null), "method": "ping"});
            self.set_token(&mut ping);
            // The request itself hasn't been sent, so a failure here is safe to retry.
            let reply = self.roundtrip(&ping.to_string()).map_err(|(e, _)| (e, false))?;
            if !serde_json::from_str::<Value>(&reply).is_ok_and(|v| past_the_token_check(&v)) {
                // The app closes the connection after such a refusal.
                self.conn = None;
                return Ok(reply);
            }
        }
        self.roundtrip(&line)
    }
    /// Put the current token (if any) on `req`, replacing the one it carries.
    fn set_token(&mut self, req: &mut Value) {
        let token = self.token().map(str::to_string);
        if let Some(obj) = req.as_object_mut() {
            obj.remove("token");
            if let Some(token) = token {
                obj.insert("token".into(), Value::String(token));
            }
        }
    }
    /// Send `req` and parse the reply, refreshing the token before a safe retry after a transport
    /// error. A mutation that may have reached the server is never resent automatically, and when
    /// its reply is lost (on the first attempt or the retry) the error says so.
    fn exchange(&mut self, method: &str, req: &mut Value) -> Result<Value, String> {
        let reply = match self.sign_and_send(req) {
            Ok(r) => r,
            Err((e, sent)) => {
                self.token = None;
                self.conn = None;
                // A mutation whose reply was lost must never be sent twice.
                if sent && !is_read_only(method) {
                    return Err(maybe_applied(&self.addr, method, &e));
                }
                // A restarted server may have rotated its token before dropping the old socket.
                self.sign_and_send(req).map_err(|(e, sent)| {
                    self.token = None;
                    self.conn = None;
                    if sent && !is_read_only(method) { maybe_applied(&self.addr, method, &e) } else { format!("CADCraft at {}: {e}", self.addr) }
                })?
            }
        };
        let v = serde_json::from_str(&reply).map_err(|e| format!("bad reply: {e}"))?;
        self.authed |= past_the_token_check(&v);
        Ok(v)
    }
}

// The default inspection omits geometry. A MOVE can leave even the extents unchanged.
const CHECK_BEFORE_RETRY: &str = "Inspect the drawing first. Check the affected handles with `query_entities` in the same drawing and space, \
    or request the affected list from `inspect_drawing`. Only retry an edit if you know it did not run.";

/// The error for a mutation that may have reached the app but whose reply was lost.
fn maybe_applied(addr: &str, method: &str, e: &std::io::Error) -> String {
    format!("CADCraft at {addr}: {e}. The reply was lost, so `{method}` may or may not have been applied. {CHECK_BEFORE_RETRY}")
}

/// An `unauthorized` reply (the app also closes the connection).
fn unauthorized(v: &Value) -> bool {
    v.get("error").and_then(Value::as_str).is_some_and(|e| e.starts_with("unauthorized"))
}

/// A reply to a request that passed the token check, on a connection the app keeps open: a result,
/// or `busy` or a timeout (both say in `state` whether the request ran). The app's other refusals
/// (`unauthorized` aside) carry no `state` and close the connection.
fn past_the_token_check(v: &Value) -> bool {
    v.get("ok").and_then(Value::as_bool) == Some(true) || (v.get("state").is_some() && !unauthorized(v))
}

impl Backend for Remote {
    /// Send a control request with the token when available. A refused token is read again and the
    /// request resent once, only when the app says it did not run it.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let mut req = json!({"id": id, "method": method, "params": params});
        let mut v = self.exchange(method, &mut req)?;
        // The token is read before `--launch` opens the app, which then writes a new one (#2087); the
        // file can also be left over from an earlier session. Once, so a wrong token can't loop.
        if unauthorized(&v) && v.get("state").and_then(Value::as_str) == Some("not-run") {
            self.token = None;
            self.conn = None;
            v = self.exchange(method, &mut req)?;
        }
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(v.get("result").cloned().unwrap_or(Value::Null))
        } else {
            let e = v.get("error").and_then(Value::as_str).unwrap_or("error");
            if unauthorized(&v) {
                self.token = None;
                self.conn = None;
            }
            // A timeout says whether the request can still have run (#345).
            Err(match v.get("state").and_then(Value::as_str) {
                Some("not-run") => format!("{e}: CADCraft did not start `{method}` and won't; it is safe to send again"),
                Some("may-have-run") => format!("{e}: `{method}` may or may not have been applied. {CHECK_BEFORE_RETRY}"),
                _ => e.to_string(),
            })
        }
    }
    fn has_ui(&self) -> bool {
        true
    }
    /// What this backend talks to, for messages.
    fn describe(&self) -> String {
        if self.handshake.is_some() {
            format!("the open CADCraft window at {}", self.addr)
        } else {
            format!("connected to CADCraft at {}", self.addr)
        }
    }
    /// The window's agent server holds requests to Options › AI Agents' folders; `--control` to none.
    fn agent_folders(&mut self) -> Result<Value, String> {
        if self.handshake.is_some() {
            return Err("the window holds agents to the folders of Options › AI Agents; `cadcraft-cli mcp` answers `agent_folders` for it".into());
        }
        Ok(crate::live::folders_reply(&craft_control::agents::AgentFolders::default(), false))
    }
}

/// What the headless `control.methods` replies: the methods [`Headless`] answers, a subset of the
/// app's (`docs/control-protocol.md`).
const HEADLESS_METHODS: &[(&str, &str, &str)] = &[
    ("cmdline.input", "{text}", "Type a line at the command line exactly like a user (commands, prompts, keywords; empty = Enter)."),
    ("cmdline.script", "{text}", "Run a multi-line script, like a .scr file."),
    ("cmdline.key", "{key: \"enter\"|\"escape\"}", "Press Enter or Escape at the command line."),
    ("cmdline.state", "", "Current prompt, keywords, accepted input kinds and history tail."),
    ("engine.execute", "{command, params}", "Run any command with JSON parameters. Never opens a dialog."),
    ("engine.commands", "", "Every command: id, label, menu path, shortcut, aliases, params doc, enabled."),
    (
        "drawing.inspect",
        "{entities?, layers?, linetypes?, textStyles?, dimStyles?, blocks?, layouts?, limit?}",
        "Drawing summary (counts, extents, list sizes, selection, undo); entities and each full list only when asked.",
    ),
    (
        "ui.render",
        "{path?, width?, height?, fit?, window?, background?, plot_style?}",
        "Render the drawing (through the 3D camera after 3dorbit / view3d); replies pngBase64.",
    ),
    ("app.open", "{path}", "Open a drawing."),
    ("app.save", "{path?}", "Save the drawing (Save As with a path)."),
    ("control.methods", "", "This list."),
    ("ping", "", "Replies \"pong\"."),
];

/// An in-process headless session (no window).
#[derive(Default)]
pub struct Headless {
    pub session: Session,
    /// The folders its methods may read and write (`--automation-read-root`,
    /// `--automation-write-root`); `None`: anywhere.
    roots: Option<Arc<AutomationRoots>>,
}

impl Headless {
    /// Confine the files every method reads and writes to `roots` ([`file_access`]).
    pub fn with_automation_roots(mut self, roots: Option<Arc<AutomationRoots>>) -> Self {
        self.roots = roots;
        self
    }
}

/// The command-line state, with the same fields as the app's (`cadcraft_ui_egui::control`). There
/// is no command-line widget here: nothing is typed (`buffer`) and the history isn't expanded.
fn state(s: &Session) -> Value {
    let p = s.current_prompt();
    json!({
        "prompt": s.prompt_text(),
        "running": s.running.as_ref().map(|r| r.id.clone()),
        "keywords": p.as_ref().map(|p| p.keywords.clone()).unwrap_or_default(),
        "accept": p.as_ref().map(|p| p.accept),
        "buffer": "",
        "history": s.log.iter().rev().take(20).rev().cloned().collect::<Vec<_>>(),
        "historyExpanded": false,
    })
}

impl Headless {
    /// The reply to one control method; the caller holds it to the roots.
    fn answer(&mut self, method: &str, p: &Value) -> Result<Value, String> {
        let s = &mut self.session;
        let str_p = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
        match method {
            "engine.execute" | "command" => {
                let id = str_p("command").ok_or("missing `command`")?;
                let params = p.get("params").cloned().filter(|v| !v.is_null()).unwrap_or(json!({}));
                s.execute(&id, &params).map_err(|e| e.to_string())
            }
            "cmdline.input" => {
                let before = s.log_mark();
                s.take_refusal();
                let r = s.cmdline(&str_p("text").unwrap_or_default());
                // No frames here: a LISP routine the line started or answered runs on now.
                s.lisp_run_until_input();
                // Like the app: a refused line is echoed to the history (and `output`), and also
                // reported in `error`. A running command that refused an input has echoed why, and
                // keeps asking.
                let error = match r {
                    Ok(()) => s.take_refusal(),
                    Err(e) => {
                        s.echo(e.to_string());
                        Some(e.to_string())
                    }
                };
                let out: Vec<String> = s.log_since(before).to_vec();
                let mut st = state(s);
                if let Some(o) = st.as_object_mut() {
                    o.insert("output".into(), json!(out));
                    if let Some(e) = error {
                        o.insert("error".into(), json!(e));
                    }
                }
                Ok(st)
            }
            "cmdline.script" => {
                let before = s.log_mark();
                s.script(&str_p("text").unwrap_or_default()).map_err(|e| e.to_string())?;
                let out: Vec<String> = s.log_since(before).to_vec();
                Ok(json!({"output": out, "state": state(s)}))
            }
            "cmdline.key" => {
                let before = s.log_mark();
                let r = if str_p("key").is_some_and(|k| k.eq_ignore_ascii_case("escape") || k.eq_ignore_ascii_case("esc")) {
                    s.cancel();
                    // Escape is never refused: this is about a script a LISP `*error*` ran.
                    s.take_refusal();
                    Ok(())
                } else {
                    s.take_refusal();
                    let r = s.input(cadcraft_engine::Input::Enter);
                    // Enter can repeat a LISP command or answer a routine's prompt.
                    s.lisp_run_until_input();
                    r
                };
                // Like the app: a refused Enter is echoed to the history (and `output`), and also
                // reported in `error`; the call itself succeeds. A running command that refused it
                // has echoed why, and keeps asking.
                let error = match r {
                    Ok(()) => s.take_refusal(),
                    Err(e) => {
                        s.echo(e.to_string());
                        Some(e.to_string())
                    }
                };
                let out: Vec<String> = s.log_since(before).to_vec();
                let mut st = state(s);
                if let Some(o) = st.as_object_mut() {
                    o.insert("output".into(), json!(out));
                    if let Some(e) = error {
                        o.insert("error".into(), json!(e));
                    }
                }
                Ok(st)
            }
            "cmdline.state" => Ok(state(s)),
            "engine.commands" => {
                Ok(Value::Array(cadcraft_engine::command_specs().iter().map(|c| serde_json::to_value(c.info(s)).unwrap_or_default()).collect()))
            }
            "drawing.inspect" | "document.inspect" => s.execute("drawing.inspect", p).map_err(|e| e.to_string()),
            "ui.render" => {
                let side = |k: &str| p.get(k).and_then(Value::as_f64).map(|x| x.clamp(16.0, 8192.0) as u32);
                let w = p.get("width").and_then(Value::as_f64).unwrap_or(1600.0).clamp(16.0, 8192.0) as u32;
                let h = p.get("height").and_then(Value::as_f64).unwrap_or(1000.0).clamp(16.0, 8192.0) as u32;
                let st = s.state().map_err(|e| e.to_string())?;
                let window = render_window(p);
                // `background` and `plot_style` (#803), read as the app reads them.
                let look = cadcraft_engine::render_look::RenderLook::from_params(&st.doc, p)?;
                // A 3D camera (3dorbit, view3d) draws model space with a depth test, fitted to the
                // projected drawing; `window`, `fit` and `plot_style` have no meaning there, and a side over 2048
                // pixels is scaled down (the reply says the size drawn).
                if let (Some(v), cadcraft_engine::doc::Space::Model) = (s.view3d, &st.space) {
                    let r = cadcraft_engine::cmd::view3d::render_png_on(
                        &st.doc,
                        v,
                        s.render3d,
                        side("width").unwrap_or(1600),
                        side("height").unwrap_or(1000),
                        &look.raster(),
                    )
                    .map_err(|e| e.to_string())?;
                    let mut reply = json!({"pngBase64": cadcraft_engine::cmd::file::base64_encode(&r.png), "width": r.width, "height": r.height, "truncated": r.truncated});
                    if let Some(path) = str_p("path") {
                        let file = std::path::Path::new(&path);
                        let folder = cadcraft_engine::atomic_write::missing_folder(file);
                        cadcraft_engine::atomic_write::write_atomic_making_folders(file, &r.png).map_err(|e| format!("{path}: {e}"))?;
                        if let Some(folder) = folder {
                            reply["createdFolder"] = json!(folder.display().to_string());
                        }
                    }
                    return Ok(reply);
                }
                let opts = cadcraft_render::Options {
                    view: window,
                    transparency: s.settings.transparency_display,
                    plot_style_table: look.plot_style_table.clone(),
                    ..Default::default()
                };
                let list = cadcraft_render::build(&st.doc, &st.space, &opts);
                let fit = p.get("fit").and_then(Value::as_bool).unwrap_or(true);
                let view = if let Some(win) = &window {
                    cadcraft_render::raster::View::of_window(win, side("width"), side("height"))
                } else if fit {
                    cadcraft_render::raster::View::fit(&list.bounds, w, h, 0.05)
                } else {
                    let v = st.view();
                    cadcraft_render::raster::View { center: v.center, scale: f64::from(h) / v.height.max(1e-12), width: w, height: h }
                };
                let (w, h) = (view.width, view.height);
                let png = cadcraft_render::raster::render_png(&list, &view, &look.raster()).ok_or("render failed")?;
                let mut r =
                    json!({"pngBase64": cadcraft_engine::cmd::file::base64_encode(&png), "width": w, "height": h, "truncated": list.truncated});
                if let Some(path) = str_p("path") {
                    file_access::check_write(&path)?;
                    let file = std::path::Path::new(&path);
                    let folder = cadcraft_engine::atomic_write::missing_folder(file);
                    cadcraft_engine::atomic_write::write_atomic_making_folders(file, &png).map_err(|e| format!("{path}: {e}"))?;
                    if let Some(folder) = folder {
                        r["createdFolder"] = json!(folder.display().to_string());
                    }
                }
                Ok(r)
            }
            "app.open" => {
                let path = str_p("path").ok_or("missing path")?;
                s.execute("open", &json!({ "path": path })).map_err(|e| e.to_string())
            }
            "app.save" => {
                let id = if p.get("path").is_some() { "saveas" } else { "qsave" };
                s.execute(id, p).map_err(|e| e.to_string())
            }
            "ui.screenshot" => Err("no UI in headless mode; use render".into()),
            "control.methods" => Ok(HEADLESS_METHODS
                .iter()
                .map(|(method, params, description)| json!({"method": method, "params": params, "description": description}))
                .collect()),
            "ping" => Ok(json!("pong")),
            other => Err(format!("unknown method `{other}`; `control.methods` lists them (docs/control-protocol.md)")),
        }
    }
}

impl Backend for Headless {
    /// Run one control method inside the roots, if any.
    fn call(&mut self, method: &str, p: Value) -> Result<Value, String> {
        let roots = self.roots.clone();
        file_access::confine(roots.as_ref(), || self.answer(method, &p))
    }
    fn has_ui(&self) -> bool {
        false
    }
    /// What this backend talks to, for messages.
    fn describe(&self) -> String {
        "headless CADCraft session".into()
    }
    /// The automation roots it runs in, if any.
    fn agent_folders(&mut self) -> Result<Value, String> {
        let mut folders = craft_control::agents::AgentFolders::default();
        folders.read = self.roots.as_ref().and_then(|r| r.read_roots().first().cloned());
        folders.write = self.roots.as_ref().and_then(|r| r.write_roots().first().cloned());
        Ok(crate::live::roots_reply(&folders, self.roots.as_deref(), self.roots.is_some()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;

    /// The app's reply to `req` when it is a `hello`: a proof made with the token in this port's
    /// file now (the app's own token).
    fn hello_reply(req: &Value, port: u16) -> Option<Value> {
        (req["method"] == "hello").then(|| {
            let token = crate::control_token::read(port).unwrap_or_default();
            let proof = crate::control_token::server_proof(&token, req["params"]["nonce"].as_str().unwrap_or_default());
            json!({"ok": true, "result": {"proof": proof}})
        })
    }

    /// Answer the `hello` a client opens a connection with, as the app does; `false` when the
    /// client sent nothing.
    fn answer_hello(reader: &mut impl BufRead, out: &mut impl Write, port: u16) -> bool {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return false;
        }
        let reply = hello_reply(&serde_json::from_str(&line).unwrap(), port).expect("a hello first");
        writeln!(out, "{reply}").is_ok()
    }

    /// A peer squatting on the control port can't make the client buffer an endless reply line (#1925).
    #[test]
    fn an_overlong_reply_is_refused_without_buffering_it() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = listener.local_addr().unwrap().to_string();
        crate::control_token::issue(port).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            assert!(answer_hello(&mut reader, &mut conn, port));
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            // No newline: the reply never ends. A bounded client gives up after the limit.
            let _ = conn.write_all(&[b'x'; 4096]);
            let _ = conn.flush();
            std::thread::sleep(Duration::from_millis(500));
        });
        let mut remote = Remote::connect(&addr).unwrap();
        remote.max_reply = 100;
        let err = remote.roundtrip("{}").unwrap_err().0;
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData, "{err}");
        assert!(err.to_string().contains("longer than 100 bytes"), "{err}");
        assert!(remote.conn.is_none());
        server.join().unwrap();
        crate::control_token::revoke(port);
    }

    /// A peer that trickles its `hello` reply one byte at a time can't keep the client waiting past
    /// the `hello` deadline: each byte doesn't restart it (#1925).
    #[test]
    fn a_trickled_hello_reply_is_cut_off_at_the_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = listener.local_addr().unwrap().to_string();
        crate::control_token::issue(port).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(conn.try_clone().unwrap()).read_line(&mut line).unwrap();
            // A reply that never ends, one byte every 100 ms, for about six seconds.
            for _ in 0..60 {
                if conn.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let mut remote = Remote::lazy(&addr, false);
        remote.hello_wait = Duration::from_millis(500);
        let t = Instant::now();
        let err = remote.reconnect().unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(3), "the hello ran for {:?}: {err}", t.elapsed());
        assert!(remote.conn.is_none());
        server.join().unwrap();
        crate::control_token::revoke(port);
    }

    /// A valid `hello` proof that comes back after the connection's pre-authentication budget (the
    /// app's limit less `PREAUTH_MARGIN`) is not accepted: the app would close the connection before
    /// the first request could go on it (#1925).
    #[test]
    fn a_hello_proof_after_the_preauth_budget_is_not_accepted() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = listener.local_addr().unwrap().to_string();
        crate::control_token::issue(port).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(conn.try_clone().unwrap()).read_line(&mut line).unwrap();
            // A correct proof, but only after a second: longer than the budget left below.
            std::thread::sleep(Duration::from_secs(1));
            let reply = hello_reply(&serde_json::from_str(&line).unwrap(), port).expect("a hello first");
            let _ = writeln!(conn, "{reply}");
        });
        let mut remote = Remote::lazy(&addr, false);
        let stream = TcpStream::connect(&addr).unwrap();
        remote.conn = Some((BufReader::new(stream.try_clone().unwrap()), stream));
        // Leave about 100 ms of the budget: the connection opened just short of its limit.
        remote.opened = Some(Instant::now() - (crate::control_token::MAX_UNAUTHENTICATED_TIME - PREAUTH_MARGIN - Duration::from_millis(100)));
        let got = remote.prove_server();
        assert!(got.is_err(), "a proof after the budget was accepted");
        server.join().unwrap();
        crate::control_token::revoke(port);
    }

    #[test]
    fn replies_up_to_the_limit_are_read() {
        let mut input: &[u8] = b"0123456789\nrest\n";
        let mut reply = String::new();
        assert_eq!(read_reply_line(&mut input, &mut reply, 10).unwrap(), 11);
        assert_eq!(reply, "0123456789\n");
    }

    /// A server that reads one request per connection and closes without replying must not see the request twice.
    #[test]
    fn lost_reply_to_a_mutation_is_not_resent() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = listener.local_addr().unwrap().to_string();
        crate::control_token::issue(port).unwrap();
        let server = std::thread::spawn(move || {
            let mut requests = 0;
            listener.set_nonblocking(false).unwrap();
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            assert!(answer_hello(&mut reader, &mut conn, port));
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            requests += 1;
            // Anything arriving on a second connection would be a resend.
            listener.set_nonblocking(true).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            requests += usize::from(listener.accept().is_ok());
            requests
        });
        let mut remote = Remote::connect(&addr).unwrap();
        remote.token = Some("stale-token".into());
        let err = remote.call("engine.execute", json!({"command": "circle", "params": {}})).unwrap_err();
        assert!(err.contains("may or may not have been applied"), "{err}");
        assert!(err.contains("query_entities") && err.contains("inspect_drawing"), "{err}");
        assert_eq!(server.join().unwrap(), 1);
        crate::control_token::revoke(port);
        assert!(remote.token.is_none());
        assert!(remote.conn.is_none());
    }

    /// The app's timeout reply says whether the request can still run; the error passes that on (#345).
    #[test]
    fn timeout_reply_says_whether_a_retry_is_safe() {
        for (state, want) in [("not-run", "safe to send again"), ("may-have-run", "Inspect the drawing first")] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let addr = listener.local_addr().unwrap().to_string();
            crate::control_token::issue(port).unwrap();
            let server = std::thread::spawn(move || {
                let (mut out, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(out.try_clone().unwrap());
                assert!(answer_hello(&mut reader, &mut out, port));
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                writeln!(out, "{}", json!({"id": 1, "ok": false, "error": "timeout", "state": state})).unwrap();
            });
            let mut remote = Remote::connect(&addr).unwrap();
            let err = remote.call("engine.execute", json!({"command": "circle", "params": {}})).unwrap_err();
            assert!(err.starts_with("timeout") && err.contains(want), "{err}");
            assert_eq!(err.contains("query_entities"), state == "may-have-run", "{err}");
            server.join().unwrap();
            crate::control_token::revoke(port);
        }
    }
    /// Retrying a read after a lost reply reloads the replacement server session token.
    #[test]
    fn safe_retry_rereads_a_rotated_token_after_a_lost_reply() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let old = crate::control_token::issue(addr.port()).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut line = String::new();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            assert!(answer_hello(&mut reader, &mut conn, addr.port()));
            reader.read_line(&mut line).unwrap();
            let first: Value = serde_json::from_str(&line).unwrap();
            assert!(first["token"].as_str() == Some(old.as_str()));
            let fresh = crate::control_token::issue(addr.port()).unwrap();
            drop((reader, conn));
            let (mut conn, _) = listener.accept().unwrap();
            line.clear();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            // The new session proves itself with its new token, which the client reads again.
            assert!(answer_hello(&mut reader, &mut conn, addr.port()));
            reader.read_line(&mut line).unwrap();
            let retry: Value = serde_json::from_str(&line).unwrap();
            assert!(retry["token"].as_str() == Some(fresh.as_str()));
            writeln!(conn, "{}", json!({"ok": true, "result": "pong"})).unwrap();
            crate::control_token::revoke(addr.port());
        });
        let mut remote = Remote::connect(&addr.to_string()).unwrap();
        assert_eq!(remote.call("ping", json!({})).unwrap(), json!("pong"));
        server.join().unwrap();
    }
    /// Answer one request per connection like the app's control server: `reply` sees the request
    /// and the connection number and says what to send back; the server closes after each reply.
    /// Returns how many requests arrived, waiting a short while for each next connection.
    fn fake_app(listener: TcpListener, reply: impl Fn(&Value, usize) -> Value + Send + 'static) -> std::thread::JoinHandle<usize> {
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let mut seen = 0;
            loop {
                let start = std::time::Instant::now();
                let conn = loop {
                    match listener.accept() {
                        Ok((conn, _)) => break Some(conn),
                        Err(_) if start.elapsed() < Duration::from_millis(500) => std::thread::sleep(Duration::from_millis(10)),
                        Err(_) => break None,
                    }
                };
                let Some(mut out) = conn else { return seen };
                out.set_nonblocking(false).unwrap();
                let mut reader = BufReader::new(out.try_clone().unwrap());
                let mut line = String::new();
                if !answer_hello(&mut reader, &mut out, port) || reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                writeln!(out, "{}", reply(&serde_json::from_str(&line).unwrap(), seen)).unwrap();
                seen += 1;
            }
        })
    }

    /// A listener on another loopback address with the desktop's port (here `::1`) never receives
    /// the desktop's token, nor any request: the client can't check it is the app.
    #[test]
    fn nothing_is_sent_to_another_loopback_listener() {
        let Ok(listener) = TcpListener::bind("[::1]:0") else { return };
        let addr = listener.local_addr().unwrap();
        crate::control_token::issue(addr.port()).unwrap();
        // The client retries a refused connection once, and that retry must still reach a live
        // listener: were the listener closed when the first connection ends, the retry could be
        // reset instead of refused, and the error would not say that nothing was sent (CI flake).
        let _open_until_the_call_ends = listener.try_clone().unwrap();
        let server = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            BufReader::new(conn).read_to_end(&mut got).unwrap();
            got
        });
        let mut remote = Remote::lazy(&addr.to_string(), false);
        let got = remote.call("ping", json!({}));
        drop(remote);
        crate::control_token::revoke(addr.port());
        assert!(got.as_ref().is_err_and(|e| e.contains("nothing was sent")), "{got:?}");
        assert!(server.join().unwrap().is_empty(), "the listener received bytes");
    }

    /// A program on the app's port that answers the `hello` without the token's proof (here it
    /// echoes the nonce back, or another session's proof) gets no request, whatever it replies.
    #[test]
    fn a_peer_that_cannot_prove_the_token_gets_no_request() {
        for forged in ["echo", "other session", "error"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            crate::control_token::issue(addr.port()).unwrap();
            let server = std::thread::spawn(move || {
                let mut lines = Vec::new();
                listener.set_nonblocking(true).unwrap();
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(500) {
                    let Ok((mut out, _)) = listener.accept() else {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    };
                    out.set_nonblocking(false).unwrap();
                    for line in BufReader::new(out.try_clone().unwrap()).lines() {
                        let req: Value = serde_json::from_str(&line.unwrap()).unwrap();
                        let nonce = req["params"]["nonce"].as_str().unwrap_or_default().to_string();
                        lines.push(req["method"].as_str().unwrap_or_default().to_string());
                        let reply = match forged {
                            "echo" => json!({"ok": true, "result": {"proof": nonce}}),
                            "other session" => json!({"ok": true, "result": {"proof": crate::control_token::server_proof("another", &nonce)}}),
                            _ => json!({"ok": false, "error": "pretend error"}),
                        };
                        let _ = writeln!(out, "{reply}");
                    }
                }
                lines
            });
            let mut remote = Remote::lazy(&addr.to_string(), false);
            let got = remote.call("engine.execute", json!({"command": "circle", "params": {}}));
            drop(remote);
            let lines = server.join().unwrap();
            crate::control_token::revoke(addr.port());
            assert!(got.is_err(), "{forged}: {got:?}");
            assert!(lines.iter().all(|m| m == "hello"), "{forged}: {lines:?}");
        }
    }

    /// An unauthenticated connection about to reach the app's `MAX_UNAUTHENTICATED_TIME` is
    /// replaced before a request is written to it, so the request isn't lost when the app closes it.
    #[test]
    fn an_unauthenticated_connection_near_the_app_deadline_is_replaced() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        crate::control_token::issue(addr.port()).unwrap();
        let server = fake_app(listener, |_, n| json!({"ok": true, "result": n}));
        let mut remote = Remote::connect(&addr.to_string()).unwrap();
        remote.opened = Some(Instant::now() - crate::control_token::MAX_UNAUTHENTICATED_TIME);
        let got = remote.call("engine.execute", json!({"command": "circle", "params": {}}));
        drop(remote);
        let requests = server.join().unwrap();
        crate::control_token::revoke(addr.port());
        // The first connection only saw the `hello`; the request went on the second.
        assert_eq!((got, requests), (Ok(json!(0)), 1));
    }

    /// `--launch` reads the token before it opens the app, so the first request carries the token
    /// of an earlier session (or none); the app refuses it without running it, and the call is
    /// resent once with the token the app has just written (#2087).
    #[test]
    fn unauthorized_not_run_is_resent_once_with_the_new_token() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let old = crate::control_token::issue(addr.port()).unwrap();
        let fresh = Arc::new(std::sync::Mutex::new(String::new()));
        let f = fresh.clone();
        let server = fake_app(listener, move |req, n| {
            if n == 0 {
                assert_eq!(req["token"].as_str(), Some(old.as_str()));
                // The app starts and writes its own session's token.
                *f.lock().unwrap() = crate::control_token::issue(addr.port()).unwrap();
                json!({"ok": false, "error": "unauthorized: missing or invalid control token", "state": "not-run"})
            } else if req["token"].as_str() == Some(f.lock().unwrap().as_str()) {
                json!({"ok": true, "result": "drawing"})
            } else {
                json!({"ok": false, "error": "unauthorized: missing or invalid control token", "state": "not-run"})
            }
        });
        let mut remote = Remote::lazy(&addr.to_string(), false);
        let first = remote.call("engine.execute", json!({"command": "circle", "params": {}}));
        let requests = server.join().unwrap();
        crate::control_token::revoke(addr.port());
        assert_eq!(first, Ok(json!("drawing")));
        assert_eq!(requests, 2);
        assert_eq!(remote.token.as_deref(), Some(fresh.lock().unwrap().as_str()));
    }

    /// A token the app keeps refusing is resent once, not in a loop, and a refusal that doesn't
    /// say the request never ran is not resent at all.
    #[test]
    fn unauthorized_is_resent_at_most_once_and_only_when_not_run() {
        for (state, connections) in [(Some("not-run"), 2), (Some("may-have-run"), 1), (None, 1)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let addr = listener.local_addr().unwrap().to_string();
            crate::control_token::issue(port).unwrap();
            let server = fake_app(listener, move |_, _| {
                let mut r = json!({"ok": false, "error": "unauthorized: missing or invalid control token"});
                if let (Some(o), Some(state)) = (r.as_object_mut(), state) {
                    o.insert("state".into(), json!(state));
                }
                r
            });
            let mut remote = Remote::lazy(&addr, false);
            let err = remote.call("engine.execute", json!({"command": "circle", "params": {}})).unwrap_err();
            assert!(err.starts_with("unauthorized"), "{err}");
            assert_eq!(server.join().unwrap(), connections, "{state:?}");
            crate::control_token::revoke(port);
            assert!(remote.token.is_none() && remote.conn.is_none());
        }
    }
    /// A failed mutation write reports uncertain delivery and does not open a retry connection.
    #[test]
    fn failed_mutation_write_is_not_resent() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = listener.local_addr().unwrap().to_string();
        crate::control_token::issue(port).unwrap();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            assert!(answer_hello(&mut reader, &mut conn, port));
            let mut line = String::new();
            assert_eq!(reader.read_line(&mut line).unwrap(), 0);
            listener.set_nonblocking(true).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            listener.accept().is_ok()
        });
        let mut remote = Remote::connect(&addr).unwrap();
        remote.conn.as_ref().unwrap().1.shutdown(std::net::Shutdown::Write).unwrap();
        let error = remote.call("engine.execute", json!({"command": "circle", "params": {}})).unwrap_err();
        assert!(error.contains("may or may not have been applied"));
        assert!(!server.join().unwrap(), "a failed mutation write was retried");
        crate::control_token::revoke(port);
        assert!(remote.token.is_none());
    }

    /// Serve connections by the app's line rules (#1925): until a request on a connection has
    /// carried the valid token (`valid(n)` = `Ok(token)` for the n-th request read), a line longer
    /// than `MAX_UNAUTHENTICATED_LINE` is refused; so is a request without the token. `Err(reply)`
    /// answers with `reply` instead (none when null). As in the app, a refusal closes the
    /// connection unless it says in `state` whether the request ran (busy, a timeout); other
    /// requests are answered with their method. Returns the connection, method and length of every
    /// line read, once no new connection comes for a while.
    fn strict_app(
        listener: TcpListener,
        mut valid: impl FnMut(usize) -> Result<String, Value> + Send + 'static,
    ) -> std::thread::JoinHandle<Vec<(usize, String, usize)>> {
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let mut seen = Vec::new();
            for conn_no in 0.. {
                let start = std::time::Instant::now();
                let conn = loop {
                    match listener.accept() {
                        Ok((conn, _)) => break Some(conn),
                        Err(_) if start.elapsed() < Duration::from_millis(500) => std::thread::sleep(Duration::from_millis(10)),
                        Err(_) => break None,
                    }
                };
                let Some(conn) = conn else { break };
                conn.set_nonblocking(false).unwrap();
                let mut reader = BufReader::new(conn.try_clone().unwrap());
                let mut out = conn;
                let mut authed = false;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let len = line.trim_end().len();
                    line.clear();
                    if let Some(reply) = hello_reply(&req, port) {
                        writeln!(out, "{reply}").unwrap();
                        continue;
                    }
                    seen.push((conn_no, req["method"].as_str().unwrap_or_default().to_string(), len));
                    let reply = if !authed && len > crate::control_token::MAX_UNAUTHENTICATED_LINE {
                        json!({"ok": false, "error": "request line too long before a request with the control token"})
                    } else {
                        match valid(seen.len() - 1) {
                            Ok(valid) if req["token"].as_str() == Some(valid.as_str()) => {
                                authed = true;
                                json!({"id": req["id"], "ok": true, "result": req["method"]})
                            }
                            Ok(_) => {
                                json!({"id": req["id"], "ok": false, "error": "unauthorized: missing or invalid control token", "state": "not-run"})
                            }
                            Err(Value::Null) => break,
                            Err(reply) => {
                                // Busy and timeouts come after the token check.
                                authed |= reply.get("state").is_some() && !unauthorized(&reply);
                                reply
                            }
                        }
                    };
                    writeln!(out, "{reply}").unwrap();
                    if reply["ok"] != json!(true) && (reply.get("state").is_none() || unauthorized(&reply)) {
                        break;
                    }
                }
            }
            seen
        })
    }

    /// Parameters that make a request line longer than the server reads before the token check.
    fn long_params() -> Value {
        json!({"command": "text", "params": {"text": "x".repeat(crate::control_token::MAX_UNAUTHENTICATED_LINE)}})
    }

    /// A long request on a new connection goes after a short `ping` with the token, so the server
    /// takes it; later long requests on that connection go straight away, and one on the next
    /// connection again goes after a `ping`.
    #[test]
    fn a_long_request_on_a_new_connection_goes_after_an_authenticating_ping() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let token = crate::control_token::issue(addr.port()).unwrap();
        let server = strict_app(listener, move |_| Ok(token.clone()));
        let mut remote = Remote::lazy(&addr.to_string(), false);
        let mut got = vec![remote.call("engine.execute", long_params()), remote.call("engine.execute", long_params())];
        // The connection drops (the app restarted, say); the client connects again.
        remote.conn = None;
        got.push(remote.call("engine.execute", long_params()));
        drop(remote);
        let seen = server.join().unwrap();
        crate::control_token::revoke(addr.port());
        assert_eq!(got, vec![Ok(json!("engine.execute")); 3]);
        let methods: Vec<(usize, &str)> = seen.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
        assert_eq!(methods, [(0, "ping"), (0, "engine.execute"), (0, "engine.execute"), (1, "ping"), (1, "engine.execute")]);
        assert!(seen[0].2 <= crate::control_token::MAX_UNAUTHENTICATED_LINE, "{seen:?}");
    }

    /// When the `ping` before a long request is refused (a stale token, #2087), the long request
    /// isn't sent on that connection; it is sent once, on a new connection, with the new token.
    #[test]
    fn a_refused_ping_keeps_the_long_request_back_until_the_new_token_is_read() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        crate::control_token::issue(addr.port()).unwrap();
        let mut fresh = String::new();
        let server = strict_app(listener, move |n| {
            if n == 0 {
                // The app starts and writes its own session's token.
                fresh = crate::control_token::issue(addr.port()).unwrap();
            }
            Ok(fresh.clone())
        });
        let mut remote = Remote::lazy(&addr.to_string(), false);
        let got = remote.call("engine.execute", long_params());
        drop(remote);
        let seen = server.join().unwrap();
        crate::control_token::revoke(addr.port());
        assert_eq!(got, Ok(json!("engine.execute")));
        let methods: Vec<(usize, &str)> = seen.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
        assert_eq!(methods, [(0, "ping"), (1, "ping"), (1, "engine.execute")]);
    }

    /// A lost reply to the `ping` before a long mutation doesn't make the mutation "maybe applied":
    /// it hasn't been sent, so it is sent once on a new connection.
    #[test]
    fn a_lost_ping_reply_leaves_the_long_request_safe_to_send() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let token = crate::control_token::issue(addr.port()).unwrap();
        // The first connection closes after reading the `ping`, without a reply.
        let server = strict_app(listener, move |n| if n == 0 { Err(Value::Null) } else { Ok(token.clone()) });
        let mut remote = Remote::lazy(&addr.to_string(), false);
        let got = remote.call("engine.execute", long_params());
        drop(remote);
        let seen = server.join().unwrap();
        crate::control_token::revoke(addr.port());
        assert_eq!(got, Ok(json!("engine.execute")));
        let methods: Vec<(usize, &str)> = seen.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
        assert_eq!(methods, [(0, "ping"), (1, "ping"), (1, "engine.execute")]);
    }

    /// A refusal that closes the connection (here every connection slot is taken) never leaves a
    /// mutation "maybe applied": a long one refused at its `ping` isn't sent, the next request goes
    /// on a new connection, and a long request after a refused short one authenticates first.
    #[test]
    fn a_refusal_that_closes_the_connection_leaves_no_mutation_in_doubt() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let token = crate::control_token::issue(addr.port()).unwrap();
        let full = json!({"ok": false, "error": "too many control connections"});
        let server = strict_app(listener, move |n| if n < 2 { Err(full.clone()) } else { Ok(token.clone()) });
        let mut remote = Remote::lazy(&addr.to_string(), false);
        let short = json!({"command": "circle", "params": {}});
        let got = [remote.call("engine.execute", long_params()), remote.call("engine.execute", short), remote.call("engine.execute", long_params())];
        drop(remote);
        let seen = server.join().unwrap();
        crate::control_token::revoke(addr.port());
        let full = Err("too many control connections".to_string());
        assert_eq!(got, [full.clone(), full, Ok(json!("engine.execute"))]);
        let methods: Vec<(usize, &str)> = seen.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
        assert_eq!(methods, [(0, "ping"), (1, "engine.execute"), (2, "ping"), (2, "engine.execute")]);
    }

    /// When the retry after a lost `ping` reply sends the long request and its reply is lost too,
    /// a mutation is reported as maybe applied (and not sent again); a read-only request isn't.
    #[test]
    fn a_lost_reply_on_the_retry_still_says_a_mutation_may_have_been_applied() {
        for (method, warned) in [("engine.execute", true), ("drawing.inspect", false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let token = crate::control_token::issue(addr.port()).unwrap();
            // The first `ping` and then the request on the retry's connection go unanswered.
            let server = strict_app(listener, move |n| if n == 1 { Ok(token.clone()) } else { Err(Value::Null) });
            let mut remote = Remote::lazy(&addr.to_string(), false);
            let got = remote.call(method, long_params());
            drop(remote);
            let seen = server.join().unwrap();
            crate::control_token::revoke(addr.port());
            let err = got.unwrap_err();
            assert_eq!(err.contains("may or may not have been applied"), warned, "{method}: {err}");
            let methods: Vec<(usize, &str)> = seen.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
            assert_eq!(methods, [(0, "ping"), (1, "ping"), (1, method)], "sent once");
        }
    }

    /// A `ping` that passed the token check but timed out in the app (it may have run) still lets
    /// the long request through on that connection, instead of reporting it as maybe applied.
    #[test]
    fn a_ping_that_timed_out_after_the_token_check_lets_the_long_request_through() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let token = crate::control_token::issue(addr.port()).unwrap();
        let server =
            strict_app(
                listener,
                move |n| if n == 0 { Err(json!({"ok": false, "error": "timeout", "state": "may-have-run"})) } else { Ok(token.clone()) },
            );
        let mut remote = Remote::lazy(&addr.to_string(), false);
        let got = remote.call("engine.execute", long_params());
        drop(remote);
        let seen = server.join().unwrap();
        crate::control_token::revoke(addr.port());
        assert_eq!(got, Ok(json!("engine.execute")));
        let methods: Vec<(usize, &str)> = seen.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
        assert_eq!(methods, [(0, "ping"), (0, "engine.execute")]);
    }
}
