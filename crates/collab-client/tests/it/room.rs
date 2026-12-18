//! The app's beat over the contract, over `craft_live`'s own `MockHub`.
//!
//! The relay shim adds what a CADCraft relay does on top of the hub: a command payload is
//! executed into the change-set frame it sequences, and a resume hands out only the tail this
//! session has not received. The room is written against the contract, so these tests exercise
//! the same join/feed/pump/resume path the app runs, with a link that can fail on demand.

use cadcraft_collab::{TableRegistry, TableRenames, diff_all};
use cadcraft_collab_client::{LOCK_TTL_MS, LiveRoom, Resume, RoomError, Status, TextAddress, Tick, Window, participants, read_text as text_of};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Attrib, Common, Drawing, Entity, EntityKind, Handle, Layer, MText, Point, Space, Text, Unknown};
use craft_live::{DocumentId, Role, SessionError, TextError};

use crate::live::{Deferred, MockRelay};

fn doc() -> DocumentId {
    DocumentId::new("plan.dxf")
}

fn point(x: f64) -> EntityKind {
    EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
}

fn with_point(x: f64) -> Drawing {
    let mut drawing = Drawing::new_metric();
    drawing.add(&Space::Model, Common::default(), point(x)).expect("a point");
    drawing
}

fn open(relay: &MockRelay, actor: &str, role: Role) -> (LiveRoom<MockRelay>, Option<Drawing>) {
    LiveRoom::open(relay.clone(), doc(), actor, role, Window { base: Drawing::new_metric(), local: Vec::new(), renames: TableRenames::default() }, 0)
        .expect("a fresh room opens")
}

/// Two rooms over one relay converge: the peer's command arrives through the tail, and the
/// adopting window sees the same model space.
#[test]
fn two_rooms_converge_through_the_tail() {
    let relay = MockRelay::new();
    let (mut ann, adopted) = open(&relay, "ann", Role::Edit);
    assert!(adopted.is_none(), "a fresh room has no history to adopt");
    let (mut bob, _) = open(&relay, "bob", Role::Edit);

    let engine = with_point(1.0);
    let tick = ann.tick(&engine, &TableRenames::default()).expect("ann's tick");
    assert!(tick.published);
    assert_eq!(tick.applied.as_ref().map(|d| d.space(&Space::Model)), Some(engine.space(&Space::Model)));
    assert_eq!(ann.version(), 1);
    assert_eq!(ann.status(), Status::InSync);

    let tick = bob.tick(&Drawing::new_metric(), &TableRenames::default()).expect("bob's tick");
    let applied = tick.applied.expect("bob adopts the peer's set");
    assert_eq!(applied.space(&Space::Model), engine.space(&Space::Model));
    assert_eq!(bob.version(), 1);
    assert!(!bob.needs_snapshot());
}

/// A browser host answers on a later event. A join it wrote but has not heard back is a wait, not
/// a dead link: the room opens on the retry, and a beat held at its first call publishes on the
/// beat after it. Without the wait the room reports a link failure and the window would drop it.
#[test]
fn a_join_and_a_beat_wait_for_an_answer_the_host_has_not_received_yet() {
    let relay = MockRelay::new();
    let link = Deferred::new(relay.clone(), 1);
    let window = || Window { base: Drawing::new_metric(), local: Vec::new(), renames: TableRenames::default() };

    assert!(matches!(LiveRoom::open(link.clone(), doc(), "ann", Role::Edit, window(), 0), Err(RoomError::Pending)), "a join only written is a wait");
    let (mut ann, adopted) = LiveRoom::open(link.clone(), doc(), "ann", Role::Edit, window(), 0).expect("the join completes on the retry");
    assert!(adopted.is_none(), "a fresh room has no history to adopt");

    // The beat's first call is held: the room reports the wait and keeps what it already sent.
    link.hold(1);
    let engine = with_point(1.0);
    assert_eq!(ann.tick(&engine, &TableRenames::default()).unwrap_err(), RoomError::Pending);
    let tick = ann.tick(&engine, &TableRenames::default()).expect("the retried beat publishes");
    assert!(tick.published);
    assert_eq!(ann.version(), 1);
}

/// A broken link is reported as a link error, and a resume under the same session keeps the
/// replica and the drawing lock: the peer still cannot take the scope from the resumed room.
#[test]
fn a_reconnect_resumes_the_session_and_keeps_the_lock() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let mut engine = with_point(1.0);
    assert!(ann.tick(&engine, &TableRenames::default()).expect("ann publishes").published);

    relay.set_down(true);
    assert!(matches!(ann.tick(&engine, &TableRenames::default()), Err(RoomError::Link(_))), "a dropped link is not a relay refusal");
    relay.set_down(false);

    let session = ann.session().clone();
    let history = ann.history().clone();
    let (mut reconnected, adopted) = LiveRoom::resume(
        relay.clone(),
        doc(),
        "ann",
        Role::Edit,
        Resume { drawing: ann.drawing(), version: ann.version(), session, history, drafts: ann.drafts().clone() },
    )
    .expect("the session resumes");
    assert!(adopted.is_none(), "nothing was sequenced while the link was down");

    engine.add(&Space::Model, Common::default(), point(2.0)).expect("a second point");
    let tick = reconnected.tick(&engine, &TableRenames::default()).expect("the resumed room feeds under its kept lock");
    assert!(tick.published);
    assert_eq!(reconnected.version(), 2);

    let (bob, adopted) = open(&relay, "bob", Role::Edit);
    let adopted = adopted.expect("a room with history adopts it on join");
    assert_eq!(adopted.space(&Space::Model), engine.space(&Space::Model));
    assert_eq!(bob.version(), 2);
}

/// A snapshot from before what the relay already handed this session is refused, not pretended
/// away; the right snapshot rejoins and the room keeps writing.
#[test]
fn resync_rejoins_under_the_session_and_a_stale_snapshot_is_refused() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let engine = with_point(1.0);
    assert!(ann.tick(&engine, &TableRenames::default()).expect("ann publishes").published);

    assert!(matches!(ann.resync(Drawing::new_metric(), 0), Err(RoomError::Snapshot)), "a version-zero snapshot cannot rejoin a version-one session");

    ann.resync(engine.clone(), 1).expect("the snapshot rejoins");
    assert_eq!(ann.version(), 1);
    assert!(!ann.needs_snapshot());

    let mut engine = engine;
    engine.add(&Space::Model, Common::default(), point(2.0)).expect("a second point");
    assert!(ann.tick(&engine, &TableRenames::default()).expect("the resynced room feeds").published);
    assert_eq!(ann.version(), 2);
}

/// A viewer reads the room and never feeds it.
#[test]
fn a_viewer_does_not_feed_the_drawing() {
    let relay = MockRelay::new();
    let (mut viewer, _) = open(&relay, "vic", Role::View);
    assert_eq!(viewer.role(), Role::View);
    let tick = viewer.tick(&with_point(1.0), &TableRenames::default()).expect("a viewer's tick");
    assert_eq!(tick, Tick::default(), "a viewer submits nothing");
    assert_eq!(viewer.version(), 0);

    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    assert!(ann.tick(&with_point(1.0), &TableRenames::default()).expect("ann publishes").published);
    let tick = viewer.tick(&with_point(1.0), &TableRenames::default()).expect("the viewer catches up");
    assert!(tick.applied.is_some());
    assert_eq!(viewer.version(), 1);
}

/// Presence is published through the same room and is what the participants window reads.
#[test]
fn presence_travels_between_rooms() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let (mut bob, _) = open(&relay, "bob", Role::Edit);

    assert!(ann.announce("cursor", b"1,2".to_vec()).expect("ann publishes presence"));
    assert!(!ann.announce("cursor", b"1,2".to_vec()).expect("a repeated value is not sent again"));
    assert!(ann.announce("cursor", b"3,4".to_vec()).expect("a move is sent"));
    assert!(bob.announce("cursor", b"0,0".to_vec()).expect("bob publishes presence"));
    bob.tick(&Drawing::new_metric(), &TableRenames::default()).expect("a tick refreshes the snapshot");

    let rows = bob.presence();
    assert_eq!(rows.len(), 2, "both windows are in the room");
    let ann_row = rows.iter().find(|row| row.peer.display == "ann").expect("ann's row");
    assert_eq!(ann_row.peer.role, Role::Edit);
    assert_eq!(ann_row.peer.id.as_str(), ann.session().as_str());
}

/// Two participants see each other's cursor and selection by handle; a window that leaves takes
/// both, and a viewer's place is visible although it never feeds the drawing.
#[test]
fn a_peer_sees_the_cursor_and_selection_and_a_leave_takes_them() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let (mut bob, _) = open(&relay, "bob", Role::Edit);

    assert!(ann.announce_place("Model", "Walls", Some([1.5, -2.0])).expect("ann publishes her place"));
    let picked = [Handle(7), Handle(3), Handle(7)];
    assert!(ann.announce_selection("Model", &picked).expect("ann publishes her selection"));
    assert!(!ann.announce_selection("Model", &[Handle(3), Handle(7)]).expect("the same set is not sent again"));
    assert_eq!(ann.version(), 0, "presence moves no version");

    bob.tick(&Drawing::new_metric(), &TableRenames::default()).expect("a tick refreshes the relay's presence");
    let rows = participants(bob.presence());
    let row = rows.iter().find(|row| row.name == "ann").expect("ann's row");
    assert_eq!(row.space, "Model");
    assert_eq!(row.layer, "Walls");
    assert_eq!(row.cursor, Some([1.5, -2.0]), "the pointer is in world coordinates");
    assert_eq!(row.selection, vec![Handle(3), Handle(7)], "the picks by the drawing's handles, in table order");
    assert_eq!(row.role, cadcraft_collab_client::Role::Editor);

    ann.leave().expect("ann leaves the session");
    bob.tick(&Drawing::new_metric(), &TableRenames::default()).expect("bob's tick");
    assert!(participants(bob.presence()).iter().all(|row| row.name != "ann"), "a leave takes the cursor and the selection");
}

/// A viewer publishes its place like an editor and is still refused every drawing change.
#[test]
fn a_viewer_publishes_presence_and_feeds_nothing() {
    let relay = MockRelay::new();
    let (mut vic, _) = open(&relay, "vic", Role::View);
    let (mut ann, _) = open(&relay, "ann", Role::Edit);

    assert!(vic.announce_place("Sheet A", "0", Some([0.0, 3.0])).expect("a viewer publishes presence"));
    assert!(vic.announce_selection("Sheet A", &[Handle(9)]).expect("a viewer publishes a selection"));
    assert_eq!(vic.tick(&with_point(1.0), &TableRenames::default()).expect("a viewer's tick"), Tick::default(), "a viewer submits nothing");
    assert_eq!(vic.version(), 0);

    ann.tick(&Drawing::new_metric(), &TableRenames::default()).expect("ann's tick");
    let rows = participants(ann.presence());
    let row = rows.iter().find(|row| row.name == "vic").expect("vic's row");
    assert_eq!(row.space, "Sheet A");
    assert_eq!(row.cursor, Some([0.0, 3.0]));
    assert_eq!(row.selection, vec![Handle(9)]);
    assert_eq!(row.role, cadcraft_collab_client::Role::Viewer);
    assert_eq!(ann.version(), 0, "the viewer's presence and its tick moved neither the drawing nor the sequence");
}

/// A layer creation and the objects on it travel as one change set, in the order that lets a
/// peer create the layer first.
#[test]
fn a_layer_travels_with_its_objects() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let mut engine = Drawing::new_metric();
    engine.layers.push(Layer::new("Walls"));
    engine.add(&Space::Model, Common { layer: "Walls".into(), ..Common::default() }, point(1.0)).expect("a point");

    let tick = ann.tick(&engine, &TableRenames::default()).expect("a layer change is not a deferral");
    assert!(tick.published, "table changes ride the contract now");
    assert_eq!(tick.waiting, None);
    assert_eq!(ann.version(), 1);

    let (mut bob, adopted) = open(&relay, "bob", Role::Edit);
    let adopted = adopted.expect("a room with history adopts it on join");
    assert!(adopted.layers.iter().any(|layer| layer.name == "Walls"));
    assert_eq!(adopted.space(&Space::Model).expect("model space").len(), 1, "the object on the new layer is there");
    bob.tick(&Drawing::new_metric(), &TableRenames::default()).expect("bob is at the relay's version");
    assert_eq!(bob.version(), 1);
}

/// The engine reports a layer rename, and the room carries it as one change: a peer renames the
/// layer and keeps every object on it, where a delete and a create would cascade it away.
#[test]
fn a_layer_rename_keeps_its_objects_on_every_replica() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let mut engine = Drawing::new_metric();
    engine.layers.push(Layer::new("Walls"));
    engine.add(&Space::Model, Common { layer: "Walls".into(), ..Common::default() }, point(1.0)).expect("a point");
    assert!(ann.tick(&engine, &TableRenames::default()).expect("ann publishes").published);

    let mut renamed = engine.clone();
    let layer = renamed.layers.iter_mut().find(|layer| layer.name == "Walls").expect("the layer");
    layer.name = "WALLS-2".into();
    let handle = renamed.space(&Space::Model).expect("model space").iter().next().expect("the point").handle;
    renamed.modify_entity(handle, |entity| entity.common.layer = "WALLS-2".into()).expect("the point follows its layer");
    let renames = TableRenames { layers: vec![("Walls".to_string(), "WALLS-2".to_string())], ..TableRenames::default() };

    let tick = ann.tick(&renamed, &renames).expect("the rename travels");
    assert!(tick.published);
    assert_eq!(ann.version(), 2);

    let (_, adopted) = open(&relay, "bob", Role::Edit);
    let adopted = adopted.expect("bob adopts the history");
    assert!(adopted.layers.iter().any(|layer| layer.name == "WALLS-2"));
    assert!(!adopted.layers.iter().any(|layer| layer.name == "Walls"), "a rename is not a delete and a create");
    let point = adopted.space(&Space::Model).expect("model space").iter().next().expect("the object survived the rename");
    assert_eq!(point.common.layer, "WALLS-2");
}

/// A join with history keeps the window's own edits: they are merged into the relay's drawing by
/// identity (a taken handle is reassigned), the window adopts the merge, and the next tick
/// publishes the local delta so the peers see it too.
#[test]
fn a_join_with_history_keeps_the_windows_own_edits() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    assert!(ann.tick(&with_point(1.0), &TableRenames::default()).expect("ann publishes").published);
    ann.leave().expect("ann leaves the drawing lock with her session");

    let base = Drawing::new_metric();
    let window = with_point(2.0);
    let mut registry = TableRegistry::new();
    let local = diff_all(&base, &window, &mut registry, &TableRenames::default()).expect("the local delta");
    let (mut bob, adopted) =
        LiveRoom::open(relay.clone(), doc(), "bob", Role::Edit, Window { base, local, renames: TableRenames::default() }, 0).expect("bob joins");
    let adopted = adopted.expect("the join hands the merged drawing back");
    assert_eq!(adopted.space(&Space::Model).expect("model space").len(), 2, "ann's point and bob's, under distinct handles");

    let tick = bob.tick(&adopted, &TableRenames::default()).expect("bob's first tick publishes his point");
    assert!(tick.published);
    assert_eq!(bob.version(), 2);

    let (_, adopted) = open(&relay, "cara", Role::Edit);
    let adopted = adopted.expect("a fresh peer adopts the room's drawing");
    assert_eq!(adopted.space(&Space::Model).expect("model space").len(), 2, "the peers see both objects");
}

/// One `MTEXT` entity at a known handle: the address the text surface names.
fn with_mtext(handle: Handle, contents: &str) -> Drawing {
    let mut drawing = Drawing::new_metric();
    let mtext = MText {
        insert: Vec3::ZERO,
        height: 2.5,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    drawing.space_mut(&Space::Model).expect("model space").push(Entity::new(handle, EntityKind::MText(mtext)));
    drawing
}

fn open_on(relay: &MockRelay, actor: &str, role: Role, base: Drawing) -> LiveRoom<MockRelay> {
    LiveRoom::open(relay.clone(), doc(), actor, role, Window { base, local: Vec::new(), renames: TableRenames::default() }, 0)
        .expect("a fresh room opens")
        .0
}

fn single(value: &str) -> Text {
    Text {
        insert: Vec3::new(1.5, 2.5, 0.0),
        align_pt: None,
        height: 3.5,
        value: value.into(),
        rotation: 0.25,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Notes".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    }
}

fn attdef(tag: &str, value: &str) -> Attrib {
    Attrib {
        tag: tag.into(),
        text: single(value),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    }
}

/// One single-line `TEXT` and one `ATTDEF` at known handles: the addresses the text surface names.
fn with_single_and_attdef() -> Drawing {
    let mut drawing = Drawing::new_metric();
    let model = drawing.space_mut(&Space::Model).expect("model space");
    model.push(Entity::new(Handle(0x51), EntityKind::Text(single("old"))));
    model.push(Entity::new(Handle(0x52), EntityKind::AttDef(attdef("DESC", "draft"))));
    drawing
}

/// The lock-free text surface over the room: one editor authors a run, a peer reads and adopts
/// it, a viewer may read but not write, and no tick sees the text as an ordered change.
#[test]
fn a_room_authors_and_adopts_an_mtext_through_the_relay() {
    let relay = MockRelay::new();
    let handle = Handle(0x2A);
    let address = TextAddress::MText { handle };
    let base = with_mtext(handle, "old");
    let mut ann = open_on(&relay, "ann", Role::Edit, base.clone());
    let mut bob = open_on(&relay, "bob", Role::Edit, base.clone());

    assert_eq!(ann.read_text(&address).expect("read"), None, "the relay has no text there yet");
    let adopted = ann.append_text(&address, "Note").expect("ann writes").expect("the replica is adopted");
    assert_eq!(text_of(&adopted, &address).as_deref(), Some("Note"), "the mirror writes the addressed field");
    assert_eq!(ann.read_text(&address).expect("read").as_deref(), Some("Note"));

    // A peer reads the same string and mirrors it; the entity keeps its handle and the rest.
    let adopted = bob.adopt_text(&address).expect("bob pulls").expect("the relay has the text");
    assert_eq!(text_of(&adopted, &address).as_deref(), Some("Note"));
    assert_eq!(bob.version(), 0, "a text moves no version");
    assert_eq!(ann.version(), 0);

    // Bob's own run does not tombstone ann's characters: the engine keeps both.
    bob.replace_text(&address, "Cancel").expect("bob writes").expect("the replica is adopted");
    let merged = bob.read_text(&address).expect("read").expect("the text");
    assert!(merged.contains("Note") && merged.contains("Cancel"), "both runs survive: {merged}");
    assert_eq!(ann.read_text(&address).expect("read").as_deref(), Some(merged.as_str()), "both rooms converge on the relay's reading");
    let adopted = ann.adopt_text(&address).expect("ann adopts").expect("the relay has the text");
    assert_eq!(text_of(&adopted, &address).as_deref(), Some(merged.as_str()), "ann's drawing mirrors the same string");

    // The ordered path never sees the text: a tick with the same engine finds nothing to publish.
    let tick = ann.tick(&adopted, &TableRenames::default()).expect("ann ticks");
    assert!(!tick.published, "the text is not an ordered change");

    // A viewer reads the relay's string and is refused before anything reaches the wire.
    let mut viewer = open_on(&relay, "vic", Role::View, base);
    assert_eq!(viewer.read_text(&address).expect("a viewer reads"), Some(merged));
    assert_eq!(viewer.append_text(&address, "!"), Err(RoomError::Contract(SessionError::ReadOnly)));
}

/// The same lock-free surface on the single-line kinds: one `TEXT` value and one `ATTDEF` value
/// converge across two rooms, keep their geometry and style, and move no version.
#[test]
fn a_room_authors_and_adopts_single_line_text_and_attdef_through_the_relay() {
    for address in [TextAddress::Text { handle: Handle(0x51) }, TextAddress::AttDef { handle: Handle(0x52), tag: "DESC".into() }] {
        let relay = MockRelay::new();
        let base = with_single_and_attdef();
        let mut ann = open_on(&relay, "ann", Role::Edit, base.clone());
        let mut bob = open_on(&relay, "bob", Role::Edit, base.clone());

        assert_eq!(ann.read_text(&address).expect("read"), None, "the relay has no text there yet");
        let adopted = ann.append_text(&address, "Note").expect("ann writes").expect("the replica is adopted");
        assert_eq!(text_of(&adopted, &address).as_deref(), Some("Note"), "the mirror writes the addressed field");
        assert_eq!(ann.read_text(&address).expect("read").as_deref(), Some("Note"));
        assert_eq!(ann.version(), 0, "a text moves no version");

        let adopted = bob.adopt_text(&address).expect("bob pulls").expect("the relay has the text");
        assert_eq!(text_of(&adopted, &address).as_deref(), Some("Note"));
        assert_eq!(bob.version(), 0, "a text moves no version");

        bob.replace_text(&address, "Cancel").expect("bob writes").expect("the replica is adopted");
        let merged = bob.read_text(&address).expect("read").expect("the text");
        assert!(merged.contains("Note") && merged.contains("Cancel"), "both runs survive at {address:?}: {merged}");
        assert_eq!(ann.read_text(&address).expect("read").as_deref(), Some(merged.as_str()), "both rooms converge at {address:?}");
        let adopted = ann.adopt_text(&address).expect("ann adopts").expect("the relay has the text");
        assert_eq!(text_of(&adopted, &address).as_deref(), Some(merged.as_str()), "ann's drawing mirrors the same string");

        // The ordered path never sees the text: a tick with the same engine finds nothing to publish.
        let tick = ann.tick(&adopted, &TableRenames::default()).expect("ann ticks");
        assert!(!tick.published, "the text is not an ordered change");

        // The rest of the entity stays where the ordered change set put it.
        let EntityKind::Text(t) = &adopted.entity(Handle(0x51)).expect("the text entity").kind else { panic!("still a text") };
        assert_eq!((t.insert, t.height, t.style.as_str()), (Vec3::new(1.5, 2.5, 0.0), 3.5, "Notes"));
        let EntityKind::AttDef(a) = &adopted.entity(Handle(0x52)).expect("the definition entity").kind else { panic!("still an attdef") };
        assert_eq!((a.tag.as_str(), a.text.insert, a.text.height), ("DESC", Vec3::new(1.5, 2.5, 0.0), 3.5));

        let mut viewer = open_on(&relay, "vic", Role::View, base);
        assert_eq!(viewer.read_text(&address).expect("a viewer reads"), Some(merged));
        assert_eq!(viewer.append_text(&address, "!"), Err(RoomError::Contract(SessionError::ReadOnly)));
    }
}

/// A text is not tied to the link: a room that reconnects reads the relay's string and keeps
/// authoring under the replica it resumed with, and a peer joining later adopts the characters.
#[test]
fn a_text_survives_a_reconnect() {
    let relay = MockRelay::new();
    let base = with_single_and_attdef();
    let address = TextAddress::Text { handle: Handle(0x51) };
    let mut ann = open_on(&relay, "ann", Role::Edit, base.clone());
    let adopted = ann.replace_text(&address, "Hello").expect("ann writes").expect("the mirror");
    let resolved = ann.read_text(&address).expect("read").expect("the relay's text");
    assert_eq!(text_of(&adopted, &address).as_deref(), Some(resolved.as_str()));

    relay.set_down(true);
    let down = ann.tick(&adopted, &TableRenames::default());
    assert!(matches!(down, Err(RoomError::Link(_))), "a dropped link is reported: {down:?}");
    relay.set_down(false);

    let session = ann.session().clone();
    let history = ann.history().clone();
    let drafts = ann.drafts().clone();
    let (mut resumed, adopted) = LiveRoom::resume(
        relay.clone(),
        doc(),
        "ann",
        Role::Edit,
        Resume { drawing: ann.drawing(), version: ann.version(), session, history, drafts },
    )
    .expect("the session resumes");
    assert!(adopted.is_none(), "nothing was sequenced while the link was down");
    assert_eq!(resumed.read_text(&address).expect("read").as_deref(), Some(resolved.as_str()), "the relay keeps the text across the reconnect");

    // The resumed room writes again under the same replica; its kept draft continues the element
    // counter instead of colliding with the characters it wrote before the drop.
    let adopted = resumed.replace_text(&address, "Again").expect("the resumed room writes").expect("the mirror");
    let current = resumed.read_text(&address).expect("read").expect("the relay's text");
    assert!(current.contains("Again") && !current.contains("Hello"), "the resumed room replaces its own run: {current}");
    assert_eq!(text_of(&adopted, &address).as_deref(), Some(current.as_str()));

    let mut bob = open_on(&relay, "bob", Role::Edit, base);
    let adopted = bob.adopt_text(&address).expect("bob pulls").expect("the relay has the text");
    assert_eq!(text_of(&adopted, &address).as_deref(), Some(current.as_str()), "a peer sees the reconnected room's text");
}

/// The ordered change set wins over the lock-free mirror: a geometry edit keeps its placement
/// while the text converges, and an `EntityDelete` leaves the entity absent — a stale resolved
/// string is refused `Unknown` rather than resurrecting what the change set deleted.
#[test]
fn an_ordered_delete_and_geometry_edit_win_over_the_text_mirror() {
    let relay = MockRelay::new();
    let base = with_single_and_attdef();
    let text = TextAddress::Text { handle: Handle(0x51) };
    let def = TextAddress::AttDef { handle: Handle(0x52), tag: "DESC".into() };
    let mut ann = open_on(&relay, "ann", Role::Edit, base.clone());
    let mut bob = open_on(&relay, "bob", Role::Edit, base.clone());

    for address in [&text, &def] {
        ann.append_text(address, "Ann").expect("ann writes").expect("the mirror");
        bob.adopt_text(address).expect("bob pulls").expect("the relay has the text");
    }

    // A geometry edit through the ordered path: move the text, raise it, move the attribute definition.
    let mut moved = ann.drawing();
    moved
        .modify_entity(Handle(0x51), |entity| {
            if let EntityKind::Text(t) = &mut entity.kind {
                t.insert = Vec3::new(10.0, 20.0, 0.0);
                t.height = 5.0;
            }
        })
        .expect("the text entity");
    moved
        .modify_entity(Handle(0x52), |entity| {
            if let EntityKind::AttDef(a) = &mut entity.kind {
                a.text.insert = Vec3::new(7.0, 0.0, 0.0);
            }
        })
        .expect("the definition entity");
    assert!(ann.tick(&moved, &TableRenames::default()).expect("ann ticks").published);
    assert_eq!(ann.version(), 1, "the geometry edit is an ordered change");

    let adopted = bob.tick(&bob.drawing(), &TableRenames::default()).expect("bob ticks").applied.expect("bob adopts the geometry edit");
    let EntityKind::Text(t) = &adopted.entity(Handle(0x51)).expect("the text entity").kind else { panic!("still a text") };
    assert_eq!((t.insert, t.height), (Vec3::new(10.0, 20.0, 0.0), 5.0), "the geometry edit reached the peer");
    assert!(text_of(&adopted, &text).expect("the text").contains("Ann"), "the peer keeps the text through the geometry edit");
    let EntityKind::AttDef(a) = &adopted.entity(Handle(0x52)).expect("the definition entity").kind else { panic!("still an attdef") };
    assert_eq!(a.text.insert, Vec3::new(7.0, 0.0, 0.0), "the attribute definition's geometry edit reached the peer");

    // The lock-free text mirror writes only the characters: the ordered placement stays.
    for address in [&text, &def] {
        bob.replace_text(address, "Bob").expect("bob writes").expect("the mirror");
        let merged = bob.read_text(address).expect("read").expect("the text");
        assert!(merged.contains("Bob"), "bob's run is in the relay's reading: {merged}");
        let mirrored = ann.adopt_text(address).expect("ann adopts").expect("the relay has the text");
        assert_eq!(text_of(&mirrored, address).as_deref(), Some(merged.as_str()), "the two replicas agree at {address:?}");
    }
    let current = ann.drawing();
    let EntityKind::Text(t) = &current.entity(Handle(0x51)).expect("the text entity").kind else { panic!("still a text") };
    assert_eq!((t.insert, t.height), (Vec3::new(10.0, 20.0, 0.0), 5.0), "the text mirror did not move the ordered placement");
    let EntityKind::AttDef(a) = &current.entity(Handle(0x52)).expect("the definition entity").kind else { panic!("still an attdef") };
    assert_eq!(a.text.insert, Vec3::new(7.0, 0.0, 0.0), "the attribute mirror did not move the ordered placement");

    // An `EntityDelete` through the ordered path wins: the entities stay gone on both rooms and
    // a stale resolved string from the relay is refused rather than recreating them.
    relay.advance_ms(LOCK_TTL_MS + 1);
    let mut deleted = bob.drawing();
    deleted.remove_entity(Handle(0x51)).expect("the text entity");
    deleted.remove_entity(Handle(0x52)).expect("the definition entity");
    assert!(bob.tick(&deleted, &TableRenames::default()).expect("bob ticks").published);
    assert_eq!(bob.version(), 2, "the delete is an ordered change");
    let adopted = ann.tick(&ann.drawing(), &TableRenames::default()).expect("ann ticks").applied.expect("ann adopts the delete");
    assert!(adopted.entity(Handle(0x51)).is_none() && adopted.entity(Handle(0x52)).is_none(), "the peer's entities are deleted");
    assert_eq!(text_of(&ann.drawing(), &text), None, "a deleted text is not in the drawing");
    assert_eq!(text_of(&ann.drawing(), &def), None, "a deleted definition is not in the drawing");
    for address in [&text, &def] {
        assert!(ann.read_text(address).expect("read").is_some(), "the relay's text engine still holds the characters");
        assert_eq!(ann.adopt_text(address), Err(RoomError::Text(TextError::Unknown)), "the mirror refuses a deleted entity at {address:?}");
    }
    assert!(ann.drawing().entity(Handle(0x51)).is_none() && ann.drawing().entity(Handle(0x52)).is_none(), "the delete wins: no entity comes back");
}

/// A drawing holding an object CADCraft does not model joins with the warning and keeps editing:
/// the raw record is drawn and round-trips, so the list is advice, not a lock (TASK.md §6).
#[test]
fn a_raw_record_joins_with_a_warning_and_the_drawing_stays_editable() {
    let relay = MockRelay::new();
    let mut base = Drawing::new_metric();
    base.add(
        &Space::Model,
        Common::default(),
        EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: Vec::new() }),
    )
    .expect("a raw record");
    let mut ann = open_on(&relay, "ann", Role::Edit, base.clone());

    let unsupported = ann.unsupported();
    assert_eq!(unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1), "{unsupported:?}");
    assert!(unsupported.proxies >= 1, "the proxy is named as one: {unsupported:?}");
    let message = unsupported.message().expect("the window is warned");
    assert!(message.contains("ACAD_PROXY_ENTITY"), "{message}");

    // Editing goes on, and the record survives the change set it was not part of.
    let mut engine = base;
    engine.add(&Space::Model, Common::default(), point(7.0)).expect("a point");
    let tick = ann.tick(&engine, &TableRenames::default()).expect("the tick runs");
    assert!(tick.published, "the warning does not hold the drawing's lock");
    assert_eq!(ann.version(), 1);
    assert_eq!(ann.unsupported().types.get("ACAD_PROXY_ENTITY").copied(), Some(1), "the replica keeps the raw record");
}

/// Undo is this participant's own: a peer's change replaces the drawing but not the steps this
/// window published, and taking a step back leaves the peer's work alone.
#[test]
fn a_peers_change_does_not_take_away_this_participants_undo() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let ann_engine = with_point(1.0);
    assert!(ann.tick(&ann_engine, &TableRenames::default()).expect("ann publishes").published);
    assert_eq!(ann.undo_len(), 1, "ann's publish is her own step");

    // Ann's scope lock expires, so bob can edit the same drawing; his session then leaves and
    // hands the lock back, as a client that finished its step does.
    relay.advance_ms(LOCK_TTL_MS + 1);
    let (mut bob, adopted) = open(&relay, "bob", Role::Edit);
    let mut bob_engine = adopted.expect("bob joins ann's point");
    bob_engine.add(&Space::Model, Common::default(), point(2.0)).expect("bob's point");
    assert!(bob.tick(&bob_engine, &TableRenames::default()).expect("bob publishes").published);
    assert_eq!(bob.undo_len(), 1, "bob's step is his own");
    bob.leave().expect("bob leaves and his lock goes");

    let tick = ann.tick(&ann_engine, &TableRenames::default()).expect("ann catches up");
    let both = tick.applied.expect("bob's point is on ann's replica");
    assert_eq!(ann.undo_len(), 1, "a peer's change does not clear this participant's steps");

    let undone = ann.undo(&both).expect("ann's undo").expect("her own step fits");
    let left: Vec<EntityKind> = undone.space(&Space::Model).expect("model space").iter().map(|e| e.kind.clone()).collect();
    assert_eq!(left, vec![point(2.0)], "only the peer's point remains");

    let tick = ann.tick(&undone, &TableRenames::default()).expect("the undo publishes");
    assert!(tick.published);
    assert_eq!(ann.undo_len(), 0);
    assert_eq!(ann.redo_len(), 1, "the step is the one redo brings again");

    let (_, adopted) = open(&relay, "cara", Role::Edit);
    let applied = adopted.expect("the relay keeps the peer's point");
    let left: Vec<EntityKind> = applied.space(&Space::Model).expect("model space").iter().map(|e| e.kind.clone()).collect();
    assert_eq!(left, vec![point(2.0)], "the peer's own point stays on the relay");
}

/// The steps travel with a reconnect: a room that lost its link resumes with the history, and
/// an undo after it takes the step back on the relay like any other write.
#[test]
fn undo_survives_a_reconnect() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let engine = with_point(1.0);
    assert!(ann.tick(&engine, &TableRenames::default()).expect("ann publishes").published);

    let history = ann.history().clone();
    assert_eq!(history.actor(), "ann");
    let session = ann.session().clone();
    let (mut resumed, adopted) = LiveRoom::resume(
        relay.clone(),
        doc(),
        "ann",
        Role::Edit,
        Resume { drawing: ann.drawing(), version: ann.version(), session, history, drafts: ann.drafts().clone() },
    )
    .expect("the session resumes");
    assert!(adopted.is_none(), "nothing was sequenced while the link was down");
    assert_eq!(resumed.undo_len(), 1, "the steps came with the history");

    let current = resumed.drawing();
    let undone = resumed.undo(&current).expect("the resumed room undoes").expect("the step fits");
    assert!(undone.space(&Space::Model).expect("model space").is_empty(), "ann's point is gone");
    assert!(resumed.tick(&undone, &TableRenames::default()).expect("the undo publishes").published);
    assert_eq!(resumed.undo_len(), 0);
    assert_eq!(resumed.redo_len(), 1);
}

/// Redo brings an undone step again, and a new change of this participant clears the redo stack.
#[test]
fn redo_brings_a_step_again_and_a_new_change_clears_it() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let engine = with_point(1.0);
    assert!(ann.tick(&engine, &TableRenames::default()).expect("ann publishes").published);

    let current = ann.drawing();
    let undone = ann.undo(&current).expect("undo").expect("the step fits");
    assert!(ann.tick(&undone, &TableRenames::default()).expect("the undo publishes").published);
    assert_eq!(ann.undo_len(), 0);
    assert_eq!(ann.redo_len(), 1);

    let current = ann.drawing();
    let redone = ann.redo(&current).expect("redo").expect("the step fits");
    let left: Vec<EntityKind> = redone.space(&Space::Model).expect("model space").iter().map(|e| e.kind.clone()).collect();
    assert_eq!(left, vec![point(1.0)], "the step is back");
    assert!(ann.tick(&redone, &TableRenames::default()).expect("the redo publishes").published);
    assert_eq!(ann.undo_len(), 1, "publishing the redo is not a new step");
    assert_eq!(ann.redo_len(), 0);

    // An undo followed by a new change branches: the redo stack is cleared, as in the engine.
    let current = ann.drawing();
    let mut edited = ann.undo(&current).expect("undo").expect("the step fits");
    assert_eq!(ann.redo_len(), 1);
    edited.add(&Space::Model, Common::default(), point(9.0)).expect("a new point");
    assert!(ann.tick(&edited, &TableRenames::default()).expect("the new change publishes").published);
    assert_eq!(ann.redo_len(), 0, "a new step clears the redo stack");
    assert_eq!(ann.undo_len(), 1);
}

/// Undo of a new table record: the inverse names a record id the local diff gave it, which is
/// not the session's, so the publish of the undo is recognised by the drawing it put back. It is
/// not recorded as another step, and the redo step survives.
#[test]
fn undo_of_a_new_layer_is_not_recorded_as_a_new_step() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let mut engine = Drawing::new_metric();
    engine.layers.push(Layer::new("A"));
    assert!(ann.tick(&engine, &TableRenames::default()).expect("ann publishes A").published);

    let current = ann.drawing();
    let undone = ann.undo(&current).expect("undo A").expect("the step fits");
    assert!(ann.tick(&undone, &TableRenames::default()).expect("the undo publishes").published);
    assert_eq!(ann.undo_len(), 0);
    assert_eq!(ann.redo_len(), 1, "the undo of a creation is the redo step");

    // The session registry remembers A as a tombstone, so B gets another record id than the one
    // a registry built from the two drawings alone would give it.
    let mut with_b = undone;
    with_b.layers.push(Layer::new("B"));
    assert!(ann.tick(&with_b, &TableRenames::default()).expect("ann publishes B").published);
    let current = ann.drawing();
    let undone = ann.undo(&current).expect("undo B").expect("the step fits");
    assert!(undone.layers.iter().all(|layer| layer.name != "B"), "B is gone");
    assert!(ann.tick(&undone, &TableRenames::default()).expect("the undo publishes").published);
    assert_eq!(ann.undo_len(), 0, "publishing the undo is not a new step");
    assert_eq!(ann.redo_len(), 1, "and the redo step is still there");
}
