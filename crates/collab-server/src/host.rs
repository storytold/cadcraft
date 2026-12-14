//! A WebSocket host for the live relay: the network half a page dials.
//!
//! The room, the contract and the journal are [`LiveRelay`]; this module is the socket a browser
//! can reach. A connection reads one RFC 6455 upgrade, then the shared wire frames
//! ([`ClientMsg`]/[`ServerMsg`]): `auth` first names the identity, and each `live` frame carries one
//! [`LiveCall`] and returns its [`LiveAnswer`]. The token scheme is the development host's own
//! (`edit.<subject>` / `view.<subject>`); a cabinet's signed ticket and ACL stay with the host that
//! embeds this listener.
//!
//! A client's replica that the journal no longer reaches needs a snapshot. The host sends the
//! snapshot as wire frames (512 KiB chunks) ahead of the join answer, and the joining client
//! assembles them, replaces its replica and applies the tail after the snapshot's version.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cadcraft_collab_client::{
    APP, ClientMsg, LiveAnswer, LiveCall, LiveEntry as WireEntry, LiveError, LiveJoin, LiveLock as WireLock, LivePeer as WirePeer,
    LivePresence as WirePresence, ServerMsg, SnapshotChunk, split_snapshot,
};
use craft_live::{DocumentId, Join, JoinRequest, Lock, Presence as _, PresenceError, Role, Sequence, Session as LiveSession, SessionId};

use crate::live::LiveRelay;

/// The longest request head accepted before the upgrade.
const MAX_HEAD: usize = 16 * 1024;
/// The longest frame accepted, the same limit the relay meters its commands against.
const MAX_FRAME: usize = crate::metrics::MAX_FRAME_BYTES;
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Who a token names, as this development host resolves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The cabinet subject.
    pub actor: String,
    /// What the relay stamps on the participant.
    pub role: Role,
}

/// `edit.<subject>` or `view.<subject>`: the development host's token. A cabinet's token scheme
/// replaces this by embedding the listener with its own [`Identity`].
pub fn identify(token: &str) -> Option<Identity> {
    let (role, actor) = token.split_once('.')?;
    let role = match role {
        "edit" => Role::Edit,
        "view" => Role::View,
        _ => return None,
    };
    (!actor.trim().is_empty()).then(|| Identity { actor: actor.trim().to_owned(), role })
}

/// Serve the relay until the listener is closed: `GET /healthz` answers `ok`, `GET /close` ends
/// every open socket (the development host's way to make a page reconnect), and every other
/// request upgrades and speaks the room's wire.
pub fn serve(relay: Arc<LiveRelay>, document: DocumentId, listener: TcpListener) -> io::Result<()> {
    let sockets: Arc<Mutex<HashMap<u64, TcpStream>>> = Arc::new(Mutex::new(HashMap::new()));
    for (next, accepted) in listener.incoming().enumerate() {
        let stream = accepted?;
        let id = next as u64;
        if let Ok(clone) = stream.try_clone()
            && let Ok(mut open) = sockets.lock()
        {
            open.insert(id, clone);
        }
        let relay = Arc::clone(&relay);
        let document = document.clone();
        let open = Arc::clone(&sockets);
        let spawned = std::thread::Builder::new().name("cadcraft-relay-host".into()).spawn(move || {
            let result = handle(stream, &relay, &document, id, &open);
            if let Ok(mut open) = open.lock() {
                open.remove(&id);
            }
            if let Err(error) = result {
                eprintln!("cadcraft-relay: a connection ended: {error}");
            }
        });
        std::mem::drop(spawned);
    }
    Ok(())
}

/// How long a socket may sit idle; a page's own poll is far shorter.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

fn handle(mut stream: TcpStream, relay: &LiveRelay, document: &DocumentId, id: u64, open: &Mutex<HashMap<u64, TcpStream>>) -> io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_nodelay(true)?;
    let head = read_head(&mut stream)?;
    let first = head.lines().next().unwrap_or_default();
    if first.starts_with("GET /healthz ") {
        let body = b"{\"ok\":true}";
        let response = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
        stream.write_all(response.as_bytes())?;
        stream.write_all(body)?;
        return Ok(());
    }
    if first.starts_with("GET /close") {
        let mut closed = 0u64;
        if let Ok(sockets) = open.lock() {
            for (socket_id, socket) in sockets.iter() {
                if *socket_id != id && socket.shutdown(Shutdown::Both).is_ok() {
                    closed += 1;
                }
            }
        }
        let body = format!("{{\"closed\":{closed}}}");
        let response = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
        stream.write_all(response.as_bytes())?;
        stream.write_all(body.as_bytes())?;
        return Ok(());
    }
    let Some(key) = header(&head, "sec-websocket-key") else {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")?;
        return Ok(());
    };
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {}\r\n\r\n",
        accept_key(&key)
    );
    stream.write_all(response.as_bytes())?;

    let mut state = State::default();
    loop {
        let Some((opcode, payload)) = read_frame(&mut stream)? else { return Ok(()) };
        match opcode {
            0x8 => {
                let _ = write_frame(&mut stream, 0x8, &[]);
                return Ok(());
            }
            0x9 => {
                write_frame(&mut stream, 0xA, &payload)?;
            }
            0xA => {}
            0x1 | 0x2 => {
                for answer in message(&payload, relay, document, &mut state) {
                    write_frame(&mut stream, 0x1, &answer)?;
                }
            }
            _ => return Ok(()),
        }
    }
}

#[derive(Default)]
struct State {
    identity: Option<Identity>,
}

/// The frames one client frame is owed: snapshot chunks first (a join behind the compacted
/// journal), then the answer itself. The auth frame is the only one answered before an identity
/// is known; a refused identity closes the answer without a session.
fn message(bytes: &[u8], relay: &LiveRelay, document: &DocumentId, state: &mut State) -> Vec<Vec<u8>> {
    let message = match ClientMsg::decode(bytes) {
        Ok(message) => message,
        Err(error) => return error_frame("protocol", &format!("cannot decode the frame: {error}")).into_iter().collect(),
    };
    match message {
        ClientMsg::Auth { token, app, doc, .. } => {
            if app != APP {
                return error_frame("wrong_app", "the token belongs to another application").into_iter().collect();
            }
            if doc != document.as_str() {
                return error_frame("wrong_doc", "the token is for another document").into_iter().collect();
            }
            let Some(identity) = identify(token.expose()) else {
                return error_frame("unauthorized", "the token is not one this host issued").into_iter().collect();
            };
            state.identity = Some(identity.clone());
            let welcome = ServerMsg::Welcome {
                actor: identity.actor.clone(),
                session_id: identity.actor,
                role: crate::live::adapter_role(identity.role),
                app: app.clone(),
                version: relay.version(),
                expires_at: now_s() + 3_600,
            };
            welcome.encode().ok().into_iter().collect()
        }
        ClientMsg::Live { id, call } => {
            let Some(identity) = state.identity.clone() else {
                return error_frame("unauthorized", "the first frame must be auth").into_iter().collect();
            };
            let mut chunks = Vec::new();
            let answer = match LiveCall::decode(&call) {
                Ok(call) => answer(call, relay, document, &identity, &mut chunks),
                Err(error) => LiveAnswer::Refused { error: LiveError::Invalid { message: format!("cannot decode the call: {error}") } },
            };
            let mut frames = Vec::with_capacity(chunks.len() + 1);
            for chunk in chunks {
                match ServerMsg::Snapshot(chunk).encode() {
                    Ok(frame) => frames.push(frame),
                    Err(_) => return error_frame("protocol", "the snapshot chunk does not encode").into_iter().collect(),
                }
            }
            let Ok(answer) = answer.encode() else {
                return error_frame("protocol", "the answer does not encode").into_iter().collect();
            };
            match (ServerMsg::Live { id, answer }).encode() {
                Ok(frame) => frames.push(frame),
                Err(_) => return error_frame("protocol", "the answer frame does not encode").into_iter().collect(),
            }
            frames
        }
        ClientMsg::Ping { ts } => ServerMsg::Pong { ts }.encode().ok().into_iter().collect(),
        ClientMsg::Leave => {
            state.identity = None;
            ServerMsg::Close { reason: "left the room".into(), retryable: true }.encode().ok().into_iter().collect()
        }
        ClientMsg::Request { .. } => {
            error_frame("unsupported", "this host serves the live envelope, not the legacy request seam").into_iter().collect()
        }
    }
}

fn answer(call: LiveCall, relay: &LiveRelay, document: &DocumentId, identity: &Identity, chunks: &mut Vec<SnapshotChunk>) -> LiveAnswer {
    match call {
        LiveCall::Join { document: requested, display, resume, .. } => {
            if requested != document.as_str() {
                return LiveAnswer::Refused { error: LiveError::Invalid { message: "the call names another document".into() } };
            }
            // The identity the host resolved decides the role; the join's own hint is ignored.
            let request = JoinRequest { display, role: identity.role, resume: join_of(resume) };
            match relay.join_with_snapshot(document, &request) {
                Ok((snapshot, joined)) => {
                    if let Some(snapshot) = snapshot {
                        match snapshot_chunks(&snapshot) {
                            Ok(sent) => chunks.extend(sent),
                            Err(message) => return LiveAnswer::Refused { error: LiveError::Invalid { message } },
                        }
                    }
                    LiveAnswer::Joined {
                        session: joined.session.as_str().to_owned(),
                        peer: WirePeer::from(joined.peer),
                        relay: joined.relay.as_str().to_owned(),
                        sequence: joined.sequence.0,
                        replica: joined.replica.0,
                        resumed: joined.resumed,
                        tail: joined.tail.iter().map(WireEntry::from).collect(),
                        locks: joined.locks.into_iter().map(WireLock::from).collect(),
                    }
                }
                Err(error) => LiveAnswer::Refused { error: error.into() },
            }
        }
        LiveCall::Acquire { session, scope, ttl_ms, .. } => {
            match relay.acquire(document, &SessionId::new(session), &craft_live::Scope::new(scope), ttl_ms) {
                Ok(lock) => lock_answer(lock),
                Err(error) => LiveAnswer::Refused { error: error.into() },
            }
        }
        LiveCall::Refresh { session, scope, ttl_ms, .. } => {
            match relay.refresh(document, &SessionId::new(session), &craft_live::Scope::new(scope), ttl_ms) {
                Ok(lock) => lock_answer(lock),
                Err(error) => LiveAnswer::Refused { error: error.into() },
            }
        }
        LiveCall::Release { session, scope, .. } => match relay.release(document, &SessionId::new(session), &craft_live::Scope::new(scope)) {
            Ok(()) => LiveAnswer::Done,
            Err(error) => LiveAnswer::Refused { error: error.into() },
        },
        LiveCall::Submit { session, body, .. } => match relay.submit(document, &SessionId::new(session), body.into()) {
            Ok(sequence) => LiveAnswer::Sequence { sequence: sequence.0 },
            Err(error) => LiveAnswer::Refused { error: error.into() },
        },
        LiveCall::Leave { session, .. } => match LiveSession::leave(relay, document, &SessionId::new(session)) {
            Ok(()) => LiveAnswer::Done,
            Err(error) => LiveAnswer::Refused { error: error.into() },
        },
        LiveCall::Publish { session, kind, payload, .. } => match relay.publish(document, &SessionId::new(session), &kind, payload) {
            Ok(()) => LiveAnswer::Done,
            Err(error) => LiveAnswer::Refused { error: presence_error(error) },
        },
        LiveCall::Presence { .. } => match relay.snapshot(document) {
            Ok(peers) => LiveAnswer::Presence { peers: peers.into_iter().map(WirePresence::from).collect() },
            Err(error) => LiveAnswer::Refused { error: presence_error(error) },
        },
        LiveCall::LeavePresence { session, .. } => match craft_live::Presence::leave(relay, document, &SessionId::new(session)) {
            Ok(()) => LiveAnswer::Done,
            Err(error) => LiveAnswer::Refused { error: presence_error(error) },
        },
        LiveCall::CreateText { .. } | LiveCall::ApplyText { .. } | LiveCall::ReadText { .. } => {
            LiveAnswer::Refused { error: LiveError::Invalid { message: "this host does not serve the text surface".into() } }
        }
    }
}

/// The adapter's role, on the wire.
fn join_of(resume: LiveJoin) -> Join {
    match resume {
        LiveJoin::New => Join::New,
        LiveJoin::After { sequence } => Join::After(Sequence(sequence)),
        LiveJoin::Session { session } => Join::Session(SessionId::new(session)),
    }
}

fn lock_answer(lock: Lock) -> LiveAnswer {
    let lock = WireLock::from(lock);
    LiveAnswer::Lock { scope: lock.scope, session: lock.session, expires_in_ms: lock.expires_in_ms }
}

fn presence_error(error: PresenceError) -> LiveError {
    match error {
        PresenceError::Absent => LiveError::Absent,
        PresenceError::UnknownSession => LiveError::UnknownSession,
    }
}

/// Frame a snapshot as chunks: the drawing travels as the change set from an empty drawing, the
/// same shape every tail frame uses, so a peer that speaks this adapter assembles the bytes and
/// applies them without a file codec.
fn snapshot_chunks(snapshot: &crate::room::Snapshot) -> Result<Vec<SnapshotChunk>, String> {
    let mut registry = cadcraft_collab::TableRegistry::new();
    let changes =
        cadcraft_collab::diff_all(&cadcraft_doc::Drawing::new_metric(), &snapshot.drawing, &mut registry, &cadcraft_collab::TableRenames::default())
            .map_err(|error| format!("the snapshot does not encode: {error}"))?;
    let bytes = serde_json::to_vec(&changes).map_err(|error| format!("the snapshot does not encode: {error}"))?;
    Ok(split_snapshot(snapshot.version, &bytes))
}

fn error_frame(code: &str, message: &str) -> Option<Vec<u8>> {
    ServerMsg::Error { code: code.to_owned(), message: message.to_owned(), retryable: false }.encode().ok()
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

fn read_head(stream: &mut TcpStream) -> io::Result<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while head.len() < MAX_HEAD {
        stream.read_exact(&mut byte)?;
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            return String::from_utf8(head).map_err(|_| io::Error::from(io::ErrorKind::InvalidData));
        }
    }
    Err(io::Error::from(io::ErrorKind::InvalidData))
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().to_owned())
}

fn accept_key(key: &str) -> String {
    base64(&sha1(format!("{key}{GUID}").as_bytes()))
}

/// One client frame. Clients mask every frame; an unmasked one is a broken peer, not a guess.
fn read_frame(stream: &mut TcpStream) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 2];
    match stream.read_exact(&mut head) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let opcode = head[0] & 0x0f;
    if head[0] & 0x80 == 0 || head[1] & 0x80 == 0 {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let length = match head[1] & 0x7f {
        126 => {
            let mut extended = [0u8; 2];
            stream.read_exact(&mut extended)?;
            usize::from(u16::from_be_bytes(extended))
        }
        127 => {
            let mut extended = [0u8; 8];
            stream.read_exact(&mut extended)?;
            usize::try_from(u64::from_be_bytes(extended)).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?
        }
        short => usize::from(short),
    };
    if length > MAX_FRAME {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let mut mask = [0u8; 4];
    stream.read_exact(&mut mask)?;
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload)?;
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    Ok(Some((opcode, payload)))
}

fn write_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x80 | opcode);
    let length = payload.len();
    if length < 126 {
        frame.push(length as u8);
    } else if length <= usize::from(u16::MAX) {
        frame.push(126);
        frame.extend_from_slice(&(length as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(length as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut words = [0u32; 80];
        for (index, chunk) in block.chunks(4).enumerate().take(16) {
            words[index] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for index in 16..80 {
            words[index] = (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (state[0], state[1], state[2], state[3], state[4]);
        for (index, word) in words.iter().enumerate() {
            let (function, constant) = match index {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a.rotate_left(5).wrapping_add(function).wrapping_add(e).wrapping_add(constant).wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bytes = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let value = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
        out.push(ALPHABET[(value >> 18) as usize & 0x3F] as char);
        out.push(ALPHABET[(value >> 12) as usize & 0x3F] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(value >> 6) as usize & 0x3F] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[value as usize & 0x3F] as char } else { '=' });
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_handshake_key_matches_rfc_6455() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        assert_eq!(sha1(b"abc").iter().map(|b| format!("{b:02x}")).collect::<String>(), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn a_development_token_names_the_actor_and_the_stamped_role() {
        assert_eq!(identify("edit.ann"), Some(Identity { actor: "ann".into(), role: Role::Edit }));
        assert_eq!(identify("view.vic").map(|identity| identity.role), Some(Role::View));
        assert_eq!(identify("owner.ann"), None);
        assert_eq!(identify("edit."), None);
    }
}
