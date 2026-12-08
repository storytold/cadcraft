//! A native RFC 6455 client over `std::net`: it masks its writes, answers pings and treats a close
//! as a disconnect. `wss://` is the host's TLS link; SHA-1 and base64 keep the dependency list
//! unchanged and have known-vector tests.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Duration;

use super::link::{Link, LinkError, LinkEvent};

const READ_POLL: Duration = Duration::from_millis(100);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_MESSAGE: usize = 16 * 1024 * 1024;
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The native link. The worker thread owns the socket; this handle is the channel pair.
pub struct WsLink {
    outgoing: Option<Sender<Vec<u8>>>,
    incoming: Receiver<LinkEvent>,
    reported_close: bool,
}

impl WsLink {
    /// Dial `ws://host[:port]/path`; a refused connect is returned before any auth is written.
    pub fn connect(url: &str) -> Result<Self, LinkError> {
        let target = Target::parse(url)?;
        let (outgoing, out_rx) = mpsc::channel();
        let (in_tx, incoming) = mpsc::channel();
        let join = thread::Builder::new()
            .name("cadcraft-collab-ws".into())
            .spawn(move || worker(target, out_rx, in_tx))
            .map_err(|error| LinkError::Io(error.to_string()))?;
        std::mem::drop(join);
        Ok(WsLink { outgoing: Some(outgoing), incoming, reported_close: false })
    }
}

impl Link for WsLink {
    fn send(&mut self, bytes: Vec<u8>) -> Result<(), LinkError> {
        let Some(outgoing) = &self.outgoing else { return Err(LinkError::Closed) };
        outgoing.send(bytes).map_err(|_| LinkError::Closed)
    }

    fn poll(&mut self) -> Option<LinkEvent> {
        match self.incoming.try_recv() {
            Ok(event) => {
                if matches!(event, LinkEvent::Closed { .. }) {
                    self.reported_close = true;
                }
                Some(event)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => (!self.reported_close).then(|| {
                self.reported_close = true;
                LinkEvent::Closed { reason: "the socket worker stopped".into() }
            }),
        }
    }

    fn close(&mut self) {
        self.outgoing = None;
    }
}

struct Target {
    host: String,
    port: u16,
    path: String,
}

impl Target {
    fn parse(url: &str) -> Result<Self, LinkError> {
        let rest = url.strip_prefix("ws://").ok_or_else(|| LinkError::Url("only ws:// is dialed here".into()))?;
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse::<u16>().map_err(|_| LinkError::Url("the port is not a number".into()))?),
            None => (authority, 80),
        };
        if host.is_empty() {
            return Err(LinkError::Url("the host is empty".into()));
        }
        Ok(Target { host: host.to_string(), port, path: path.to_string() })
    }
}

#[allow(clippy::cognitive_complexity)]
fn worker(target: Target, outgoing: Receiver<Vec<u8>>, incoming: Sender<LinkEvent>) {
    let mut stream = match TcpStream::connect((target.host.as_str(), target.port)) {
        Ok(stream) => stream,
        Err(error) => {
            let _ = incoming.send(LinkEvent::Closed { reason: format!("connect failed: {error}") });
            return;
        }
    };
    let _ = stream.set_nodelay(true);
    if let Err(reason) = handshake(&mut stream, &target) {
        let _ = incoming.send(LinkEvent::Closed { reason });
        return;
    }
    let _ = stream.set_read_timeout(Some(READ_POLL));
    if incoming.send(LinkEvent::Open).is_err() {
        return;
    }
    loop {
        loop {
            match outgoing.try_recv() {
                Ok(payload) => {
                    if let Err(error) = write_frame(&mut stream, 0x2, &payload) {
                        let _ = incoming.send(LinkEvent::Closed { reason: error.to_string() });
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        match read_message(&mut stream) {
            Ok(Some((0x1 | 0x2, payload))) => {
                if incoming.send(LinkEvent::Bytes(payload)).is_err() {
                    return;
                }
            }
            Ok(Some((0x8, _))) => {
                let _ = write_frame(&mut stream, 0x8, &[]);
                let _ = incoming.send(LinkEvent::Closed { reason: "the room closed the socket".into() });
                return;
            }
            Ok(Some((0x9, payload))) => {
                if let Err(error) = write_frame(&mut stream, 0xA, &payload) {
                    let _ = incoming.send(LinkEvent::Closed { reason: error.to_string() });
                    return;
                }
            }
            Ok(_) => {}
            Err(error) => {
                let _ = incoming.send(LinkEvent::Closed { reason: error.to_string() });
                return;
            }
        }
    }
}

fn handshake(stream: &mut TcpStream, target: &Target) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let key = base64(&random_bytes(16));
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n",
        target.path, target.host, target.port, key
    );
    stream.write_all(request.as_bytes()).map_err(|error| error.to_string())?;
    let mut response = Vec::new();
    let mut chunk = [0u8; 512];
    while !response.windows(4).any(|window| window == b"\r\n\r\n".as_slice()) {
        let read = stream.read(&mut chunk).map_err(|error| error.to_string())?;
        if read == 0 || response.len() > 16 * 1024 {
            return Err("the handshake response is incomplete".into());
        }
        response.extend_from_slice(&chunk[..read]);
    }
    let response = String::from_utf8_lossy(&response);
    if !response.lines().next().is_some_and(|line| line.contains(" 101 ")) {
        return Err("the server did not answer 101".into());
    }
    let accept = response.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim().eq_ignore_ascii_case("sec-websocket-accept").then(|| value.trim().to_string())
    });
    (accept.as_deref() == Some(accept_key(&key).as_str())).then_some(()).ok_or_else(|| "the handshake accept key does not match".into())
}

/// The RFC 6455 accept value for a client key; the handshake and its test share it.
fn accept_key(key: &str) -> String {
    base64(&sha1(format!("{key}{GUID}").as_bytes()))
}

fn write_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x80 | opcode);
    let length = payload.len();
    if length < 126 {
        frame.push(0x80 | length as u8);
    } else if length <= usize::from(u16::MAX) {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(length as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(length as u64).to_be_bytes());
    }
    let mask = random_bytes(4);
    frame.extend_from_slice(&mask);
    frame.extend(payload.iter().enumerate().map(|(index, byte)| byte ^ mask[index % 4]));
    stream.write_all(&frame)
}

/// `None` means the poll window elapsed before a frame started. A fragmented data message is
/// refused: this protocol never sends one, and silently joining it would hide a broken peer.
fn read_message(stream: &mut TcpStream) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 2];
    if !read_or_idle(stream, &mut head)? {
        return Ok(None);
    }
    let fin = head[0] & 0x80 != 0;
    let opcode = head[0] & 0x0f;
    if head[1] & 0x80 != 0 || (!fin && opcode < 0x8) {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let length = match head[1] & 0x7f {
        126 => {
            let mut extended = [0u8; 2];
            read_full(stream, &mut extended)?;
            usize::from(u16::from_be_bytes(extended))
        }
        127 => {
            let mut extended = [0u8; 8];
            read_full(stream, &mut extended)?;
            usize::try_from(u64::from_be_bytes(extended)).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?
        }
        short => usize::from(short),
    };
    if length > MAX_MESSAGE {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let mut payload = vec![0u8; length];
    read_full(stream, &mut payload)?;
    Ok(Some((opcode, payload)))
}

fn read_or_idle(stream: &mut TcpStream, buffer: &mut [u8]) -> io::Result<bool> {
    loop {
        match stream.read(buffer) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(read) => return read_full(stream, &mut buffer[read..]).map(|()| true),
            Err(error) if is_idle(&error) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

fn read_full(stream: &mut TcpStream, buffer: &mut [u8]) -> io::Result<()> {
    let mut filled = 0;
    while filled < buffer.len() {
        match stream.read(&mut buffer[filled..]) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(read) => filled += read,
            Err(error) if is_idle(&error) || error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn is_idle(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

fn random_bytes(count: usize) -> Vec<u8> {
    (0..count)
        .map(|index| {
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_usize(index);
            hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_nanos()));
            hasher.finish() as u8
        })
        .collect()
}

/// SHA-1 (FIPS 180-4); only the handshake uses it.
#[allow(clippy::needless_range_loop, clippy::cognitive_complexity)]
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
    let mut digest = [0u8; 20];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bytes = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let value = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
        out.push(BASE64[(value >> 18) as usize & 63] as char);
        out.push(BASE64[(value >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { BASE64[(value >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { BASE64[value as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{WsLink, accept_key, sha1};
    use crate::transport::{Link, LinkEvent};

    #[test]
    fn sha1_matches_the_known_vectors() {
        assert_eq!(hex(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn the_rfc_handshake_accept_key_is_reproduced() {
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        assert_eq!(accept_key(key), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    fn hex(bytes: [u8; 20]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().concat()
    }

    #[test]
    fn the_native_link_dials_a_local_room() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let request = read_headers(&mut stream);
            let key = header(&request, "sec-websocket-key").unwrap();
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                accept_key(&key)
            );
            stream.write_all(response.as_bytes()).unwrap();
            let request = read_client_frame(&mut stream);
            write_server_frame(&mut stream, b"{\"type\":\"pong\",\"ts\":7}");
            request
        });

        let mut link = WsLink::connect(&format!("ws://{address}/ws")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let opened = wait(&mut link, &deadline, |event| matches!(event, LinkEvent::Open));
        assert!(opened.is_some(), "the handshake completed");

        link.send(b"hello".to_vec()).unwrap();
        let answer = wait(&mut link, &deadline, |event| matches!(event, LinkEvent::Bytes(_)));
        assert_eq!(answer, Some(b"{\"type\":\"pong\",\"ts\":7}".to_vec()));
        assert_eq!(server.join().unwrap(), b"hello".to_vec());
    }

    fn wait(link: &mut WsLink, deadline: &Instant, wanted: impl Fn(&LinkEvent) -> bool) -> Option<Vec<u8>> {
        while Instant::now() < *deadline {
            if let Some(event) = link.poll() {
                if wanted(&event) {
                    return match event {
                        LinkEvent::Bytes(bytes) => Some(bytes),
                        _ => Some(Vec::new()),
                    };
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        None
    }

    fn read_headers(stream: &mut TcpStream) -> String {
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 256];
        while !bytes.windows(4).any(|window| window == b"\r\n\r\n".as_slice()) {
            let read = stream.read(&mut chunk).unwrap();
            assert!(read > 0, "the request is complete");
            bytes.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8(bytes).unwrap()
    }

    fn header(request: &str, name: &str) -> Option<String> {
        request.lines().find_map(|line| {
            let (header, value) = line.split_once(':')?;
            header.trim().eq_ignore_ascii_case(name).then(|| value.trim().to_string())
        })
    }

    fn read_client_frame(stream: &mut TcpStream) -> Vec<u8> {
        let mut head = [0u8; 2];
        stream.read_exact(&mut head).unwrap();
        assert_eq!(head[0], 0x82, "one binary frame");
        assert_eq!(head[1] & 0x80, 0x80, "a client masks");
        let length = match head[1] & 0x7f {
            126 => {
                let mut extended = [0u8; 2];
                stream.read_exact(&mut extended).unwrap();
                usize::from(u16::from_be_bytes(extended))
            }
            short => usize::from(short),
        };
        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask).unwrap();
        let mut payload = vec![0u8; length];
        stream.read_exact(&mut payload).unwrap();
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
        payload
    }

    fn write_server_frame(stream: &mut TcpStream, payload: &[u8]) {
        let mut frame = vec![0x81];
        if payload.len() < 126 {
            frame.push(payload.len() as u8);
        } else {
            frame.push(126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(payload);
        stream.write_all(&frame).unwrap();
    }
}
