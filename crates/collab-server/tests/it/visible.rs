//! The large-drawing side of TASK.md §7: a space streams the viewport a peer looks at, page by
//! page, from a spatial index of the authoritative drawing, and a cursor is tied to a version.
//!
//! The room is the real one; its command layer takes a serialized change set, as the big-drawing
//! conformance does, so a version moves exactly the way a command moves it in the server.

use cadcraft_collab::{Change, VISIBLE_AREA_PAGE, apply, diff};
use cadcraft_collab_client::Role;
use cadcraft_collab_server::{LiveRelay, Peer, Room, VisiblePage};
use cadcraft_doc::geom::{Bounds2, Vec2, Vec3};
use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Line, Space};
use craft_live::DocumentId;

/// Entities in the band the pages stream: more than a few pages of the default size.
const BAND: usize = 6_000;
/// Entities in the band the query must leave out.
const ELSEWHERE: usize = 100;

fn band_line(index: usize) -> EntityKind {
    let x = index as f64;
    EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) })
}

fn drawing() -> Drawing {
    let mut drawing = Drawing::new_metric();
    for index in 0..BAND {
        drawing.add(&Space::Model, Common::default(), band_line(index)).expect("a band line");
    }
    for index in 0..ELSEWHERE {
        let x = index as f64;
        drawing
            .add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 100.0, 0.0), b: Vec3::new(x, 101.0, 0.0) }))
            .expect("a line elsewhere");
    }
    drawing
}

fn area(min: (f64, f64), max: (f64, f64)) -> Bounds2 {
    Bounds2::new(Vec2::new(min.0, min.1), Vec2::new(max.0, max.1))
}

fn executor(drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
    let changes: Vec<Change> = serde_json::from_str(payload).map_err(|error| error.to_string())?;
    apply(drawing, &changes).map_err(|error| error.to_string())?;
    Ok(changes)
}

fn draw_order(drawing: &Drawing) -> Vec<Handle> {
    drawing.space(&Space::Model).map(|store| store.iter().map(|entity| entity.handle).collect()).unwrap_or_default()
}

/// Follow the pages the way a client does: a new version starts the cursor over.
fn stream(room: &mut Room, area: &Bounds2, cap: usize) -> (Vec<VisiblePage>, Vec<Handle>) {
    let mut pages = Vec::new();
    let mut handles = Vec::new();
    let mut after = 0;
    loop {
        let page = room.visible_area(&Space::Model, area, after, cap);
        assert!(page.handles.len() <= cap, "a page never exceeds its cap");
        pages.push(page.clone());
        handles.extend(page.handles);
        match page.next {
            Some(next) => {
                assert!(next > after, "the cursor moves forward");
                after = next;
            }
            None => break,
        }
    }
    (pages, handles)
}

#[test]
fn a_viewport_streams_only_its_band_and_pages_cover_it_once() {
    let base = drawing();
    let all = draw_order(&base);
    let mut room = Room::new(base, executor);
    let view = area((-0.5, -0.5), (BAND as f64 - 0.5, 1.5));

    let (pages, handles) = stream(&mut room, &view, VISIBLE_AREA_PAGE);
    assert!(pages.len() > 1, "the band takes more than one page");
    assert!(pages.iter().all(|page| page.version == 0), "the whole stream is one version");
    assert_eq!(pages[0].matches, BAND, "the query counts the band, not the whole space");
    assert_eq!(handles.len(), BAND);
    assert_eq!(handles, all[..BAND].to_vec(), "the pages carry the band in draw order and nothing else");

    let (_, elsewhere) = stream(&mut room, &area((-0.5, 99.5), (ELSEWHERE as f64, 101.5)), VISIBLE_AREA_PAGE);
    assert_eq!(elsewhere, all[BAND..].to_vec(), "the other band is its own answer");
    assert_eq!(room.visible_area(&Space::Model, &Bounds2::EMPTY, 0, 16).matches, 0, "an empty viewport names nothing");
}

#[test]
fn a_change_moves_the_version_and_the_cursor_starts_over() {
    let base = drawing();
    let mut room = Room::new(base.clone(), executor);
    let view = area((-0.5, -0.5), (BAND as f64 - 0.5, 1.5));
    let (pages, _) = stream(&mut room, &view, VISIBLE_AREA_PAGE);
    assert_eq!(pages.last().and_then(|page| page.next), None);

    // The engine inserts one more line inside the viewport, as a command's change set.
    let mut engine = base.clone();
    engine
        .add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.5, 0.0, 0.0), b: Vec3::new(0.5, 1.0, 0.0) }))
        .expect("an inserted line");
    let changes = diff(&base, &engine, &Space::Model).expect("the insertion is one change");
    let payload = serde_json::to_string(&changes).expect("the change set encodes");
    let peer = Peer::new("ann", "w1", Role::Editor);
    let _ = room.join(peer.clone());
    room.submit(&peer, "a1", &payload).expect("the insertion runs");

    let fresh = room.visible_area(&Space::Model, &view, 0, VISIBLE_AREA_PAGE);
    assert_eq!(fresh.version, 1, "the page names the version it was indexed at");
    assert_eq!(fresh.matches, BAND + 1, "the new line is in the viewport");
    assert_eq!(room.visible_area(&Space::Model, &view, BAND, VISIBLE_AREA_PAGE).next, None, "an old cursor ends at the old count");
}

#[test]
fn the_relay_answers_the_same_page_as_its_room() {
    let base = drawing();
    let view = area((-0.5, -0.5), (BAND as f64 - 0.5, 1.5));
    let mut room = Room::new(base, executor);
    let expected = room.visible_area(&Space::Model, &view, 0, 32);
    let relay = LiveRelay::new(DocumentId::new("visible.dxf"), room);
    let page = relay.visible_area(&Space::Model, &view, 0, 32);
    assert_eq!(page.version, expected.version);
    assert_eq!(page.matches, expected.matches);
    assert_eq!(page.handles, expected.handles);
}
