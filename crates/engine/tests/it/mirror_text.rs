//! MIRROR keeps an MTEXT reading forward, as it keeps a TEXT (#1169): the mirrored copy keeps the
//! source's rotation instead of turning upside down, and fills the box its mirror image would.
//! MTEXT has no backwards or upside-down flags, so MIRRTEXT 1 has nothing to mirror it with either.

use std::f64::consts::TAU;

use cadcraft_doc::{Drawing, EntityKind, HAlign, MText, Text};
use cadcraft_engine::Session;
use cadcraft_engine::doc::Handle;
use cadcraft_engine::geom::{Bounds2, Mat3, Vec2, Vec3};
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

/// The TEXT or attribute definition with handle `h`, and the string it draws.
fn single_line(s: &Session, h: &str) -> (Text, String) {
    match &s.doc().unwrap().model.iter().find(|e| e.handle.hex() == h).unwrap().kind {
        EntityKind::Text(t) => (t.clone(), t.value.clone()),
        EntityKind::AttDef(a) => (a.text.clone(), a.tag.clone()),
        k => panic!("not a single line of text: {k:?}"),
    }
}

/// The points of the strokes the text is drawn with, and of the box of its line.
fn drawn(s: &Session, h: &str) -> (Vec<Vec2>, Bounds2) {
    let (t, shown) = single_line(s, h);
    let (shaped, line) = cadcraft_render::place_text_entity(s.doc().unwrap(), &t, &shown);
    (shaped.strokes.into_iter().flatten().collect(), line)
}

/// Each point of `a` lies on a point of `b` mirrored by `m`, and there are as many.
fn same_points(a: &[Vec2], b: &[Vec2], m: &Mat3) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.dist(m.apply(*b)) < 1e-6)
}

fn same_box(a: Bounds2, b: Bounds2, m: &Mat3) -> bool {
    let b = Bounds2::from_points([m.apply(b.min), m.apply(b.max)]);
    a.min.dist(b.min) < 1e-6 && a.max.dist(b.max) < 1e-6
}

/// Whether two texts are placed the same way, to rounding.
fn same_placement(a: &Text, b: &Text) -> bool {
    let near = |a: Vec3, b: Vec3| a.xy().dist(b.xy()) < 1e-6;
    let both_near = match (a.align_pt, b.align_pt) {
        (Some(a), Some(b)) => near(a, b),
        (a, b) => a.is_none() && b.is_none(),
    };
    let turn = (a.rotation - b.rotation).rem_euclid(TAU);
    near(a.insert, b.insert)
        && both_near
        && turn.min(TAU - turn) < 1e-9
        && (a.backwards, a.upside_down, a.halign, a.valign) == (b.backwards, b.upside_down, b.halign, b.valign)
}

const JUSTIFICATIONS: [&str; 15] = ["L", "C", "R", "M", "A", "F", "TL", "TC", "TR", "ML", "MC", "MR", "BL", "BC", "BR"];

/// Change the TEXT with handle `h` in place.
fn edit(s: &mut Session, h: &str, change: impl FnOnce(&mut Text)) {
    let handle = Handle::parse_hex(h).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(handle, |e| match &mut e.kind {
            EntityKind::Text(t) => change(t),
            k => panic!("not a TEXT: {k:?}"),
        })
        .unwrap();
}

/// A new session with MIRRTEXT `mirrtext` and one TEXT justified by `justify` at (10, 30), turned
/// by `rotation` degrees; aligned and fit text run 30 units along that angle.
fn text_session(mirrtext: i32, justify: &str, rotation: f64) -> (Session, String) {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "MIRRTEXT", "value": mirrtext })).unwrap();
    let h = handle(&s.execute("text", &json!({ "at": [10, 30], "text": "Room", "height": 5, "justify": justify, "rotation": rotation })).unwrap());
    if matches!(justify, "A" | "F") {
        let end = Vec2::new(10.0, 30.0) + Vec2::from_angle(rotation.to_radians()) * 30.0;
        edit(&mut s, &h, |t| t.align_pt = Some(Vec3::new(end.x, end.y, 0.0)));
    }
    (s, h)
}

const VERTICAL: ([i32; 2], [i32; 2]) = ([0, 0], [0, 100]);

/// The issue's first case: about a vertical line, the copy of a left-justified TEXT starts its own
/// width further from the line than the mirrored start point, instead of running back over it.
#[test]
fn a_mirrored_left_text_covers_its_mirror_image() {
    let (mut s, source) = text_session(0, "L", 0.0);
    let width = drawn(&s, &source).1.width();
    let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
    let (t, _) = single_line(&s, &copy);
    assert!((t.insert.x + 10.0 + width).abs() < 1e-6 && (t.insert.y - 30.0).abs() < 1e-9, "copy starts at ({}, {})", t.insert.x, t.insert.y);
    assert_eq!((t.halign, t.backwards, t.upside_down), (HAlign::Left, false, false));
}

/// Every justification keeps itself and fills the box its mirror image would, and the same mirror
/// takes it back. So does text that is backwards already, narrowed or widened.
#[test]
fn a_mirrored_text_keeps_its_justification_over_its_mirror_image() {
    let m = Mat3::mirror(Vec2::ZERO, Vec2::new(0.0, 100.0));
    for justify in JUSTIFICATIONS {
        for width_factor in [1.0, 0.5] {
            for backwards in [false, true] {
                // Backwards aligned and fit text keeps the mirrored points.
                if backwards && matches!(justify, "A" | "F") {
                    continue;
                }
                let (mut s, source) = text_session(0, justify, 0.0);
                edit(&mut s, &source, |t| (t.width_factor, t.backwards) = (width_factor, backwards));
                let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
                let (was, t) = (single_line(&s, &source).0, single_line(&s, &copy).0);
                assert_eq!((t.halign, t.valign, t.backwards, t.upside_down), (was.halign, was.valign, was.backwards, false), "{justify}");
                assert!(same_box(drawn(&s, &copy).1, drawn(&s, &source).1, &m), "{justify} {backwards}: {:?}", drawn(&s, &copy).1);
                let back = mirrored(&mut s, &copy, VERTICAL.0, VERTICAL.1);
                assert!(same_placement(&single_line(&s, &back).0, &was), "{justify}: mirrored back to {:?}", single_line(&s, &back).0);
            }
        }
    }
}

/// Along the text or at another angle the points are mirrored and the angle stays, as before.
#[test]
fn a_line_that_does_not_cross_the_text_only_mirrors_its_points() {
    for (p1, p2) in [([0, 0], [100, 0]), ([0, 0], [100, 100])] {
        let (mut s, source) = text_session(0, "L", 0.0);
        let copy = mirrored(&mut s, &source, p1, p2);
        let m = Mat3::mirror(Vec2::new(p1[0].into(), p1[1].into()), Vec2::new(p2[0].into(), p2[1].into()));
        let t = single_line(&s, &copy).0;
        assert!(t.insert.xy().dist(m.apply(Vec2::new(10.0, 30.0))) < 1e-9);
        assert_eq!((t.rotation, t.backwards, t.upside_down), (0.0, false, false));
    }
}

/// With MIRRTEXT 1 the copy draws the mirror image of every stroke of the source, about any line,
/// and the same mirror takes it back.
#[test]
fn mirrtext_1_mirrors_the_text_itself() {
    for (p1, p2) in [VERTICAL, ([0, 0], [100, 0]), ([0, 0], [100, 100]), ([0, 0], [30, 100])] {
        let m = Mat3::mirror(Vec2::new(p1[0].into(), p1[1].into()), Vec2::new(p2[0].into(), p2[1].into()));
        for justify in JUSTIFICATIONS {
            for rotation in [0.0, 30.0] {
                let (mut s, source) = text_session(1, justify, rotation);
                let copy = mirrored(&mut s, &source, p1, p2);
                assert!(same_points(&drawn(&s, &copy).0, &drawn(&s, &source).0, &m), "{justify} at {rotation} about {p2:?}");
                let back = mirrored(&mut s, &copy, p1, p2);
                assert!(same_placement(&single_line(&s, &back).0, &single_line(&s, &source).0), "{justify} at {rotation} about {p2:?}");
            }
        }
    }
}

/// The issue's third case: horizontal text mirrored about a vertical line is backwards, at its own
/// angle (group 71 = 2); about a horizontal line it is upside down instead.
#[test]
fn mirrtext_1_sets_backwards_or_upside_down() {
    for (p2, flags) in [([0, 100], (true, false)), ([100, 0], (false, true))] {
        let (mut s, source) = text_session(1, "L", 0.0);
        let copy = mirrored(&mut s, &source, [0, 0], p2);
        let t = single_line(&s, &copy).0;
        assert_eq!((t.backwards, t.upside_down), flags, "{p2:?}");
        assert!(t.rotation.sin().abs() < 1e-9 && t.rotation.cos() > 0.0, "{p2:?}: {}", t.rotation);
    }
}

/// An attribute definition on its own follows the same two rules, measured by the tag it draws.
#[test]
fn a_mirrored_attribute_definition_follows_mirrtext() {
    let m = Mat3::mirror(Vec2::ZERO, Vec2::new(0.0, 100.0));
    for mirrtext in [0, 1] {
        let mut s = Session::new();
        s.execute("setvar", &json!({ "name": "MIRRTEXT", "value": mirrtext })).unwrap();
        s.execute("attdef", &json!({ "tag": "A_LONG_TAG", "default": "1", "at": [10, 30], "height": 5 })).unwrap();
        let source = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
        let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
        assert!(same_box(drawn(&s, &copy).1, drawn(&s, &source).1, &m), "MIRRTEXT {mirrtext}: {:?}", drawn(&s, &copy).1);
        assert_eq!(single_line(&s, &copy).0.backwards, mirrtext == 1);
    }
}

/// MIRRTEXT 1 is about mirroring only: MOVE and ROTATE leave the flags alone.
#[test]
fn mirrtext_1_leaves_other_transforms_alone() {
    let (mut s, source) = text_session(1, "L", 0.0);
    s.execute("move", &json!({ "handles": [source], "from": [0, 0], "to": [5, 5] })).unwrap();
    s.execute("rotate", &json!({ "handles": [source], "base": [0, 0], "angle": 90 })).unwrap();
    let t = single_line(&s, &source).0;
    assert_eq!((t.backwards, t.upside_down), (false, false));
}

/// Grip MIRROR places a text as the command does, under both values of MIRRTEXT.
#[test]
fn grip_mirror_places_text_as_mirror_does() {
    for (mirrtext, justify) in [(0, "L"), (0, "BR"), (1, "L"), (1, "F")] {
        let (mut s, source) = text_session(mirrtext, justify, 0.0);
        let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
        let want = single_line(&s, &copy).0;
        s.execute("grip.mirror", &json!({ "handles": [source], "base": [0, 0], "to": [0, 100] })).unwrap();
        assert!(same_placement(&single_line(&s, &source).0, &want), "MIRRTEXT {mirrtext} {justify}: {:?}", single_line(&s, &source).0);
    }
}

/// The mirrored flags are saved: a DXF written and read again draws the same strokes.
#[test]
fn a_mirrored_text_is_saved_as_it_is_drawn() {
    let (mut s, source) = text_session(1, "L", 0.0);
    let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
    let want = drawn(&s, &copy).0;
    let d = cadcraft_io::read(&cadcraft_io::write(s.doc().unwrap(), "m.dxf").unwrap(), "m.dxf").unwrap();
    let t = d.model.iter().find_map(|e| match &e.kind {
        EntityKind::Text(t) if t.backwards => Some(t.clone()),
        _ => None,
    });
    let t = t.expect("the copy is read back as backwards text");
    let strokes: Vec<Vec2> = cadcraft_render::place_text_entity(&d, &t, &t.value).0.strokes.into_iter().flatten().collect();
    assert!(same_points(&strokes, &want, &Mat3::IDENTITY));
}

/// A line that is across the text only to within rounding takes the text back exactly too.
#[test]
fn a_line_slightly_off_across_still_takes_the_text_back() {
    for justify in ["L", "R", "TL"] {
        let (mut s, source) = text_session(0, justify, 0.0);
        edit(&mut s, &source, |t| t.height = 500.0);
        let copy = mirrored(&mut s, &source, [0, 0], [2, 100_000]);
        let back = mirrored(&mut s, &copy, [0, 0], [2, 100_000]);
        assert!(same_placement(&single_line(&s, &back).0, &single_line(&s, &source).0), "{justify}: {:?}", single_line(&s, &back).0);
    }
}

/// Turned text with a line across it: vertical text about a horizontal line.
#[test]
fn a_mirrored_vertical_line_of_text_covers_its_mirror_image() {
    let m = Mat3::mirror(Vec2::ZERO, Vec2::new(100.0, 0.0));
    for justify in ["L", "R", "TL", "BR"] {
        let (mut s, source) = text_session(0, justify, 90.0);
        let copy = mirrored(&mut s, &source, [0, 0], [100, 0]);
        assert!(same_box(drawn(&s, &copy).1, drawn(&s, &source).1, &m), "{justify}: {:?}", drawn(&s, &copy).1);
    }
}

/// Aligned and fit text read from their first point to their second, so about a slanted line too
/// the points are swapped when the mirrored ones run more than 90 degrees from the source's direction.
#[test]
fn mirrored_fit_text_reads_forward_about_a_slanted_line() {
    for justify in ["A", "F"] {
        let (mut s, source) = text_session(0, justify, 0.0);
        let copy = mirrored(&mut s, &source, [0, 0], [10, 100]);
        let t = single_line(&s, &copy).0;
        assert!(t.align_pt.unwrap().x > t.insert.x, "{justify}: reads from {:?} to {:?}", t.insert, t.align_pt);
        let back = mirrored(&mut s, &copy, [0, 0], [10, 100]);
        assert!(same_placement(&single_line(&s, &back).0, &single_line(&s, &source).0), "{justify}");
    }
}

/// A file may store a justified text's start point (group 10) apart from its alignment point
/// (group 11): the copy's keeps the same offset.
#[test]
fn a_mirrored_text_keeps_the_offset_of_its_start_point() {
    for justify in ["C", "R", "TL"] {
        let (mut s, source) = text_session(0, justify, 0.0);
        edit(&mut s, &source, |t| t.insert = t.align_pt.unwrap() - Vec3::new(30.0, 1.0, 0.0));
        let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
        let t = single_line(&s, &copy).0;
        let offset = t.align_pt.unwrap() - t.insert;
        assert!(offset.xy().dist(Vec2::new(30.0, 1.0)) < 1e-9, "{justify}: {offset:?}");
    }
}

/// SHX text is justified by its ink, so left and right text of the same line cover their mirror
/// image alike, whatever space the font keeps around the ink.
#[test]
fn mirrored_shx_text_covers_the_mirror_image_of_its_ink() {
    let source_font = "*0,4,cadcraft bearing test\n21,7,0,0\n*49,16,c49\n2,8,(6,0),1,8,(0,21),8,(5,0),2,8,(9,-21),0\n\
                       *55,16,c55\n2,8,(3,21),1,8,(14,0),8,(-10,-21),2,8,(13,0),0\n";
    cadcraft_fonts::shx::register("mirrorshx", &cadcraft_fonts::shx::compile(source_font).unwrap()).unwrap();
    let m = Mat3::mirror(Vec2::ZERO, Vec2::new(0.0, 100.0));
    for justify in ["L", "C", "R"] {
        let (mut s, source) = text_session(0, justify, 0.0);
        let mut style = s.doc().unwrap().text_style("Standard").cloned().unwrap();
        style.name = "Shx".into();
        style.font = "mirrorshx".into();
        s.doc_mut().unwrap().text_styles.push(style);
        edit(&mut s, &source, |t| (t.style, t.value) = ("Shx".into(), "71".into()));
        let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
        let ink = |h: &str| Bounds2::from_points(drawn(&s, h).0);
        assert!(same_box(ink(&copy), ink(&source), &m), "{justify}: {:?} from {:?}", ink(&copy), ink(&source));
    }
}

/// Aligned and fit text made by the TEXT command has both its points at the one place. It is drawn
/// from its insertion point at its own size, so it is placed as text of one point: the copy fills
/// the box of its mirror image, and the two points move together instead of making a fitted span.
#[test]
fn aligned_and_fit_text_without_a_second_point_is_placed_by_its_insertion_point() {
    let m = Mat3::mirror(Vec2::ZERO, Vec2::new(0.0, 100.0));
    for justify in ["A", "F"] {
        let mut s = Session::new();
        let source = handle(&s.execute("text", &json!({ "at": [10, 30], "text": "Room", "height": 5, "justify": justify })).unwrap());
        let was = single_line(&s, &source).0;
        assert!(was.align_pt.is_none_or(|p| p.xy().dist(was.insert.xy()) < 1e-12), "{justify}: {:?}", was.align_pt);
        let copy = mirrored(&mut s, &source, VERTICAL.0, VERTICAL.1);
        let t = single_line(&s, &copy).0;
        assert_eq!((t.halign, t.backwards, t.upside_down), (was.halign, false, false), "{justify}");
        assert!(t.align_pt.is_none_or(|p| p.xy().dist(t.insert.xy()) < 1e-12), "{justify}: {:?} and {:?}", t.insert, t.align_pt);
        assert!(same_box(drawn(&s, &copy).1, drawn(&s, &source).1, &m), "{justify}: {:?}", drawn(&s, &copy).1);
        let back = mirrored(&mut s, &copy, VERTICAL.0, VERTICAL.1);
        assert!(same_placement(&single_line(&s, &back).0, &was), "{justify}: mirrored back to {:?}", single_line(&s, &back).0);
    }
}

/// A vertical SHX line does not run along its angle: text of one point only has its points
/// mirrored, whatever the offset a file keeps between its insertion and alignment points.
#[test]
fn mirrored_vertical_shx_text_keeps_its_mirrored_points() {
    let font = "*0,4,cadcraft vertical mirror test\n6,2,2,0\n*67,12,UCC\n2,14,8,(0,-8),1,064,2,14,8,(0,-6),040,0\n";
    cadcraft_fonts::shx::register("cadcraft-mirror-vertical.shx", &cadcraft_fonts::shx::compile(font).unwrap()).unwrap();
    let (mut s, source) = text_session(0, "C", 0.0);
    let style = cadcraft_doc::TextStyle { name: "Down".into(), font: "cadcraft-mirror-vertical.shx".into(), vertical: true, ..Default::default() };
    s.doc_mut().unwrap().text_styles.push(style);
    edit(&mut s, &source, |t| {
        t.style = "Down".into();
        t.value = "CC".into();
        t.insert = Vec3::new(6.0, 30.0, 0.0);
        t.align_pt = Some(Vec3::new(10.0, 30.0, 0.0));
    });
    for to in [VERTICAL.1, [100, 0]] {
        let copy = mirrored(&mut s, &source, VERTICAL.0, to);
        let m = Mat3::mirror(Vec2::ZERO, Vec2::new(f64::from(to[0]), f64::from(to[1])));
        let (was, t) = (single_line(&s, &source).0, single_line(&s, &copy).0);
        assert!(t.insert.xy().dist(m.apply(was.insert.xy())) < 1e-9, "{to:?}: insertion {:?}", t.insert);
        assert!(t.align_pt.unwrap().xy().dist(m.apply(was.align_pt.unwrap().xy())) < 1e-9, "{to:?}: alignment {:?}", t.align_pt);
    }
}

/// Annotative text at 1:1 and 1:50 with 1:50 current, whose grip moved it 3 units right at 1:50
/// only: shared position (10, 0), shown at (13, 0) there.
fn moved_at_one_scale() -> (Session, Handle) {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "MIRRTEXT", "value": 0 })).unwrap();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let h = Handle::parse_hex(&handle(&s.execute("text", &json!({ "at": [10, 0], "text": "NOTE", "height": 0.25 })).unwrap())).unwrap();
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:50" })).unwrap();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [13, 0] })).unwrap();
    (s, h)
}

/// Where the text `h` is shown at the current annotation scale.
fn shown_insert(s: &Session, h: Handle) -> Vec2 {
    let d = s.doc().unwrap();
    match d.anno_shown(d.entity(h).unwrap()) {
        EntityKind::Text(t) => t.insert.xy(),
        k => panic!("not a TEXT: {k:?}"),
    }
}

/// An offset that places text at one scale is reflected with its shared position, by MIRROR, grip
/// MIRROR and their previews alike: the copy shows where the mirror image of the shown text is.
#[test]
fn a_text_moved_at_one_scale_is_mirrored_where_it_shows() {
    let want = Vec2::new(-13.0, 0.0);
    for mirrtext in [0, 1] {
        let near = |p: Vec2, what: &str| assert!(p.dist(want) < 1e-9, "MIRRTEXT {mirrtext}, {what}: {p:?}");
        let (mut s, h) = moved_at_one_scale();
        s.execute("setvar", &json!({ "name": "MIRRTEXT", "value": mirrtext })).unwrap();
        let copy = Handle::parse_hex(&mirrored(&mut s, &h.hex(), VERTICAL.0, VERTICAL.1)).unwrap();
        near(shown_insert(&s, copy), "MIRROR");
        s.execute("grip.mirror", &json!({ "handles": [h.hex()], "base": [0, 0], "to": [0, 100] })).unwrap();
        near(shown_insert(&s, h), "grip MIRROR");

        // The previews, drawn as plain text where the object shows: MIRROR's, then a hot grip's.
        let (mut s, h) = moved_at_one_scale();
        s.execute("setvar", &json!({ "name": "MIRRTEXT", "value": mirrtext })).unwrap();
        let previewed = |s: &Session, cursor: Vec2| {
            s.preview(cursor).into_iter().find_map(|e| match e.kind {
                EntityKind::Text(t) => Some(t),
                _ => None,
            })
        };
        s.set_selection(vec![h]);
        s.cmdline("MIRROR").unwrap();
        s.cmdline("0,0").unwrap();
        let t = previewed(&s, Vec2::new(0.0, 100.0)).expect("the MIRROR preview shows the TEXT");
        near(t.insert.xy(), "MIRROR preview");
        assert!(t.height > 1.0, "MIRROR preview, at the shown size: {}", t.height);
        s.cmdline("*Cancel*").unwrap();

        // The hot grip is at (13, 0) where the text shows: the line through it keeps it there.
        s.start_grip_edit(&[(h, 0)]).unwrap();
        for _ in 0..4 {
            s.cmdline("").unwrap();
        }
        assert!(s.prompt_text().contains("MIRROR"), "{}", s.prompt_text());
        let t = previewed(&s, Vec2::new(13.0, 100.0)).expect("the grip preview shows the TEXT");
        assert!(t.insert.xy().dist(Vec2::new(13.0, 0.0)) < 1e-9, "MIRRTEXT {mirrtext}, grip preview: {:?}", t.insert);
        s.cmdline("13,100").unwrap();
        assert!(shown_insert(&s, h).dist(Vec2::new(13.0, 0.0)) < 1e-9, "MIRRTEXT {mirrtext}, hot grip: {:?}", shown_insert(&s, h));
    }
}

/// An annotative TEXT stored without a height (a DXF reader keeps 1e-9) shows at its style's height
/// scaled by the annotation scale, and so do the previews of MIRROR and of a hot grip's MIRROR: the
/// stored height is resolved before it is scaled, which would leave it invisibly small.
#[test]
fn a_text_stored_without_a_height_previews_at_the_size_it_shows() {
    for mirrtext in [0, 1] {
        let (mut s, h) = moved_at_one_scale();
        s.execute("setvar", &json!({ "name": "MIRRTEXT", "value": mirrtext })).unwrap();
        edit(&mut s, &h.hex(), |t| t.height = 1e-9);
        let shown = match s.doc().unwrap().anno_shown(s.doc().unwrap().entity(h).unwrap()) {
            EntityKind::Text(_) => s.doc().unwrap().text_height(&single_line(&s, &h.hex()).0) * 50.0,
            k => panic!("not a TEXT: {k:?}"),
        };
        assert!(shown > 1.0, "the text shows at {shown}");
        let previewed = |s: &Session, cursor: Vec2| {
            s.preview(cursor).into_iter().find_map(|e| match e.kind {
                EntityKind::Text(t) => Some(t),
                _ => None,
            })
        };
        s.set_selection(vec![h]);
        s.cmdline("MIRROR").unwrap();
        s.cmdline("0,0").unwrap();
        let t = previewed(&s, Vec2::new(0.0, 100.0)).expect("the MIRROR preview shows the TEXT");
        assert!((t.height - shown).abs() < 1e-9, "MIRRTEXT {mirrtext}, MIRROR preview: {} for {shown}", t.height);
        s.cmdline("*Cancel*").unwrap();

        s.start_grip_edit(&[(h, 0)]).unwrap();
        for _ in 0..4 {
            s.cmdline("").unwrap();
        }
        assert!(s.prompt_text().contains("MIRROR"), "{}", s.prompt_text());
        let t = previewed(&s, Vec2::new(13.0, 100.0)).expect("the grip preview shows the TEXT");
        assert!((t.height - shown).abs() < 1e-9, "MIRRTEXT {mirrtext}, grip preview: {} for {shown}", t.height);
    }
}
