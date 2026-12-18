//! The client half of the cabinet's endpoint: the request the cabinet reads, the ticket it
//! answers, and the identity a ticket becomes.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use cadcraft_collab_client::{Auth, Cabinet, CabinetError, JoinTicket, Token};

/// Serve one HTTP answer over loopback and return the request head the client sent.
fn serve(response: &'static str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
    let address = listener.local_addr().expect("the bound address");
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("one connection");
        let mut head = Vec::new();
        let mut chunk = [0u8; 512];
        while !head.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).expect("the request head");
            if read == 0 {
                break;
            }
            head.extend_from_slice(&chunk[..read]);
        }
        stream.write_all(response.as_bytes()).expect("the answer");
        String::from_utf8(head).expect("a UTF-8 request")
    });
    (format!("http://{address}"), handle)
}

fn cabinet(url: &str) -> Cabinet {
    Cabinet::new(url, Token::new("cabinet-service"))
}

#[test]
fn the_request_names_the_session_with_the_cabinets_service_token() {
    let (url, server) = serve("HTTP/1.1 200 OK\r\nContent-Length: 34\r\nConnection: close\r\n\r\n{\"token\":\"tok-1\",\"expiresAt\":9000}");

    let ticket = cabinet(&url).join_token("plan").expect("a ticket");
    assert_eq!(ticket.expires_at_ms(), 9000);

    let request = server.join().expect("the server thread");
    let lines: Vec<_> = request.lines().collect();
    assert_eq!(lines[0], "POST /v1/sessions/plan/join-token HTTP/1.1");
    assert!(lines.contains(&"Authorization: Bearer cabinet-service"), "{request}");
    assert!(lines.iter().any(|line| line.starts_with("Host: 127.0.0.1:")), "{request}");
}

#[test]
fn a_granted_ticket_is_the_sockets_identity() {
    let (url, _server) = serve("HTTP/1.1 200 OK\r\nContent-Length: 34\r\nConnection: close\r\n\r\n{\"token\":\"tok-1\",\"expiresAt\":9000}");

    let ticket = cabinet(&url).join_token("plan").expect("a ticket");
    let auth = ticket.auth(8_000, "window-1", "plan.dxf").expect("a fresh ticket");

    assert_eq!(auth, Auth::new(Token::new("tok-1"), "window-1", "plan.dxf"));
    assert_eq!(auth.last_version, None, "a fresh join starts from the room's snapshot");
}

#[test]
fn an_expired_ticket_is_never_used_and_its_token_never_prints() {
    let ticket = JoinTicket::new(Token::new("tok-secret"), 9_000);

    assert_eq!(ticket.clone().auth(9_000, "window-1", "plan.dxf"), Err(CabinetError::Expired { expires_at_ms: 9_000 }));
    let printed = format!("{ticket:?}");
    assert!(!printed.contains("tok-secret"), "{printed}");
    assert!(printed.contains("<redacted>"), "{printed}");
}

#[test]
fn a_refusal_carries_the_cabinets_sentence_without_the_token() {
    let (url, _server) = serve("HTTP/1.1 403 Forbidden\r\nContent-Length: 24\r\nConnection: close\r\n\r\n{\"error\":\"no such room\"}");

    let error = cabinet(&url).join_token("plan").expect_err("a refusal");
    assert_eq!(error, CabinetError::Refused { status: 403, message: "no such room".into() });
    assert!(!format!("{error:?}").contains("cabinet-service"), "a refusal never echoes the service token");
    assert!(!format!("{error}").contains("cabinet-service"), "a refusal never echoes the service token");
}

#[test]
fn a_broken_answer_is_a_protocol_error_with_the_status() {
    let missing = JoinTicket::parse(200, br#"{"token":"tok-1"}"#).expect_err("no expiry");
    assert!(matches!(missing, CabinetError::Protocol(_)));

    let unparsed = JoinTicket::parse(200, b"not json").expect_err("no JSON");
    assert!(matches!(unparsed, CabinetError::Protocol(_)));

    let fault = JoinTicket::parse(500, br#"{"error":"the room is gone"}"#).expect_err("a fault is not a refusal");
    assert!(matches!(&fault, CabinetError::Protocol(message) if message.contains("500")), "{fault:?}");
}

#[test]
fn the_endpoint_names_only_a_plain_listener_and_a_safe_request() {
    for url in ["https://127.0.0.1:9", "ws://127.0.0.1:9", "http://user:pass@127.0.0.1:9"] {
        assert!(matches!(cabinet(url).request_head("plan"), Err(CabinetError::Url(_))), "{url}");
    }
    assert!(matches!(cabinet("http://127.0.0.1:9").request_head("a/b"), Err(CabinetError::Request(_))));
    for session in ["..", "."] {
        assert!(matches!(cabinet("http://127.0.0.1:9").request_head(session), Err(CabinetError::Request(_))), "{session}");
    }
    let unsafe_request = Cabinet::new("http://127.0.0.1:9", Token::new("two\r\nwords"));
    assert!(matches!(unsafe_request.request_head("plan"), Err(CabinetError::Request(_))));
}

#[test]
fn a_path_prefix_stays_in_front_of_the_route() {
    let request = cabinet("http://cabinet.example:8080/office/cadcraft/").request_head("plan").expect("a request");
    assert!(request.starts_with("POST /office/cadcraft/v1/sessions/plan/join-token HTTP/1.1\r\n"), "{request}");
    assert!(request.contains("Host: cabinet.example:8080\r\n"), "{request}");
}

#[test]
fn an_unreachable_cabinet_is_an_io_error() {
    // Bind and drop so the port is free: connecting to it is refused rather than routed anywhere.
    let port = TcpListener::bind("127.0.0.1:0").expect("a free port").local_addr().expect("the address").port();
    let error = cabinet(&format!("http://127.0.0.1:{port}")).join_token("plan").expect_err("no listener");
    assert!(matches!(error, CabinetError::Io(_)), "{error:?}");
}
