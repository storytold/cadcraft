//! Conformance for the wire and the socket behind the seam: a request reaches the room untouched,
//! its answer moves the replica, a closed socket keeps the outbox for the next one, and the token
//! never reaches a log. The room is a script over an in-memory [`Link`]; the same bytes are what
//! the native link dials with in its own test.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use cadcraft_collab::diff;
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space};

use cadcraft_collab_client::{
    APP, Auth, ClientMsg, Driver, Event, Events, Incoming, Link, LinkError, LinkEvent, LiveAnswer, LiveCall, LiveLink, Outcome, Role, ServerMsg,
    Session, Socket, SocketEvent, Status, Token, Transport, TransportError,
};

const TIMEOUT: Duration = Duration::from_secs(5);

fn point(x: f64) -> EntityKind {
    EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
}

fn with_point(x: f64) -> Drawing {
    let mut drawing = Drawing::new_metric();
    drawing.add(&Space::Model, Common::default(), point(x)).unwrap();
    drawing
}

fn changes(before: &Drawing, after: &Drawing) -> Vec<cadcraft_collab::Change> {
    diff(before, after, &Space::Model).unwrap()
}

fn auth() -> Auth {
    Auth::new(Token::new("token-1"), "win-1", "drawing-1")
}

/// The room's end: it sends link events and reads the bytes the socket wrote.
struct Room {
    events: Sender<LinkEvent>,
    sent: Receiver<Vec<u8>>,
}

impl Room {
    fn open(&self) {
        self.events.send(LinkEvent::Open).unwrap();
    }

    fn push(&self, message: &ServerMsg) {
        self.events.send(LinkEvent::Bytes(message.encode().unwrap())).unwrap();
    }

    fn raw(&self, bytes: &[u8]) {
        self.events.send(LinkEvent::Bytes(bytes.to_vec())).unwrap();
    }

    fn close(&self, reason: &str) {
        self.events.send(LinkEvent::Closed { reason: reason.into() }).unwrap();
    }

    fn recv(&self) -> ClientMsg {
        match self.sent.recv_timeout(TIMEOUT) {
            Ok(bytes) => ClientMsg::decode(&bytes).unwrap(),
            Err(RecvTimeoutError::Timeout) => panic!("the socket wrote nothing"),
            Err(RecvTimeoutError::Disconnected) => panic!("the socket thread stopped"),
        }
    }

    fn request(&self) -> (String, String) {
        match self.recv() {
            ClientMsg::Request { id, payload } => (id, payload),
            other => panic!("a request was expected, got {other:?}"),
        }
    }
}

/// The client's end of the link. `poll` is what the socket thread calls; `send` is what it wrote.
struct Pipe {
    events: Receiver<LinkEvent>,
    sent: Sender<Vec<u8>>,
}

impl Link for Pipe {
    fn send(&mut self, bytes: Vec<u8>) -> Result<(), LinkError> {
        self.sent.send(bytes).map_err(|_| LinkError::Closed)
    }

    fn poll(&mut self) -> Option<LinkEvent> {
        self.events.try_recv().ok()
    }

    fn close(&mut self) {}
}

fn link() -> (Room, Pipe) {
    let (events, client_events) = mpsc::channel();
    let (client_sent, sent) = mpsc::channel();
    (Room { events, sent }, Pipe { events: client_events, sent: client_sent })
}

fn events_at_least(events: &Events, count: usize) -> Vec<SocketEvent> {
    let mut collected = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    while collected.len() < count {
        collected.extend(events.drain());
        assert!(Instant::now() < deadline, "only {} socket events arrived", collected.len());
        thread::sleep(Duration::from_millis(5));
    }
    collected
}

fn answers_at_least(socket: &mut Socket, count: usize) -> Vec<Incoming> {
    let mut collected = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    while collected.len() < count {
        collected.extend(socket.take());
        assert!(Instant::now() < deadline, "only {} answers arrived", collected.len());
        thread::sleep(Duration::from_millis(5));
    }
    collected
}

fn poll_at_least(session: &mut Session<Socket>, count: usize) -> Vec<Outcome> {
    let mut collected = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    while collected.len() < count {
        collected.extend(session.poll());
        assert!(Instant::now() < deadline, "only {} outcomes arrived", collected.len());
        thread::sleep(Duration::from_millis(5));
    }
    collected
}

#[test]
fn the_socket_authenticates_first_and_carries_a_request_untouched() {
    let (room, pipe) = link();
    let mut socket = Socket::over(pipe, auth());
    room.open();

    let ClientMsg::Auth { token, client_id, app, doc, last_version } = room.recv() else { panic!("auth must be the first frame") };
    assert_eq!(token.expose(), "token-1");
    assert_eq!(client_id, "win-1");
    assert_eq!(app, APP);
    assert_eq!(doc, "drawing-1");
    assert_eq!(last_version, None, "a fresh join starts from the room's snapshot");
    assert!(!format!("{token:?}").contains("token-1"), "the token never reaches a log");

    socket.send("a1", "LINE 0,0 10,10").unwrap();
    assert_eq!(room.request(), ("a1".to_string(), "LINE 0,0 10,10".to_string()), "the payload is carried untouched");

    room.push(&ServerMsg::Answer { version: 1, changes: Vec::new(), request: Some("a1".into()) });
    let answers = answers_at_least(&mut socket, 1);
    assert_eq!(answers.len(), 1);
    assert_eq!((answers[0].version, answers[0].request.as_deref()), (1, Some("a1")));
    assert!(answers[0].changes.is_empty());
}

#[test]
fn the_room_resolves_the_identity_and_the_role_for_the_panel() {
    let (room, pipe) = link();
    let socket = Socket::over(pipe, auth().resuming(7));
    let events = socket.events();
    room.open();

    let ClientMsg::Auth { last_version, .. } = room.recv() else { panic!("auth must be the first frame") };
    assert_eq!(last_version, Some(7), "a reconnect names the version its replica shows");

    room.push(&ServerMsg::Welcome {
        actor: "alice".into(),
        session_id: "sid-1".into(),
        role: Role::Viewer,
        app: APP.into(),
        version: 9,
        expires_at: 42,
    });
    let events = events_at_least(&events, 1);
    assert_eq!(events[0], SocketEvent::Welcome { actor: "alice".into(), session_id: "sid-1".into(), role: Role::Viewer, version: 9, expires_at: 42 });
    assert_eq!(events.len(), 1, "an answer-less frame is not a change set");
}

#[test]
fn a_request_and_its_answer_travel_through_the_socket() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let (room, pipe) = link();
    let mut session = Session::new(Driver::new(before.clone(), 0), Socket::over(pipe, auth()));
    room.open();
    assert!(matches!(room.recv(), ClientMsg::Auth { .. }));

    session.submit("a1", "POINT 1,0").expect("the request is handed to the socket");
    assert_eq!(session.driver().status(), Status::Pending);
    assert_eq!(room.request(), ("a1".to_string(), "POINT 1,0".to_string()));

    room.push(&ServerMsg::Answer { version: 1, changes: changes(&before, &after), request: Some("a1".into()) });
    assert_eq!(poll_at_least(&mut session, 1), vec![Outcome::Event(Event::Applied { version: 1 })]);
    assert_eq!(session.driver().version(), 1);
    assert!(session.driver().outbox().is_empty());
    assert_eq!(session.driver().drawing().space(&Space::Model), after.space(&Space::Model));
}

#[test]
fn a_closed_socket_keeps_the_outbox_for_the_next_one() {
    let (room, pipe) = link();
    let socket = Socket::over(pipe, auth());
    let events = socket.events();
    let mut session = Session::new(Driver::new(Drawing::new_metric(), 0), socket);
    room.open();
    assert!(matches!(room.recv(), ClientMsg::Auth { .. }));
    session.submit("a1", "one").unwrap();
    assert_eq!(room.request(), ("a1".to_string(), "one".to_string()));

    room.close("the room went away");
    let closed = events_at_least(&events, 1);
    assert!(matches!(closed[0], SocketEvent::Closed { retryable: true, .. }), "a dropped socket is retryable");
    assert_eq!(session.submit("a2", "two"), Err(TransportError::Closed));
    assert_eq!(session.driver().status(), Status::Offline);
    assert_eq!(session.driver().outbox().iter().map(String::as_str).collect::<Vec<_>>(), ["a1", "a2"]);

    let (room, pipe) = link();
    session.reconnect(Socket::over(pipe, auth())).expect("the next socket dials");
    room.open();
    assert_eq!(
        room.recv(),
        ClientMsg::Auth { token: Token::new("token-1"), client_id: "win-1".into(), app: APP.into(), doc: "drawing-1".into(), last_version: None }
    );
    assert_eq!(room.request().0, "a1");
    assert_eq!(room.request().0, "a2");
    assert_eq!(session.driver().status(), Status::Connecting, "pending until the room answers");
}

#[test]
fn a_room_error_is_an_event_and_leaves_the_outbox_alone() {
    let before = Drawing::new_metric();
    let (room, pipe) = link();
    let socket = Socket::over(pipe, auth());
    let events = socket.events();
    let mut session = Session::new(Driver::new(before.clone(), 0), socket);
    room.open();
    assert!(matches!(room.recv(), ClientMsg::Auth { .. }));
    session.submit("a1", "one").unwrap();
    assert_eq!(room.request(), ("a1".to_string(), "one".to_string()));

    room.push(&ServerMsg::Error { code: "limit".into(), message: "too many objects".into(), retryable: true });
    let events = events_at_least(&events, 1);
    assert_eq!(events[0], SocketEvent::Error { code: "limit".into(), message: "too many objects".into(), retryable: true });
    assert_eq!(session.driver().outbox().iter().map(String::as_str).collect::<Vec<_>>(), ["a1"], "only the front end may drop a refused request");

    assert_eq!(session.driver().status(), Status::Pending);
    assert_eq!(session.driver().drawing().space(&Space::Model), before.space(&Space::Model));
}

#[test]
fn a_frame_this_client_cannot_read_ends_the_socket() {
    let (room, pipe) = link();
    let mut socket = Socket::over(pipe, auth());
    let events = socket.events();
    room.open();
    assert!(matches!(room.recv(), ClientMsg::Auth { .. }));

    room.raw(b"not a frame");
    let events = events_at_least(&events, 2);
    assert!(matches!(events[0], SocketEvent::Error { retryable: false, .. }), "a broken frame is a wire error");
    assert!(matches!(events[1], SocketEvent::Closed { retryable: false, .. }), "the socket stops rather than reads a broken stream");
    assert_eq!(socket.send("a1", "one"), Err(TransportError::Closed));
}

#[test]
fn a_retireable_close_is_reported_with_its_retry_word() {
    let (room, pipe) = link();
    let socket = Socket::over(pipe, auth());
    let events = socket.events();
    room.open();
    assert!(matches!(room.recv(), ClientMsg::Auth { .. }));

    room.push(&ServerMsg::Close { reason: "the token has expired".into(), retryable: true });
    let events = events_at_least(&events, 1);
    assert_eq!(events[0], SocketEvent::Closed { reason: "the token has expired".into(), retryable: true });
}

/// The contract envelope used by the app rides the same authenticated socket: one `Live` frame
/// out, one back, paired by id.
#[test]
fn the_live_envelope_rides_the_same_socket() {
    let (room, pipe) = link();
    let socket = Socket::over(pipe, auth());
    let mut live = socket.live_link();
    room.open();
    assert!(matches!(room.recv(), ClientMsg::Auth { .. }), "auth is still the first frame");

    let call = LiveCall::Presence { document: "drawing-1".into() };
    let answer = LiveAnswer::Presence { peers: Vec::new() };
    let expected_call = call.clone();
    let expected_answer = answer.clone();
    let caller = thread::spawn(move || live.call(call));

    let (id, payload) = match room.recv() {
        ClientMsg::Live { id, call } => (id, call),
        other => panic!("a live frame was expected, got {other:?}"),
    };
    assert_eq!(LiveCall::decode(&payload).unwrap(), expected_call, "the envelope is carried untouched");
    room.push(&ServerMsg::Live { id, answer: answer.encode().unwrap() });
    assert_eq!(caller.join().unwrap().unwrap(), expected_answer);
    assert_eq!(socket.events().len(), 0, "the envelope answer is not an event");
}

#[test]
fn the_wire_round_trips_a_change_set_and_redacts_the_token() {
    let mut before = Drawing::new_metric();
    before.add(&Space::Model, Common::default(), point(0.0)).unwrap();
    let after = with_point(1.0);
    let answer = ServerMsg::Answer { version: 3, changes: changes(&before, &after), request: Some("a1".into()) };
    let bytes = answer.encode().unwrap();
    assert_eq!(ServerMsg::decode(&bytes).unwrap(), answer);

    let auth =
        ClientMsg::Auth { token: Token::new("s3cret"), client_id: "win-1".into(), app: APP.into(), doc: "drawing-1".into(), last_version: Some(2) };
    let json = String::from_utf8(auth.encode().unwrap()).unwrap();
    assert!(json.contains("\"type\":\"auth\""));
    assert!(json.contains("\"last_version\":2"), "the frame keeps the suite server's field names");
    assert!(!format!("{auth:?}").contains("s3cret"), "the token never reaches a log");
    assert_eq!(format!("{}", Token::new("s3cret")), "<redacted>");

    let unknown = ServerMsg::decode(br#"{"type":"nonsense"}"#).unwrap_err();
    assert!(unknown.to_string().contains("unknown variant"), "an unknown frame is refused, not guessed");
}
