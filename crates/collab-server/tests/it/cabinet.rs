//! The cabinet's HTTP surface and the TLS listener a host terminates it with: health, version and
//! a join token behind the service token, then the same answers over a self-signed handshake.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use cadcraft_collab_server::{Cabinet, Counters, Health, JoinToken, Limits, Listener, MAX_HEAD, TlsListener, TokenRefusal, Version, serve_one};

struct Host;

impl Cabinet for Host {
    fn health(&self) -> Health {
        Health { sequence: 7, version: 6, sessions: 2 }
    }

    fn version(&self) -> Version {
        Version { server: "0.22.0", contract: "1" }
    }

    fn join_token(&self, service: &str, session: &str) -> Result<JoinToken, TokenRefusal> {
        match service {
            "cabinet-service" => Ok(JoinToken { token: format!("{session}:editor"), expires_at_ms: 42 }),
            _ => Err(TokenRefusal::forbidden("the token is not the cabinet's")),
        }
    }
}

/// A request and its answer in memory, so the endpoint is exercised without a socket.
#[derive(Default)]
struct Memory {
    request: Vec<u8>,
    sent: usize,
    answer: Vec<u8>,
}

impl Read for Memory {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = &self.request[self.sent..];
        let taken = left.len().min(buffer.len());
        buffer[..taken].copy_from_slice(&left[..taken]);
        self.sent += taken;
        Ok(taken)
    }
}

impl Write for Memory {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.answer.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn ask(request: &str) -> String {
    let mut memory = Memory { request: request.as_bytes().to_vec(), ..Memory::default() };
    serve_one(&Host, &mut memory).expect("the request is served");
    String::from_utf8(memory.answer).expect("the answer is UTF-8")
}

fn tls_files(name: &str) -> (PathBuf, PathBuf) {
    let directory = std::env::temp_dir().join(format!("cadcraft-tls-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("the temporary directory is created");
    (directory.join("certificate.pem"), directory.join("key.pem"))
}

#[test]
fn health_and_version_are_public_json() {
    let health = ask("GET /healthz HTTP/1.1\r\nHost: cad\r\n\r\n");
    assert!(health.starts_with("HTTP/1.1 200 OK\r\n"), "{health}");
    assert!(health.contains("\"status\":\"ok\""));
    assert!(health.contains("\"sequence\":7"));
    assert!(health.contains("\"sessions\":2"));

    let version = ask("GET /v1/version?probe=1 HTTP/1.1\r\n\r\n");
    assert!(version.contains("\"server\":\"0.22.0\""));
    assert!(version.contains("\"contract\":\"1\""));
}

#[test]
fn a_join_token_needs_the_cabinets_service_token() {
    let missing = ask("POST /v1/sessions/plan/join-token HTTP/1.1\r\n\r\n");
    assert!(missing.starts_with("HTTP/1.1 401 Unauthorized"), "{missing}");

    let wrong = ask("POST /v1/sessions/plan/join-token HTTP/1.1\r\nauthorization: Bearer nope\r\n\r\n");
    assert!(wrong.starts_with("HTTP/1.1 403 Forbidden"), "{wrong}");

    let granted = ask("POST /v1/sessions/plan/join-token HTTP/1.1\r\nAuthorization: Bearer cabinet-service\r\n\r\n");
    assert!(granted.starts_with("HTTP/1.1 200 OK"), "{granted}");
    assert!(granted.contains("\"token\":\"plan:editor\""));
    assert!(granted.contains("\"expiresAt\":42"));
}

#[test]
fn an_unknown_route_and_a_malformed_request_are_refused() {
    assert!(ask("GET /nope HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404 Not Found"));
    assert!(ask("DELETE /healthz HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400 Bad Request"));
    let oversized = format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(MAX_HEAD + 1));
    assert!(ask(&oversized).starts_with("HTTP/1.1 431"));
}

#[test]
fn the_listener_answers_one_request_over_tcp() {
    let listener = Listener::bind(Host, "127.0.0.1:0").expect("the listener binds");
    let address = listener.local_addr().expect("the port is resolved");
    let server = thread::spawn(move || listener.accept_once());

    let mut stream = TcpStream::connect(address).expect("the client connects");
    stream.write_all(b"GET /healthz HTTP/1.1\r\nHost: cad\r\n\r\n").expect("the request is sent");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("the answer is read");

    server.join().expect("the listener thread finishes").expect("the connection is answered");
    assert!(answer.contains("\"version\":6"), "{answer}");
}

#[test]
fn the_tls_listener_handshakes_on_a_self_signed_certificate() {
    let (certificate, key) = tls_files("handshake");
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("a self-signed certificate is generated");
    std::fs::write(&certificate, cert.pem()).expect("the certificate is written");
    std::fs::write(&key, signing_key.serialize_pem()).expect("the key is written");

    let listener = TlsListener::bind(Host, "127.0.0.1:0", &certificate, &key).expect("the TLS listener binds");
    let address = listener.local_addr().expect("the port is resolved");
    let server = thread::spawn(move || listener.accept_once());

    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.der().clone()).expect("the self-signed certificate is a root");
    let config = rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
    let name = "localhost".try_into().expect("localhost is a DNS name");
    let connection = rustls::ClientConnection::new(Arc::new(config), name).expect("the client connection is built");
    let mut stream = rustls::StreamOwned::new(connection, TcpStream::connect(address).expect("the client connects"));
    stream.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n").expect("the request is sent");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("the answer is read");

    server.join().expect("the listener thread finishes").expect("the handshake and the request are served");
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert!(answer.contains("\"sessions\":2"));
}

#[test]
fn the_scrape_is_public_text_without_a_token() {
    let answer = ask("GET /metrics?probe=1 HTTP/1.1\r\nHost: cad\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert!(answer.contains("Content-Type: text/plain; version=0.0.4"), "{answer}");
    assert!(answer.contains("# TYPE cadcraft_relay_commands_accepted_total counter"), "{answer}");
    assert!(answer.contains("cadcraft_relay_sessions 0"), "an unwired host publishes zeros, not a guess");
    assert!(!answer.to_lowercase().contains("authorization"), "the scrape carries no credential");
}

#[test]
fn a_refused_ticket_and_a_connection_above_the_limit_are_counted() {
    let counters = Counters::shared();
    let listener = Listener::metered(Host, "127.0.0.1:0", Arc::clone(&counters), Limits { max_connections: 4 }).expect("the listener binds");
    let address = listener.local_addr().expect("the port is resolved");
    let server = thread::spawn(move || listener.accept_once());
    let mut stream = TcpStream::connect(address).expect("the client connects");
    stream.write_all(b"POST /v1/sessions/plan/join-token HTTP/1.1\r\nHost: cad\r\n\r\n").expect("the request is sent");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("the answer is read");
    server.join().expect("the listener thread finishes").expect("the connection is answered");
    assert!(answer.starts_with("HTTP/1.1 401 Unauthorized"), "{answer}");
    assert_eq!(counters.snapshot().tickets_refused, 1, "a refused join token is counted");
    assert_eq!(counters.live_peers(), 0, "an answered connection is no longer a peer");

    let full = Listener::metered(Host, "127.0.0.1:0", Arc::clone(&counters), Limits { max_connections: 0 }).expect("the listener binds");
    let address = full.local_addr().expect("the port is resolved");
    let server = thread::spawn(move || full.accept_once());
    let mut stream = TcpStream::connect(address).expect("the client connects");
    stream.write_all(b"GET /healthz HTTP/1.1\r\nHost: cad\r\n\r\n").expect("the request is sent");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("the answer is read");
    server.join().expect("the listener thread finishes").expect("the connection is answered");
    assert!(answer.starts_with("HTTP/1.1 503 Service Unavailable"), "{answer}");
    assert_eq!(counters.snapshot().connections_refused, 1, "the refusal is visible in the scrape");
}
