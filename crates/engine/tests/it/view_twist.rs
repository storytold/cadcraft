//! The view twist (VIEWTWIST): DVIEW TWist turns the Model tab's view, ZOOM Previous turns it
//! back, each VPORTS tile keeps its own (DXF VPORT group 51), and VIEW Save/Restore keep it.

use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Session, View, sysvars};
use serde_json::json;

fn session() -> Session {
    let mut s = Session::new();
    s.viewport_px = (1200.0, 800.0);
    s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
    s.execute("view.set", &json!({ "center": [10, 10], "height": 20 })).unwrap();
    s
}

fn typed(s: &mut Session, lines: &[&str]) {
    for l in lines {
        s.cmdline(l).unwrap();
    }
}

fn view(s: &Session) -> View {
    s.state().unwrap().view()
}

fn twist_deg(s: &Session) -> f64 {
    view(s).twist.to_degrees()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn getvar_gives_the_view_twist_in_radians() {
    let mut s = session();
    s.execute("dview", &json!({ "twist": 90 })).unwrap();
    let result = s.execute("lisp", &json!({ "code": r#"(getvar "VIEWTWIST")"# })).unwrap();
    let angle = result["value"].as_str().unwrap().parse::<f64>().unwrap();
    // Lisp prints the result with six significant digits.
    assert!((angle - view(&s).twist).abs() < 1e-5, "getvar gave {angle}, view twist is {}", view(&s).twist);
}

#[test]
fn dview_twist_sets_viewtwist_and_zoom_previous_turns_it_back() {
    let mut s = session();
    assert_eq!(view(&s).twist, 0.0);
    typed(&mut s, &["dview", "", "tw", "30", ""]);
    assert!(near(twist_deg(&s), 30.0), "twist {}", twist_deg(&s));
    let vt = sysvars::get(&s, "VIEWTWIST").and_then(|v| v.as_f64()).unwrap();
    assert!(near(vt, 30.0), "VIEWTWIST {vt}");
    // Only the twist changed; the view is not an undo step.
    assert_eq!((view(&s).center, view(&s).height), (Vec2::new(10.0, 10.0), 20.0));
    assert_eq!(s.state().unwrap().undo.len(), 1, "just the line");
    // Zooming keeps the twist; ZOOM Previous steps back through it.
    s.execute("zoom", &json!({ "mode": "in" })).unwrap();
    assert!(near(twist_deg(&s), 30.0));
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    assert_eq!(view(&s).twist, 0.0);
    assert!(sysvars::is_read_only("VIEWTWIST"));
    // JSON form; negative angles wrap into 0..360.
    s.execute("dview", &json!({ "twist": -90 })).unwrap();
    assert!(near(twist_deg(&s), 270.0));
    // The 3D options are not available yet; the command carries on.
    typed(&mut s, &["dview", "", "ca", ""]);
    assert!(s.current_prompt().is_none());
    // Not in a layout.
    let layout = s.doc().unwrap().layouts.first().map(|l| l.name.clone()).unwrap();
    s.execute("layout.set", &json!({ "name": layout })).unwrap();
    assert!(s.execute("dview", &json!({ "twist": 10 })).is_err());
}

const PAPER: &str = "This command is not available in Paper space.";

#[test]
fn dview_in_paper_space_says_it_is_not_available() {
    let mut s = session();
    let layout = s.doc().unwrap().layouts.first().map(|l| l.name.clone()).unwrap();
    s.execute("layout.set", &json!({ "name": layout })).unwrap();
    let e = s.execute("dview", &json!({ "twist": 10 })).unwrap_err();
    assert_eq!(e.to_string(), PAPER);
    // Typed, it is refused as it starts: no prompt is left open.
    let e = s.cmdline("dview").unwrap_err();
    assert_eq!(e.to_string(), PAPER);
    assert!(s.current_prompt().is_none());
    // view.set can't turn a layout's view either (an untwisted one is fine).
    let e = s.execute("view.set", &json!({ "center": [0, 0], "height": 5, "twist": 15 })).unwrap_err();
    assert_eq!(e.to_string(), PAPER);
    s.execute("view.set", &json!({ "center": [0, 0], "height": 5 })).unwrap();
    assert_eq!(view(&s).twist, 0.0);
}

#[test]
fn a_single_untiled_view_keeps_its_twist_through_a_dxf_round_trip() {
    let mut s = session();
    s.execute("dview", &json!({ "twist": 30 })).unwrap();
    assert!(s.model_tiles().len() <= 1, "untiled");
    let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let written = lines.windows(2).any(|w| w[0] == "51" && w[1].parse::<f64>().is_ok_and(|a| near(a, 30.0)));
    assert!(written, "the lone *ACTIVE VPORT carries group 51");
    // Its aspect is the writer's fallback (1.6), not a 1.0 placeholder: the
    // writer fits the saved view through the aspect it writes.
    let aspect = lines.windows(2).any(|w| w[0] == "41" && w[1].parse::<f64>().is_ok_and(|a| near(a, 1.6)));
    assert!(aspect, "the lone *ACTIVE VPORT carries the fallback aspect in group 41");
    let back = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let mut o = Session::new();
    o.viewport_px = (1200.0, 800.0);
    o.open_drawing(back.clone(), "single", None);
    assert!(near(twist_deg(&o), 30.0), "twist {}", twist_deg(&o));
    assert!(o.model_tiles().len() <= 1, "still untiled");
    // And again: saved from the reopened session, it is still turned.
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(o.doc().unwrap()).as_bytes()).unwrap();
    let mut o2 = Session::new();
    o2.viewport_px = (1200.0, 800.0);
    o2.open_drawing(again, "again", None);
    assert!(near(twist_deg(&o2), 30.0));
    // Turned back (ZOOM Previous here), the drawing keeps no twist.
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    assert_eq!(view(&s).twist, 0.0);
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let mut o3 = Session::new();
    o3.viewport_px = (1200.0, 800.0);
    o3.open_drawing(back, "plain", None);
    assert_eq!(view(&o3).twist, 0.0);
}

/// Twisting a view whose lone tile carries a stored aspect keeps that aspect
/// on the replacement tile (not the 1.6 fallback, not 1.0).
#[test]
fn twisting_keeps_the_previous_tiles_aspect() {
    let mut s = session();
    let tile = cadcraft_doc::VportTile { min: Vec2::ZERO, max: Vec2::new(1.0, 1.0), center: Vec2::ZERO, height: 20.0, aspect: 0.75, twist: 0.0 };
    s.doc_mut().unwrap().vports = vec![cadcraft_doc::VportConfig { name: cadcraft_doc::VportConfig::ACTIVE.into(), tiles: vec![tile] }];
    s.execute("dview", &json!({ "twist": 30 })).unwrap();
    let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let aspect = lines.windows(2).any(|w| w[0] == "41" && w[1].parse::<f64>().is_ok_and(|a| near(a, 0.75)));
    assert!(aspect, "the twisted tile keeps the previous aspect 0.75 in group 41");
}

#[test]
fn zoom_extents_fits_in_the_twisted_frame() {
    let mut s = session();
    s.execute("dview", &json!({ "twist": 90 })).unwrap();
    s.execute("zoom", &json!({ "mode": "extents" })).unwrap();
    let v = view(&s);
    // Turned a quarter, the 100 x 50 line's box stands 100 high on screen.
    assert!(near(v.twist.to_degrees(), 90.0));
    assert!((v.center - Vec2::new(50.0, 25.0)).len() < 1e-6, "{:?}", v.center);
    assert!(near(v.height, 105.0), "height {}", v.height);
}

#[test]
fn each_tile_keeps_its_twist_through_a_dxf_round_trip() {
    let mut s = session();
    s.execute("-vports", &json!({ "option": "2", "arrangement": "vertical" })).unwrap();
    s.execute("dview", &json!({ "twist": 30 })).unwrap();
    let first = s.model_tiles().iter().position(|t| t.active).unwrap();
    s.activate_tile(1 - first).unwrap();
    assert_eq!(view(&s).twist, 0.0, "the other tile has its own twist");
    s.execute("dview", &json!({ "twist": 60 })).unwrap();
    let mut tw: Vec<f64> = s.model_tiles().iter().map(|t| t.view.twist.to_degrees()).collect();
    tw.sort_by(f64::total_cmp);
    assert!(near(tw[0], 30.0) && near(tw[1], 60.0), "{tw:?}");
    // Switching back shows the first tile's twist again.
    s.activate_tile(first).unwrap();
    assert!(near(twist_deg(&s), 30.0));
    // A saved configuration keeps both twists through DXF (VPORT group 51).
    s.execute("-vports", &json!({ "option": "save", "name": "Pair" })).unwrap();
    let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let written = lines.windows(2).any(|w| w[0] == "51" && w[1].parse::<f64>().is_ok_and(|a| near(a, 30.0)));
    assert!(written, "group 51 written");
    let back = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let pair = back.vports.iter().find(|c| c.name == "Pair").unwrap();
    let mut tw: Vec<f64> = pair.tiles.iter().map(|t| t.twist.to_degrees()).collect();
    tw.sort_by(f64::total_cmp);
    assert!(near(tw[0], 30.0) && near(tw[1], 60.0), "{tw:?}");
    // Opened, restoring the configuration shows each tile turned as saved.
    let mut o = Session::new();
    o.viewport_px = (1200.0, 800.0);
    o.open_drawing(back, "pair", None);
    o.execute("-vports", &json!({ "option": "restore", "name": "Pair" })).unwrap();
    let mut tw: Vec<f64> = o.model_tiles().iter().map(|t| t.view.twist.to_degrees()).collect();
    tw.sort_by(f64::total_cmp);
    assert!(near(tw[0], 30.0) && near(tw[1], 60.0), "{tw:?}");
}

#[test]
fn opening_a_tiled_drawing_shows_the_current_tile_twisted() {
    let mut s = session();
    s.execute("dview", &json!({ "twist": 45 })).unwrap();
    s.execute("-vports", &json!({ "option": "2" })).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let mut o = Session::new();
    o.viewport_px = (1200.0, 800.0);
    o.open_drawing(back, "tiled", None);
    assert!(near(twist_deg(&o), 45.0), "twist {}", twist_deg(&o));
}

#[test]
fn view_save_and_restore_keep_the_twist() {
    let mut s = session();
    s.execute("dview", &json!({ "twist": 30 })).unwrap();
    s.execute("view", &json!({ "option": "save", "name": "Turned" })).unwrap();
    let saved = s.doc().unwrap().views.iter().find(|v| v.name == "Turned").map(|v| v.twist.to_degrees()).unwrap();
    assert!(near(saved, 30.0));
    s.execute("dview", &json!({ "twist": 0 })).unwrap();
    s.execute("view.set", &json!({ "center": [80, 40], "height": 3 })).unwrap();
    assert_eq!(view(&s).twist, 0.0);
    s.execute("view", &json!({ "option": "restore", "name": "Turned" })).unwrap();
    assert!(near(twist_deg(&s), 30.0));
    assert!((view(&s).center - Vec2::new(10.0, 10.0)).len() < 1e-9);
    // view.set keeps the twist unless given one.
    s.execute("view.set", &json!({ "center": [0, 0], "height": 5 })).unwrap();
    assert!(near(twist_deg(&s), 30.0));
    s.execute("view.set", &json!({ "center": [0, 0], "height": 5, "twist": 15 })).unwrap();
    assert!(near(twist_deg(&s), 15.0));
}

#[test]
fn a_drag_window_in_a_twisted_view_is_aligned_with_the_screen() {
    let mut s = session();
    let a = s.execute("line", &json!({ "points": [[6.5, -8], [7.5, -8]] })).unwrap();
    let a = cadcraft_doc::Handle::parse_hex(a["handles"][0].as_str().unwrap()).unwrap();
    s.execute("line", &json!({ "points": [[12, -7], [12.5, -7]] })).unwrap();
    s.execute("dview", &json!({ "twist": 45 })).unwrap();
    // On screen this drag is a 10 by 10 square; in the drawing it is a diamond round
    // (7.07, -10), and its world box has no height at all, so it held nothing before.
    let start = Vec2::new(0.0, -10.0);
    s.idle_click(start, false).unwrap();
    assert!(s.pending_window.is_some());
    s.idle_click(start + Vec2::new(10.0 * 2f64.sqrt(), 0.0), false).unwrap();
    assert_eq!(s.selection(), vec![a]);
}

/// As with the box of an untwisted view, a window holds what ends on its side, and a crossing
/// window inside a fill takes it.
#[test]
fn a_drag_window_in_a_twisted_view_keeps_the_rules_of_a_box() {
    let drag = |points: serde_json::Value, command: &str, from: Vec2, to: Vec2| {
        let mut s = Session::new();
        s.viewport_px = (1200.0, 800.0);
        s.execute(command, &json!({ "points": points })).unwrap();
        s.execute("dview", &json!({ "twist": 90 })).unwrap();
        assert!(s.begin_window(from));
        s.idle_click(to, false).unwrap();
        s.selection().len()
    };
    assert_eq!(drag(json!([[2, 5], [10, 5]]), "line", Vec2::new(0.0, 10.0), Vec2::new(10.0, 0.0)), 1);
    assert_eq!(drag(json!([[0, 0], [20, 0], [0, 20]]), "solid", Vec2::new(2.0, 6.0), Vec2::new(4.0, 8.0)), 1);
}

/// At a whole number of quarter turns the window on screen is the box between the two corners,
/// so it takes a block holding an XLINE as the box does (the infinite line adds nothing to the
/// block's bounds); at a slanted twist the turned window rules apply.
#[test]
fn a_drag_window_at_a_quarter_turn_takes_what_the_box_takes() {
    use cadcraft_doc::{Block, Common, Entity, EntityKind, Handle, Insert, RayLine, Space};
    use cadcraft_engine::geom::Vec3;
    let side = |n: u64, a: (f64, f64), b: (f64, f64)| {
        Entity::new(Handle(n), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) }))
    };
    let drag = |twist: i32, from: Vec2, to: Vec2| {
        let mut s = Session::new();
        s.viewport_px = (1200.0, 800.0);
        let d = s.doc_mut().unwrap();
        let mut block = Block::new("framed");
        block.entities.push(Entity::new(Handle(10), EntityKind::XLine(RayLine { base: Vec3::new(5.0, 5.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) })));
        block.entities.push(side(11, (0.0, 0.0), (10.0, 0.0)));
        block.entities.push(side(12, (10.0, 0.0), (10.0, 10.0)));
        block.entities.push(side(13, (10.0, 10.0), (0.0, 10.0)));
        block.entities.push(side(14, (0.0, 10.0), (0.0, 0.0)));
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "framed".into(), ..Default::default() })).unwrap();
        s.execute("view.set", &json!({ "center": [5, 5], "height": 20 })).unwrap();
        s.execute("dview", &json!({ "twist": twist })).unwrap();
        assert!(s.begin_window(from));
        s.idle_click(to, false).unwrap();
        s.selection().len()
    };
    // Each drag goes left to right on screen (a window), round the whole block.
    assert_eq!(drag(0, Vec2::new(-1.0, 11.0), Vec2::new(11.0, -1.0)), 1);
    assert_eq!(drag(90, Vec2::new(-1.0, 11.0), Vec2::new(11.0, -1.0)), 1);
    assert_eq!(drag(180, Vec2::new(11.0, -1.0), Vec2::new(-1.0, 11.0)), 1);
    assert_eq!(drag(270, Vec2::new(-1.0, -1.0), Vec2::new(11.0, 11.0)), 1);
}

/// At a slanted twist a drag window is a turned rectangle in the drawing. A window round a block
/// holding an XLINE takes it (the infinite line has no end to hold), a block of nothing but an
/// XLINE stays out of a window, and a crossing window inside a SOLID, or inside what a block
/// reference fills, takes the object.
#[test]
fn a_drag_window_at_a_slanted_twist_keeps_the_rules_of_a_box() {
    use cadcraft_doc::{Block, Common, Entity, EntityKind, Handle, Insert, RayLine, Solid, Space};
    use cadcraft_engine::geom::Vec3;
    const TWIST: f64 = 30.0;
    let xline = || Entity::new(Handle(10), EntityKind::XLine(RayLine { base: Vec3::new(5.0, 5.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) }));
    let side = |n: u64, a: (f64, f64), b: (f64, f64)| {
        Entity::new(Handle(n), EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) }))
    };
    let corners = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, 20.0, 0.0), Vec3::new(0.0, 20.0, 0.0)];
    let solid = move || Entity::new(Handle(20), EntityKind::Solid(Solid { corners }));
    // A drag round `centre`, `half` out to each side on screen: left to right for a window,
    // right to left for a crossing window.
    let drag = |block: Vec<Entity>, direct: Option<EntityKind>, centre: Vec2, half: f64, crossing: bool| {
        let mut s = Session::new();
        s.viewport_px = (1200.0, 800.0);
        let d = s.doc_mut().unwrap();
        if !block.is_empty() {
            let mut b = Block::new("held");
            for e in block {
                b.entities.push(e);
            }
            d.blocks.insert(b.name.clone(), std::sync::Arc::new(b));
            d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "held".into(), ..Default::default() })).unwrap();
        }
        if let Some(kind) = direct {
            d.add(&Space::Model, Common::default(), kind).unwrap();
        }
        s.execute("view.set", &json!({ "center": [5, 5], "height": 20 })).unwrap();
        s.execute("dview", &json!({ "twist": TWIST })).unwrap();
        let turn = -TWIST.to_radians();
        let (left, right) = (centre + Vec2::new(-half, half).rotate(turn), centre + Vec2::new(half, -half).rotate(turn));
        let (from, to) = if crossing { (right, left) } else { (left, right) };
        assert!(s.begin_window(from));
        s.idle_click(to, false).unwrap();
        s.selection().len()
    };
    let framed = || {
        vec![
            xline(),
            side(11, (0.0, 0.0), (10.0, 0.0)),
            side(12, (10.0, 0.0), (10.0, 10.0)),
            side(13, (10.0, 10.0), (0.0, 10.0)),
            side(14, (0.0, 10.0), (0.0, 0.0)),
        ]
    };
    let centre = Vec2::new(5.0, 5.0);
    assert_eq!(drag(framed(), None, centre, 9.0, false), 1);
    assert_eq!(drag(vec![xline()], None, centre, 9.0, false), 0);
    // Inside the SOLID's fill, away from its outline, and inside a block's SOLID.
    let inside = Vec2::new(4.0, 4.0);
    assert_eq!(drag(Vec::new(), Some(solid().kind), inside, 0.5, true), 1);
    assert_eq!(drag(vec![solid()], None, inside, 0.5, true), 1);
    // The same window in the empty corner of the triangle's box selects nothing.
    assert_eq!(drag(vec![solid()], None, Vec2::new(16.0, 16.0), 0.5, true), 0);
}

/// The preview uses the Model tab's live view, as PLOT does: on a tiled Model tab that is the
/// active tile's twist, not the drawing's saved first `*Active` tile.
#[test]
fn preview_follows_the_active_tiles_live_twist() {
    let preview = |s: &mut Session| s.execute("preview", &json!({ "layout": "Model", "width": 200 })).unwrap()["data"].as_str().unwrap().to_string();
    let mut plain = session();
    let plain_png = preview(&mut plain);
    let mut untiled = session();
    untiled.execute("dview", &json!({ "twist": 90 })).unwrap();
    let turned_png = preview(&mut untiled);
    assert_ne!(turned_png, plain_png, "the twist turns the preview");
    // Split, then twist the current tile: the drawing's saved tiles still hold the old view.
    let mut tiled = session();
    tiled.execute("-vports", &json!({ "option": "2", "arrangement": "vertical" })).unwrap();
    tiled.execute("dview", &json!({ "twist": 90 })).unwrap();
    assert_eq!(preview(&mut tiled), turned_png, "the current tile's live twist shapes the preview");
    // Split while twisted, then turn the other tile back: the saved first tile stays twisted.
    let mut stale = session();
    stale.execute("dview", &json!({ "twist": 90 })).unwrap();
    stale.execute("-vports", &json!({ "option": "2", "arrangement": "vertical" })).unwrap();
    let other = stale.model_tiles().iter().position(|t| !t.active).unwrap();
    stale.activate_tile(other).unwrap();
    stale.execute("dview", &json!({ "twist": 0 })).unwrap();
    assert_eq!(preview(&mut stale), plain_png, "the untwisted active tile plots untwisted");
}
