//! MIRROR keeps an MTEXT reading forward, as it keeps a TEXT (#1169): the mirrored copy keeps the
//! source's rotation instead of turning upside down, and fills the box its mirror image would.
//! MTEXT has no backwards or upside-down flags, so MIRRTEXT 1 has nothing to mirror it with either.

use cadcraft_doc::{Drawing, EntityKind, MText};
use cadcraft_engine::Session;
use serde_json::{Value, json};

/// The rotation in degrees of the TEXT or MTEXT with handle `h` (as a hex string).
fn rotation(s: &Session, h: &str) -> f64 {
    let d = s.doc().unwrap();
    let e = d.model.iter().find(|e| e.handle.hex() == h).unwrap();
    match &e.kind {
        EntityKind::Text(t) => t.rotation.to_degrees(),
        EntityKind::MText(t) => t.rotation.to_degrees(),
        k => panic!("not a text: {k:?}"),
    }
}

fn handle(v: &Value) -> String {
    v["handle"].as_str().unwrap().to_string()
}

/// The insertion point and attachment of the MTEXT with handle `h`.
fn placement(s: &Session, h: &str) -> (f64, f64, u8) {
    let d = s.doc().unwrap();
    match &d.model.iter().find(|e| e.handle.hex() == h).unwrap().kind {
        EntityKind::MText(t) => (t.insert.x, t.insert.y, t.attach),
        k => panic!("not an MTEXT: {k:?}"),
    }
}

/// The handle of the copy a MIRROR about the line `p1`-`p2` makes of `h`.
fn mirrored(s: &mut Session, h: &str, p1: [i32; 2], p2: [i32; 2]) -> String {
    let r = s.execute("mirror", &json!({ "handles": [h], "p1": p1, "p2": p2 })).unwrap();
    r["handles"][0].as_str().unwrap().to_string()
}

/// About a line across the text, a mirrored MTEXT with a defined width fills the box its mirror
/// image would: the source's box runs from x = 10 to 60, so the copy's runs from -60 to -10, on
/// its own side of the mirror line. The attachment stays, and mirroring back gives the source's
/// insertion point again. Before, a left-attached copy started at -10 and ran back over the line.
#[test]
fn a_mirrored_mtext_fills_the_box_of_its_mirror_image() {
    for (justify, x, copy_x) in [("TL", 10.0, -60.0), ("TC", 35.0, -35.0), ("TR", 60.0, -10.0), ("ML", 10.0, -60.0), ("BR", 60.0, -10.0)] {
        let mut s = Session::new();
        let source = handle(&s.execute("mtext", &json!({ "at": [x, 30], "text": "MTEXT", "height": 5, "width": 50, "justify": justify })).unwrap());
        let copy = mirrored(&mut s, &source, [0, 0], [0, 100]);
        let (cx, cy, attach) = placement(&s, &copy);
        assert!((cx - copy_x).abs() < 1e-9 && (cy - 30.0).abs() < 1e-9, "{justify}: copy at ({cx}, {cy}), want ({copy_x}, 30)");
        assert_eq!(attach, placement(&s, &source).2, "{justify}: the attachment stays");
        let back = mirrored(&mut s, &copy, [0, 0], [0, 100]);
        let (bx, by, _) = placement(&s, &back);
        assert!((bx - x).abs() < 1e-9 && (by - 30.0).abs() < 1e-9, "{justify}: mirrored back to ({bx}, {by})");
    }
    // Without a defined width only the font knows the box, so the insertion point is mirrored.
    let mut s = Session::new();
    let source = handle(&s.execute("mtext", &json!({ "at": [10, 30], "text": "MTEXT", "height": 5 })).unwrap());
    let copy = mirrored(&mut s, &source, [0, 0], [0, 100]);
    assert!((placement(&s, &copy).0 + 10.0).abs() < 1e-9);
}

/// The issue's case: a TEXT and an MTEXT mirrored together about a vertical line, with MIRRTEXT 0
/// and 1. Before the fix the MTEXT copy came out at 180 degrees, upside down.
#[test]
fn a_mirrored_mtext_reads_forward_like_a_text() {
    for mirrtext in [0, 1] {
        let mut s = Session::new();
        s.execute("setvar", &json!({ "name": "MIRRTEXT", "value": mirrtext })).unwrap();
        let text = handle(&s.execute("text", &json!({ "at": [10, 10], "text": "TEXT", "height": 5 })).unwrap());
        let mtext = handle(&s.execute("mtext", &json!({ "at": [10, 30], "text": "MTEXT", "height": 5, "width": 50 })).unwrap());
        let r = s.execute("mirror", &json!({ "handles": [text, mtext], "p1": [0, 0], "p2": [0, 100] })).unwrap();
        let copies: Vec<String> = r["handles"].as_array().unwrap().iter().map(|h| h.as_str().unwrap().to_string()).collect();
        assert_eq!(copies.len(), 2);
        for copy in &copies {
            let angle = rotation(&s, copy);
            assert!(angle.abs() < 1e-9, "MIRRTEXT {mirrtext}: copy {copy} at {angle} degrees");
        }
    }
}

/// A turned MTEXT keeps its own angle when mirrored, about a horizontal line too, while a rotation
/// still turns it.
#[test]
fn only_mirroring_leaves_an_mtext_angle_alone() {
    let mut s = Session::new();
    let mtext = handle(&s.execute("mtext", &json!({ "at": [10, 30], "text": "MTEXT", "height": 5, "width": 50, "rotation": 30 })).unwrap());
    assert!((rotation(&s, &mtext) - 30.0).abs() < 1e-9);
    for (p1, p2) in [([0, 0], [0, 100]), ([0, 0], [100, 0])] {
        let r = s.execute("mirror", &json!({ "handles": [mtext], "p1": p1, "p2": p2 })).unwrap();
        let copy = r["handles"][0].as_str().unwrap().to_string();
        assert!((rotation(&s, &copy) - 30.0).abs() < 1e-9, "mirrored about {p1:?}-{p2:?}: {}", rotation(&s, &copy));
    }
    s.execute("rotate", &json!({ "handles": [mtext], "base": [0, 0], "angle": 90 })).unwrap();
    assert!((rotation(&s, &mtext) - 120.0).abs() < 1e-9, "{}", rotation(&s, &mtext));
}

/// A block "NOTE" holding one MTEXT at (10, 0), turned by `angle`, and a reference to it at the
/// origin, reflected (scale 1, -1) and turned by 30 degrees.
fn reflected_note(angle: f64) -> (Session, String) {
    let mut s = Session::new();
    let text = handle(&s.execute("mtext", &json!({ "at": [10, 0], "text": "MTEXT", "height": 5, "width": 50, "rotation": angle })).unwrap());
    s.execute("block", &json!({ "name": "NOTE", "handles": [text], "base": [0, 0] })).unwrap();
    let insert = handle(&s.execute("insert", &json!({ "name": "NOTE", "at": [0, 0], "scale": [1, -1], "rotation": 30 })).unwrap());
    (s, insert)
}

/// A reference reflected and turned shows its MTEXT on the mirrored baseline, and EXPLODE keeps it
/// there, turned within the block or not. Only MIRROR itself holds an MTEXT's angle.
#[test]
fn exploding_a_reflected_block_keeps_its_mtext_on_the_blocks_baseline() {
    for (inside, drawn) in [(0.0, 30.0), (20.0, 10.0)] {
        let (mut s, insert) = reflected_note(inside);
        let pieces = s.execute("explode", &json!({ "handles": [insert] })).unwrap();
        let copy = pieces["handles"][0].as_str().unwrap().to_string();
        assert!((rotation(&s, &copy) - drawn).abs() < 1e-9, "turned {inside}: baseline {}", rotation(&s, &copy));
        let (x, y, _) = placement(&s, &copy);
        let (want_x, want_y) = (10.0 * 30f64.to_radians().cos(), 10.0 * 30f64.to_radians().sin());
        assert!((x - want_x).abs() < 1e-9 && (y - want_y).abs() < 1e-9, "at ({x}, {y}), want ({want_x}, {want_y})");
    }
}

/// Opening such a reference with REFEDIT and saving it untouched leaves the block's MTEXT as it
/// was: the way into the drawing and the way back reflect it twice.
#[test]
fn refedit_saves_an_untouched_mtext_of_a_reflected_reference_unchanged() {
    let (mut s, insert) = reflected_note(0.0);
    s.execute("refedit", &json!({ "handle": insert })).unwrap();
    s.execute("refclose", &json!({ "save": true })).unwrap();
    let block = s.doc().unwrap().block("NOTE").unwrap();
    let mtext = block.entities.iter().find_map(|e| match &e.kind {
        EntityKind::MText(t) => Some(t),
        _ => None,
    });
    let t = mtext.expect("the block keeps its MTEXT");
    let turned = cadcraft_geom::norm_angle(t.rotation).to_degrees();
    assert!(turned.min(360.0 - turned) < 1e-9, "saved at {turned} degrees");
    assert!((t.insert.x - 10.0).abs() < 1e-9 && t.insert.y.abs() < 1e-9, "saved at ({}, {})", t.insert.x, t.insert.y);
}

/// Grip MIRROR keeps an MTEXT's angle as MIRROR does: the command, a hot grip and its preview.
#[test]
fn grip_mirror_keeps_an_mtext_angle_as_mirror_does() {
    for angle in [90.0, 20.0] {
        let turned = || {
            let mut s = Session::new();
            let h = handle(&s.execute("mtext", &json!({ "at": [10, 30], "text": "MTEXT", "height": 5, "width": 50, "rotation": angle })).unwrap());
            (s, h)
        };
        let (mut s, h) = turned();
        s.execute("grip.mirror", &json!({ "handles": [h], "base": [0, 0], "to": [10, 0] })).unwrap();
        assert!((rotation(&s, &h) - angle).abs() < 1e-9, "command, {angle}: {}", rotation(&s, &h));

        // The insertion grip made hot, Enter on to ** MIRROR **, then the line's second point.
        let (mut s, h) = turned();
        let id = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.start_grip_edit(&[(id, 0)]).unwrap();
        for _ in 0..4 {
            s.cmdline("").unwrap();
        }
        assert!(s.prompt_text().contains("MIRROR"), "{}", s.prompt_text());
        let shown = s.preview(cadcraft_geom::Vec2::new(40.0, 30.0));
        let previewed = shown.iter().find_map(|e| match &e.kind {
            EntityKind::MText(t) => Some(t.rotation.to_degrees()),
            _ => None,
        });
        let previewed = previewed.expect("the preview shows the MTEXT");
        assert!((previewed - angle).abs() < 1e-9, "preview, {angle}: {previewed}");
        s.cmdline("40,30").unwrap();
        assert!((rotation(&s, &h) - angle).abs() < 1e-9, "hot grip, {angle}: {}", rotation(&s, &h));
    }
}

/// The x-extent of the box `t` is laid out in, across all its columns.
fn extent_of(d: &Drawing, t: &MText) -> (f64, f64) {
    cadcraft_render::layout_mtext_entity(d, t)
        .column_bounds
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| (lo.min(b.min.x), hi.max(b.max.x)))
}

/// The x-extent of the box the MTEXT with handle `h` is laid out in, across all its columns.
fn columns_extent(s: &Session, h: &str) -> (f64, f64) {
    let d = s.doc().unwrap();
    let e = d.model.iter().find(|e| e.handle.hex() == h).unwrap();
    let EntityKind::MText(t) = &e.kind else { panic!("not an MTEXT") };
    extent_of(d, t)
}

/// The arguments of a three-line dynamic-column MTEXT at (10, 30) that lays out wider than one column.
fn dynamic_columns() -> Value {
    json!({
        "at": [10, 30], "text": "A\\PB\\PC", "height": 1, "width": 50, "justify": "TL",
        "columns": { "type": "dynamic", "height": 1, "gutter": 5 }
    })
}

/// A line a hair off perpendicular to horizontal text, the tolerance the box shift admits, reflects
/// the text twice back to its insertion point: the shift follows the mirror line's normal, which a
/// reflection negates, so the second MIRROR takes it back. Along the text it drifted by the width
/// times the angle off perpendicular (about 1e-3 here).
#[test]
fn mirroring_an_mtext_twice_about_a_near_perpendicular_line_returns_it() {
    let mut s = Session::new();
    let source = handle(&s.execute("mtext", &json!({ "at": [10, 30], "text": "MTEXT", "height": 5, "width": 50, "justify": "TL" })).unwrap());
    let mirror = |s: &mut Session, h: &str| {
        let r = s.execute("mirror", &json!({ "handles": [h], "p1": [0.0, 0.0], "p2": [0.001, 100.0] })).unwrap();
        r["handles"][0].as_str().unwrap().to_string()
    };
    let copy = mirror(&mut s, &source);
    // The copy's insertion point, worked out by hand: the source's (10, 30) reflected across the
    // line through the origin with unit direction (ux, uy), then shifted a whole width (50) back
    // against the line's normal n = (nx, ny), because the TL text runs along +x and crosses the line.
    let (dx, dy) = (0.001_f64, 100.0_f64);
    let len = dx.hypot(dy);
    let (ux, uy) = (dx / len, dy / len);
    let dot = 10.0 * ux + 30.0 * uy;
    let (rx, ry) = (2.0 * dot * ux - 10.0, 2.0 * dot * uy - 30.0);
    let (nx, ny) = (-uy, ux);
    let (want_x, want_y) = (rx - 50.0 * nx * nx, ry - 50.0 * nx * ny);
    let (cx, cy, _) = placement(&s, &copy);
    assert!((cx - want_x).abs() < 1e-9 && (cy - want_y).abs() < 1e-9, "copy at ({cx}, {cy}), want ({want_x}, {want_y})");
    assert!(cx < 0.0, "the copy is on the other side of the mirror line: {cx}");
    // Mirrored again the shift is negated too, so the source's insertion point comes back.
    let back = mirror(&mut s, &copy);
    let (bx, by, _) = placement(&s, &back);
    assert!((bx - 10.0).abs() < 1e-9 && (by - 30.0).abs() < 1e-9, "mirrored back to ({bx}, {by}), want (10, 30)");
}

/// Dynamic columns make as many columns as the text needs, so the box a MIRROR fills is the laid-out
/// one: three columns of 50 with gutters of 5 here, not the one the dynamic column count records.
/// Reflected about the vertical line x = 0, the copy's box is the source's box mirrored across it.
#[test]
fn a_mirrored_dynamic_column_mtext_fills_the_box_of_its_laid_out_columns() {
    let mut s = Session::new();
    let source = handle(&s.execute("mtext", &dynamic_columns()).unwrap());
    let (src_lo, src_hi) = columns_extent(&s, &source);
    assert!(src_hi - src_lo > 50.0, "the text lays out wider than one column: {src_lo}..{src_hi}");
    let copy = mirrored(&mut s, &source, [0, 0], [0, 100]);
    let (lo, hi) = columns_extent(&s, &copy);
    assert!((lo + src_hi).abs() < 1e-9 && (hi + src_lo).abs() < 1e-9, "copy box {lo}..{hi}, mirror of {src_lo}..{src_hi}");
    let (cx, _, attach) = placement(&s, &copy);
    assert_eq!(attach, placement(&s, &source).2, "the attachment stays");
    assert!((cx - (-src_hi)).abs() < 1e-9, "copy inserted at {cx}, want {}", -src_hi);
}

/// `[lo, hi, x, y]` of an MTEXT: its laid-out box's x-extent and its insertion point.
fn landed(s: &Session, h: &str) -> [f64; 4] {
    let (x, y, _) = placement(s, h);
    let (lo, hi) = columns_extent(s, h);
    [lo, hi, x, y]
}

fn assert_same_box(got: [f64; 4], want: [f64; 4], what: &str) {
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-9, "{what}: [lo, hi, x, y] {got:?}, want {want:?}");
    }
}

/// Grip MIRROR lands a dynamic-column MTEXT where MIRROR does about the same line, which runs
/// through the insertion grip (10, 30) across the text: MIRROR with copies kept, `grip.mirror`, and
/// a hot grip whose preview at the line's second point is what its commit then lands.
#[test]
fn a_grip_mirror_of_a_dynamic_column_mtext_lands_where_mirror_does() {
    let mut s = Session::new();
    let source = handle(&s.execute("mtext", &dynamic_columns()).unwrap());
    let copy = mirrored(&mut s, &source, [10, 0], [10, 100]);
    let want = landed(&s, &copy);
    assert!(want[1] - want[0] > 50.0, "the copy lays out wider than one column: {want:?}");

    let mut s = Session::new();
    let source = handle(&s.execute("mtext", &dynamic_columns()).unwrap());
    s.execute("grip.mirror", &json!({ "handles": [source], "base": [10, 30], "to": [10, 100] })).unwrap();
    assert_same_box(landed(&s, &source), want, "grip.mirror");

    // The hot grip's preview, then its commit at the same point.
    let mut s = Session::new();
    let source = handle(&s.execute("mtext", &dynamic_columns()).unwrap());
    let id = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.start_grip_edit(&[(id, 0)]).unwrap();
    for _ in 0..4 {
        s.cmdline("").unwrap();
    }
    assert!(s.prompt_text().contains("MIRROR"), "{}", s.prompt_text());
    let shown = s.preview(cadcraft_geom::Vec2::new(10.0, 100.0));
    let previewed = shown
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::MText(t) => Some(t.clone()),
            _ => None,
        })
        .expect("the preview shows the MTEXT");
    let (lo, hi) = extent_of(s.doc().unwrap(), &previewed);
    assert_same_box([lo, hi, previewed.insert.x, previewed.insert.y], want, "hot grip preview");
    s.cmdline("10,100").unwrap();
    assert_same_box(landed(&s, &source), want, "hot grip commit");
}

/// A width of three paper units covers three drawing units at 1:1 and 150 at 1:50 (#5109).
fn annotative_mtext(s: &mut Session, justify: &str) -> String {
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let h = handle(&s.execute("mtext", &json!({ "at": [0, 0], "text": "A", "height": 0.25, "width": 3, "justify": justify })).unwrap());
    s.execute("objectscale", &json!({ "handles": [h], "add": "1:50" })).unwrap();
    h
}

fn shown(s: &Session, h: &str, factor: f64) -> MText {
    let d = s.doc().unwrap();
    let e = d.model.iter().find(|e| e.handle.hex() == h).unwrap();
    let cadcraft_doc::AnnoDraw::Scaled { factor, by } = d.anno_draw_in(e, Some(factor)) else { panic!("expected annotative text") };
    let EntityKind::MText(t) = d.anno_placed(e, factor, by).kind else { panic!("expected MTEXT") };
    t
}

#[test]
fn mirror_fits_the_annotative_mtext_box_at_each_scale() {
    for (justify, side) in [("TL", -1.0), ("TC", 0.0), ("TR", 1.0)] {
        let mut s = Session::new();
        let source = annotative_mtext(&mut s, justify);
        let copy = mirrored(&mut s, &source, [10, 0], [10, 100]);
        let back = mirrored(&mut s, &copy, [10, 0], [10, 100]);
        for f in [1.0, 50.0] {
            let original = shown(&s, &source, f);
            assert!((original.width - 3.0 * f).abs() < 1e-9);
            let reflected = shown(&s, &copy, f);
            let want = 20.0 - original.insert.x + side * original.width;
            assert!((reflected.insert.x - want).abs() < 1e-9, "{justify} at 1:{f}: want {want}, got {}", reflected.insert.x);
            assert!((shown(&s, &back, f).insert.x - original.insert.x).abs() < 1e-9, "mirroring twice at 1:{f}");
        }
    }
}

fn moved_at_fifty(s: &mut Session, justify: &str) -> (String, cadcraft_doc::Handle, MText) {
    let h = annotative_mtext(s, justify);
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
    s.execute("grip.move", &json!({ "handle": h, "index": 0, "to": [5, 0] })).unwrap();
    let before = shown(s, &h, 50.0);
    let id = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    (h, id, before)
}

fn check_preview(preview: &[cadcraft_doc::Entity], after: &MText) {
    let Some(t) = preview.iter().find_map(|e| match &e.kind {
        EntityKind::MText(t) => Some(t),
        _ => None,
    }) else {
        panic!("expected an MTEXT preview")
    };
    assert!(t.insert.xy().dist(after.insert.xy()) < 1e-9 && (t.width - after.width).abs() < 1e-9);
    assert!((t.height - after.height).abs() < 1e-9, "preview height {}, drawn height {}", t.height, after.height);
}

#[test]
fn grip_mirror_shows_and_places_the_moved_annotative_mtext_box() {
    let mut s = Session::new();
    let (h, id, before) = moved_at_fifty(&mut s, "TL");
    s.start_grip_edit(&[(id, 0)]).unwrap();
    for _ in 0..4 {
        s.cmdline("").unwrap();
    }
    assert!(s.prompt_text().contains("MIRROR"), "{}", s.prompt_text());
    let preview = s.preview(cadcraft_geom::Vec2::new(5.0, 100.0));
    let want = before.insert.x - before.width;
    s.cmdline("5,100").unwrap();
    let after = shown(&s, &h, 50.0);
    assert!((after.insert.x - want).abs() < 1e-9, "grip mirror at 1:50: want {want}, got {}", after.insert.x);
    check_preview(&preview, &after);
    s.execute("undo", &json!({})).unwrap();
    assert!((shown(&s, &h, 50.0).insert.x - before.insert.x).abs() < 1e-9);
}

#[test]
fn typed_mirror_previews_the_annotative_mtext_box_at_the_view_scale() {
    let mut s = Session::new();
    let (h, id, before) = moved_at_fifty(&mut s, "TR");
    s.set_selection(vec![id]);
    s.cmdline("MIRROR 10,0").unwrap();
    let cursor = cadcraft_geom::Vec2::new(10.0, 100.0);
    let preview = s.preview(cursor);
    let (_, drag) = s.drag(cursor).unwrap();
    s.cmdline("10,100").unwrap();
    s.cmdline("Y").unwrap();
    let after = shown(&s, &h, 50.0);
    let want = 20.0 - before.insert.x + before.width;
    assert!((after.insert.x - want).abs() < 1e-9, "typed mirror at 1:50: want {want}, got {}", after.insert.x);
    check_preview(&preview, &after);
    check_preview(&drag, &after);
}

#[test]
fn mirrored_dynamic_columns_reflow_at_each_annotation_scale() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let mut args = dynamic_columns();
    args["at"] = json!([0, 0]);
    // The inline height stays fixed while the columns grow, so three columns become one.
    args["text"] = json!(r"\H1;A\PB\PC");
    let h = handle(&s.execute("mtext", &args).unwrap());
    s.execute("objectscale", &json!({ "handles": [h], "add": "1:50" })).unwrap();
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
    let paper = extent_of(s.doc().unwrap(), &shown(&s, &h, 1.0));
    let large = extent_of(s.doc().unwrap(), &shown(&s, &h, 50.0));
    assert!(large.1 - large.0 < (paper.1 - paper.0) * 50.0);
    s.set_selection(vec![cadcraft_doc::Handle::parse_hex(&h).unwrap()]);
    s.cmdline("MIRROR 10,0").unwrap();
    let preview = s.preview(cadcraft_geom::Vec2::new(10.0, 100.0));
    s.cmdline("10,100").unwrap();
    s.cmdline("Y").unwrap();
    for (factor, (lo, hi)) in [(1.0, paper), (50.0, large)] {
        let (left, right) = extent_of(s.doc().unwrap(), &shown(&s, &h, factor));
        assert!((left + hi - 20.0).abs() < 1e-9 && (right + lo - 20.0).abs() < 1e-9, "1:{factor}: {left}..{right}, before {lo}..{hi}");
    }
    check_preview(&preview, &shown(&s, &h, 50.0));
}

#[test]
fn mirror_previews_annotative_text_at_its_moved_position_and_size() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let h = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "A", "height": 0.25 })).unwrap());
    s.execute("objectscale", &json!({ "handles": [h], "add": "1:50" })).unwrap();
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
    s.execute("grip.move", &json!({ "handle": h, "index": 0, "to": [5, 0] })).unwrap();
    let id = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    s.set_selection(vec![id]);
    s.cmdline("MIRROR 10,0").unwrap();
    let cursor = cadcraft_geom::Vec2::new(10.0, 100.0);
    let preview = s.preview(cursor);
    let (_, drag) = s.drag(cursor).unwrap();
    s.cmdline("10,100").unwrap();
    s.cmdline("Y").unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Text(after) = d.anno_shown(d.entity(id).unwrap()) else { panic!("expected TEXT") };
    for view in [preview, drag] {
        assert!(view.iter().any(
            |e| matches!(&e.kind, EntityKind::Text(t) if t.insert.xy().dist(after.insert.xy()) < 1e-9 && (t.height - after.height).abs() < 1e-9)
        ));
    }
}

#[test]
fn grip_mirror_previews_the_scaled_style_height_of_an_imported_text() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true, "height": 2 })).unwrap();
    let h = handle(&s.execute("text", &json!({ "at": [0, 0], "text": "A", "height": 2 })).unwrap());
    let id = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    // The reader's placeholder must resolve to a paper height before multiplication by 50.
    s.doc_mut()
        .unwrap()
        .modify_entity(id, |e| {
            let EntityKind::Text(t) = &mut e.kind else { panic!("expected TEXT") };
            t.height = 1e-9;
        })
        .unwrap();
    s.execute("objectscale", &json!({ "handles": [h], "add": "1:50" })).unwrap();
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
    s.start_grip_edit(&[(id, 0)]).unwrap();
    for _ in 0..4 {
        s.cmdline("").unwrap();
    }
    let preview = s.preview(cadcraft_geom::Vec2::new(0.0, 100.0));
    let height = preview
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Text(t) => Some(t.height),
            _ => None,
        })
        .expect("expected TEXT in grip preview");
    assert!((height - 2.0 * 50.0).abs() < 1e-9, "preview height {height}");
}

#[test]
fn grip_mirror_scales_the_style_height_before_flowing_columns() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true, "height": 1 })).unwrap();
    let h = handle(&s.execute("mtext", &dynamic_columns()).unwrap());
    let id = cadcraft_doc::Handle::parse_hex(&h).unwrap();
    // An imported MTEXT without a height takes its text style's height.
    s.doc_mut()
        .unwrap()
        .modify_entity(id, |e| {
            let EntityKind::MText(t) = &mut e.kind else { panic!("expected MTEXT") };
            t.height = 0.0;
        })
        .unwrap();
    s.execute("objectscale", &json!({ "handles": [h], "add": "1:50" })).unwrap();
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::MText(before) = d.anno_scaled(d.entity(id).unwrap(), 50.0).kind else { panic!("expected MTEXT") };
    let (_, right) = extent_of(d, &before);
    assert!(right - before.insert.x > before.width);
    s.start_grip_edit(&[(id, 0)]).unwrap();
    for _ in 0..4 {
        s.cmdline("").unwrap();
    }
    let preview = s.preview(cadcraft_geom::Vec2::new(10.0, 100.0));
    s.cmdline("10,100").unwrap();
    let after = shown(&s, &h, 50.0);
    assert!((after.insert.x + right - 20.0).abs() < 1e-9, "reflected insert {}, original right {right}", after.insert.x);
    assert!((after.height - 50.0).abs() < 1e-9, "expected the scaled style height");
    check_preview(&preview, &after);
}
