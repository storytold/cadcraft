//! Picking (and the hover highlight, which picks the same way) finds dimensions and multileaders
//! anywhere on their words, as plain text is found anywhere inside its box.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Space};
use cadcraft_engine::geom::{Bounds2, Vec2};
use cadcraft_engine::render;
use cadcraft_engine::select::{pick, select_fence, select_polygon, select_window};
use serde_json::json;

/// The last entity of `kind` and the box (centre, half size along the text, angle) of its words.
fn text_of(s: &Session, kind: &str) -> (Handle, Vec2, Vec2, f64) {
    let d = s.doc().unwrap();
    let e = d.model.iter().filter(|e| format!("{:?}", e.kind).starts_with(kind)).last().unwrap();
    let (pts, angle): (Vec<Vec2>, f64) = match &e.kind {
        EntityKind::Dimension(dm) => {
            let g = render::dimension_in(d, dm);
            (g.text.iter().flatten().chain(g.text_glyphs.iter().flatten().flatten()).copied().collect(), g.text_angle)
        }
        EntityKind::MLeader(m) => {
            let t = m.text.as_ref().unwrap();
            (render::layout_mtext_entity(d, t).strokes.into_iter().flatten().collect(), t.rotation)
        }
        _ => unreachable!(),
    };
    let b = Bounds2::from_points(pts.iter().map(|q| q.rotate(-angle)));
    (e.handle, b.center().rotate(angle), Vec2::new(b.width() / 2.0, b.height() / 2.0), angle)
}

/// A point `(u, v)` half-sizes from the text box's centre, along and across the text.
fn at(c: Vec2, half: Vec2, angle: f64, u: f64, v: f64) -> Vec2 {
    c + Vec2::new(half.x * u, half.y * v).rotate(angle)
}

#[test]
fn dimension_and_multileader_text_is_picked_anywhere_on_its_words() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30], "text": "TWO WORDS HERE"})).unwrap();
    let (h, c, half, angle) = text_of(&s, "Dimension");
    let tiny = half.y * 0.01;
    let d = s.doc().unwrap();
    // Between letters, at the ends and the corners of the words: all the dimension.
    for (u, v) in [(0.0, 0.0), (0.33, 0.1), (-0.9, -0.8), (0.9, 0.8), (0.5, -0.5)] {
        assert_eq!(pick(d, &Space::Model, at(c, half, angle, u, v), tiny), Some(h), "({u}, {v})");
    }
    assert_eq!(pick(d, &Space::Model, at(c, half, angle, 0.0, 6.0), tiny), None, "well above the words: nothing");

    s.execute("mleader", &json!({"points": [[200, 0], [220, 20]], "text": "LEADER NOTE"})).unwrap();
    let (h, c, half, angle) = text_of(&s, "MLeader");
    let d = s.doc().unwrap();
    for (u, v) in [(0.0, 0.0), (0.4, 0.2), (-0.8, -0.6)] {
        assert_eq!(pick(d, &Space::Model, at(c, half, angle, u, v), half.y * 0.01), Some(h), "leader text ({u}, {v})");
    }
}

#[test]
fn slanted_dimension_text_is_picked_inside_its_turned_box_only() {
    let mut s = Session::new();
    // Text along the dimension line (not kept horizontal), as in most surveying styles.
    for name in ["DIMTIH", "DIMTOH"] {
        s.execute("setvar", &json!({"name": name, "value": 0})).unwrap();
    }
    s.execute("dimaligned", &json!({"p1": [0, 0], "p2": [100, 100], "at": [40, 60], "text": "SLANTED LABEL"})).unwrap();
    let (h, c, half, angle) = text_of(&s, "Dimension");
    assert!((angle - std::f64::consts::FRAC_PI_4).abs() < 1e-6, "aligned with the 45° line: {angle}");
    let d = s.doc().unwrap();
    let tiny = half.y * 0.01;
    assert_eq!(pick(d, &Space::Model, at(c, half, angle, 0.6, 0.0), tiny), Some(h));
    // Inside the axis-aligned box around the turned words, but off them (and off the lines).
    let off = at(c, half, angle, 0.3, 4.0);
    let aabb = Bounds2::from_points([
        at(c, half, angle, -1.0, -1.0),
        at(c, half, angle, 1.0, -1.0),
        at(c, half, angle, 1.0, 1.0),
        at(c, half, angle, -1.0, 1.0),
    ]);
    assert!(aabb.contains(off), "the probe sits in the loose box");
    assert_ne!(pick(d, &Space::Model, off, tiny), Some(h), "but not on the words");
}

#[test]
fn a_dimension_drawn_from_its_block_is_picked_on_the_block_text() {
    // As AutoCAD saves dimensions: the geometry in an anonymous block, here with the text moved
    // well away from where the dimension's own geometry would set it.
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30]})).unwrap();
    s.execute("mtext", &json!({"at": [400, 400], "text": "MOVED TEXT", "height": 5})).unwrap();
    let d = s.doc_mut().unwrap();
    let text = d.model.iter().find(|e| matches!(e.kind, EntityKind::MText(_))).unwrap().as_ref().clone();
    let dim = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    d.model.remove(text.handle);
    let mut entities = cadcraft_engine::doc::EntityStore::new();
    entities.push(text);
    let block = cadcraft_engine::doc::Block {
        xref_overlay: false,
        xref_status: Default::default(),
        name: "*D1".into(),
        annotative: false,
        base: Default::default(),
        entities,
        description: String::new(),
        anonymous: true,
        xref_path: None,
        explodable: true,
        units: 0,
        scale_uniformly: false,
        array: None,
        xref_stamp: None,
    };
    d.blocks.insert("*D1".into(), std::sync::Arc::new(block));
    d.model.modify(dim, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some("*D1".into());
        }
    });
    let d = s.doc().unwrap();
    let m = render::layout_mtext_entity(
        d,
        match &d.block("*D1").unwrap().entities.iter().next().unwrap().kind {
            EntityKind::MText(t) => t,
            _ => unreachable!(),
        },
    );
    let mid = m.bounds.center();
    assert_eq!(pick(d, &Space::Model, mid, 0.01), Some(dim), "on the block's text");
    assert_eq!(pick(d, &Space::Model, Vec2::new(50.0, 33.0), 0.01), None, "not where the dimension would have set it");
}

/// Clicking in the empty wrap width of an MText does not select it.
#[test]
fn mtext_empty_wrap_width_is_not_picked() {
    let mut s = Session::new();
    // A short MText with a wide defined wrap width
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "HI",
            "height": 5.0,
            "width": 100.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // Inside the actual letters "HI" (near origin): should be picked
    assert_eq!(pick(d, &Space::Model, Vec2::new(2.0, -2.5), 0.5), Some(mtext_h), "clicking on actual letters should pick");

    // In the empty space of the defined wrap box (e.g. at x=50.0): should NOT be picked
    assert_eq!(pick(d, &Space::Model, Vec2::new(50.0, -2.5), 0.5), None, "clicking in empty space of wrap width must not pick");
}

/// An MText's unused wrap width does not mask underlying geometry from being picked.
#[test]
fn mtext_empty_wrap_does_not_mask_other_entities() {
    let mut s = Session::new();
    // A line drawn at x=50 first
    s.execute(
        "line",
        &json!({
            "points": [[50.0, -10.0], [50.0, 10.0]]
        }),
    )
    .unwrap();
    let line_h = s.doc().unwrap().model.last().unwrap().handle;

    // An MText added after (topmost), with text 'HI' near x=0, but wide width=100 extending past x=50
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "HI",
            "height": 5.0,
            "width": 100.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();

    // Clicking on the line at (50.0, 0.0) should pick the line, NOT the MText phantom box!
    assert_eq!(pick(d, &Space::Model, Vec2::new(50.0, 0.0), 0.5), Some(line_h), "should pick the line, not the MText phantom box");
}

/// A rotated MText is picked on its rotated glyphs and not in its rotated unused wrap width.
#[test]
fn mtext_rotated_empty_wrap_does_not_pick() {
    let mut s = Session::new();
    // MText rotated 90 degrees CCW, text 'HI' near origin, wide wrap width=100 extending along +Y
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "HI",
            "height": 5.0,
            "width": 100.0,
            "rotation": 90.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // Inside the rotated letters "HI" (local x in [0, 6.33], y in [-5, 0] rotated 90 deg -> world x in [0, 5], y in [0, 6.33])
    assert_eq!(pick(d, &Space::Model, Vec2::new(2.5, 3.0), 0.5), Some(mtext_h), "clicking on rotated letters should pick");

    // In the empty space of the rotated wrap width (e.g. at world y=50.0, x=2.5): should NOT be picked
    assert_eq!(pick(d, &Space::Model, Vec2::new(2.5, 50.0), 0.5), None, "clicking in empty space of rotated wrap width must not pick");
}

/// Multiline MText uses per-line hit bounds so the ragged-right gap beside shorter lines is not picked.
#[test]
fn mtext_multiline_empty_wrap_does_not_pick() {
    let mut s = Session::new();
    // Multi-line MText with \P and unequal line lengths: line 1 extends past x=80,
    // line 2 is short, and wrap width is 200 extending far to the right.
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "DÒNG THỨ NHẤT RẤT DÀI CON ĐƯỜNG\\PDòng 2 ngắn",
            "height": 5.0,
            "width": 200.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // Inside the actual text on line 1 (including at x=80.0): should be picked
    assert_eq!(pick(d, &Space::Model, Vec2::new(5.0, -2.5), 0.5), Some(mtext_h), "clicking on line 1 start should pick");
    assert_eq!(pick(d, &Space::Model, Vec2::new(80.0, -2.5), 0.5), Some(mtext_h), "x=80 is within longer line 1's horizontal extent");

    // Inside the actual text on shorter line 2: should be picked
    assert_eq!(pick(d, &Space::Model, Vec2::new(10.0, -10.5), 0.5), Some(mtext_h), "clicking on line 2 glyphs should pick");

    // Beside shorter line 2, but within longer line 1's horizontal extent (x=80.0): must NOT be picked
    assert_eq!(pick(d, &Space::Model, Vec2::new(80.0, -10.5), 0.5), None, "clicking in ragged-right gap beside shorter line 2 must not pick");

    // In the empty wrap width beyond both lines: must NOT be picked
    assert_eq!(pick(d, &Space::Model, Vec2::new(150.0, -2.5), 0.5), None, "clicking in empty wrap width beyond both lines must not pick");
}

/// Clicking directly on MText glyphs selects the MText entity.
#[test]
fn mtext_glyph_hit_picks_successfully() {
    let mut s = Session::new();
    s.execute(
        "mtext",
        &json!({
            "at": [10.0, 20.0],
            "text": "HELLO",
            "height": 4.0,
            "width": 50.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // Clicking directly within the bounds of "HELLO" (at x=15.0, y=18.0)
    assert_eq!(pick(d, &Space::Model, Vec2::new(15.0, 18.0), 0.5), Some(mtext_h), "direct hit on MText glyphs should pick");
}

/// An MText with empty contents does not panic and is picked inside its blank frame (#2810) only.
#[test]
fn mtext_empty_content_does_not_panic_and_picks_inside_frame() {
    let mut s = Session::new();
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "",
            "height": 5.0,
            "width": 100.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // Clicking inside the blank MText's width x height frame (x in 0..100, y in -5..0) picks it;
    // clicking outside returns None.
    assert_eq!(pick(d, &Space::Model, Vec2::new(0.0, 0.0), 0.5), Some(mtext_h));
    assert_eq!(pick(d, &Space::Model, Vec2::new(50.0, -2.5), 0.5), Some(mtext_h));
    assert_eq!(pick(d, &Space::Model, Vec2::new(50.0, 5.0), 0.5), None);
    assert_eq!(pick(d, &Space::Model, Vec2::new(120.0, -2.5), 0.5), None);
}

/// Two-column MText keeps each column's lines in separate hit boxes so clicking the gutter does not pick it.
#[test]
fn mtext_multicolumn_gutter_does_not_pick() {
    let mut s = Session::new();
    // Two static columns of width 40 with a 20-unit gutter (column 1 at x in [0, 40],
    // gutter at x in (40, 60), column 2 at x in [60, 100]). Height 6 fits one line per column,
    // so both lines sit at the same vertical band y in [-5, 0].
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "COLUMN ONE\\PCOLUMN TWO",
            "height": 5.0,
            "width": 40.0,
            "attach": 1,
            "columns": {
                "type": "static",
                "count": 2,
                "gutter": 20.0,
                "height": 6.0,
            },
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // Clicking on column 1 text (x=10, y=-2.5) and column 2 text (x=70, y=-2.5) should pick the MText
    assert_eq!(pick(d, &Space::Model, Vec2::new(10.0, -2.5), 0.5), Some(mtext_h), "column 1 text should pick");
    assert_eq!(pick(d, &Space::Model, Vec2::new(70.0, -2.5), 0.5), Some(mtext_h), "column 2 text should pick");

    // Clicking in the empty gutter between the two columns at the same y=-2.5 must NOT pick the MText
    assert_eq!(pick(d, &Space::Model, Vec2::new(50.0, -2.5), 0.5), None, "gutter between columns must not pick MText");
}

/// Normal window and window-polygon selection use tight MText line bounds rather than the unused wrap width.
#[test]
fn mtext_normal_window_uses_tight_line_bounds() {
    let mut s = Session::new();
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "HI",
            "height": 5.0,
            "width": 100.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // A normal window tightly enclosing "HI" (without spanning the 100-unit wrap width) selects the MText.
    let tight_win = Bounds2::new(Vec2::new(-2.0, -10.0), Vec2::new(15.0, 5.0));
    assert_eq!(select_window(d, &Space::Model, tight_win, false), vec![mtext_h], "normal window around glyphs should select MText");

    // A window polygon around the glyphs also selects the MText.
    let poly = [Vec2::new(-2.0, -10.0), Vec2::new(15.0, -10.0), Vec2::new(15.0, 5.0), Vec2::new(-2.0, 5.0)];
    assert_eq!(select_polygon(d, &Space::Model, &poly, false), vec![mtext_h], "window polygon around glyphs should select MText");

    // A window in the unused wrap area does not select the MText.
    let empty_win = Bounds2::new(Vec2::new(30.0, -10.0), Vec2::new(90.0, 5.0));
    assert!(select_window(d, &Space::Model, empty_win, false).is_empty(), "normal window in empty wrap space must not select");
    assert!(select_window(d, &Space::Model, empty_win, true).is_empty(), "crossing window in empty wrap space must not select");
}

/// Word-wrapped MText requires a normal window to enclose all wrapped lines and allows picking/crossing on lower lines.
#[test]
fn mtext_wrapped_lines_window_and_pick() {
    let mut s = Session::new();
    // Text without \P that wraps onto two lines because width=50 fits only one phrase per line at height=5.
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "FIRST LINE SECOND LINE",
            "height": 5.0,
            "width": 50.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // A normal window enclosing only the first line (y in [-7, 2]) must NOT select the 2-line MText.
    let first_line_only = Bounds2::new(Vec2::new(-5.0, -7.0), Vec2::new(60.0, 2.0));
    assert!(select_window(d, &Space::Model, first_line_only, false).is_empty(), "normal window covering only line 1 must not select");

    // A normal window enclosing both wrapped lines (y in [-25, 2]) selects the MText.
    let both_lines = Bounds2::new(Vec2::new(-5.0, -25.0), Vec2::new(60.0, 2.0));
    assert_eq!(select_window(d, &Space::Model, both_lines, false), vec![mtext_h], "normal window covering all wrapped lines should select");

    // Picking and crossing-window selection on the second wrapped line (around y=-11) select the MText.
    assert_eq!(pick(d, &Space::Model, Vec2::new(5.0, -11.0), 0.5), Some(mtext_h), "picking second wrapped line should select");
    let second_line_cross = Bounds2::new(Vec2::new(2.0, -15.0), Vec2::new(10.0, -9.0));
    assert_eq!(select_window(d, &Space::Model, second_line_cross, true), vec![mtext_h], "crossing window on second wrapped line should select");
}

/// Word-wrapped MText in a large scene (> 256 entities) where the spatial index is active
/// correctly indexes lower wrapped lines for picking and crossing/window selection.
#[test]
fn mtext_wrapped_lines_in_large_scene_spatial_index() {
    let mut s = Session::new();
    // Create enough entities to activate the spatial index (MIN_INDEXED = 256).
    for i in 0..260 {
        s.execute("point", &json!({"at": [i * 10, 500]})).unwrap();
    }
    s.execute(
        "mtext",
        &json!({
            "at": [0, 0],
            "text": "FIRST LINE SECOND LINE",
            "height": 5.0,
            "width": 50.0,
            "attach": 1,
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let mtext_h = d.model.last().unwrap().handle;

    // Verify spatial index is indeed populated and active.
    assert!(cadcraft_engine::spatial::index(d, &Space::Model).is_some());

    // Normal window enclosing only line 1 must not select the 2-line MText.
    let first_line_only = Bounds2::new(Vec2::new(-5.0, -7.0), Vec2::new(60.0, 2.0));
    assert!(select_window(d, &Space::Model, first_line_only, false).is_empty());

    // Normal window enclosing both lines selects the MText.
    let both_lines = Bounds2::new(Vec2::new(-5.0, -25.0), Vec2::new(60.0, 2.0));
    assert_eq!(select_window(d, &Space::Model, both_lines, false), vec![mtext_h]);

    // Picking and crossing-window on the second wrapped line (y = -11) select via spatial index.
    assert_eq!(pick(d, &Space::Model, Vec2::new(5.0, -11.0), 0.5), Some(mtext_h));
    let second_line_cross = Bounds2::new(Vec2::new(2.0, -15.0), Vec2::new(10.0, -9.0));
    assert_eq!(select_window(d, &Space::Model, second_line_cross, true), vec![mtext_h]);
}

/// Annotative MText hidden at an unsupported annotation scale cannot be selected by pick or window.
#[test]
fn mtext_hidden_at_annotation_scale_is_not_selectable() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "AnnoStyle", "annotative": true, "current": true })).unwrap();
    s.execute("mtext", &json!({ "at": [10.0, 10.0], "text": "ANNO TEXT", "height": 2.5 })).unwrap();
    let d = s.doc().unwrap();
    let h = d.model.last().unwrap().handle;

    // At 1:1, it is visible and selectable by pick and window.
    let full_window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(30.0, 20.0));
    assert_eq!(pick(d, &Space::Model, Vec2::new(12.0, 9.0), 1.0), Some(h));
    assert_eq!(select_window(d, &Space::Model, full_window, false), vec![h]);

    // Change scale to 1:20 and turn ANNOALLVISIBLE off (0).
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:20" })).unwrap();
    s.execute("setvar", &json!({ "name": "ANNOALLVISIBLE", "value": 0 })).unwrap();
    let d = s.doc().unwrap();

    // Hidden MText cannot be picked or window selected.
    assert_eq!(pick(d, &Space::Model, Vec2::new(12.0, 9.0), 1.0), None);
    assert!(select_window(d, &Space::Model, full_window, false).is_empty());
}

/// MText with an empty first line still allows snapping to its INS insertion point.
#[test]
fn mtext_empty_first_line_insertion_is_snappable() {
    use cadcraft_engine::pointmod::snap_candidates;
    use cadcraft_engine::snap::mode;

    let mut s = Session::new();
    for i in 0..260 {
        s.execute("point", &json!({ "at": [i * 10, 500] })).unwrap();
    }
    // MText with empty first line at insert (100, 100)
    s.execute("mtext", &json!({ "at": [100.0, 100.0], "text": "\\PSecond Line", "height": 5.0, "attach": 1 })).unwrap();
    let d = s.doc().unwrap();
    let space = Space::Model;

    // Snapping near insertion point (100, 100) must find INS snap candidate
    let cands = snap_candidates(d, &space, Vec2::new(100.0, 100.0), 1.0, mode::INS, None, false);
    assert!(
        cands.iter().any(|hit| hit.mode == mode::INS && (hit.point - Vec2::new(100.0, 100.0)).len() < 1e-4),
        "INS snap should be found: {cands:?}"
    );

    // But clicking at the empty first line insertion point (100, 100) must not select the MText
    assert_eq!(pick(d, &space, Vec2::new(100.0, 100.0), 0.5), None, "empty first line should not be picked");

    let mtext_h = d.model.last().unwrap().handle;
    let win_text = Bounds2::new(Vec2::new(95.0, 80.0), Vec2::new(160.0, 95.0));
    assert_eq!(select_window(d, &space, win_text, false), vec![mtext_h]);
    let win_insert = Bounds2::new(Vec2::new(95.0, 98.0), Vec2::new(105.0, 105.0));
    assert!(select_window(d, &space, win_insert, false).is_empty());
}

/// Modifying text style properties (e.g. widthFactor) invalidates the spatial index cache.
#[test]
fn mtext_bounds_invalidate_when_style_font_changes() {
    let mut s = Session::new();
    for i in 0..260 {
        s.execute("point", &json!({ "at": [i * 10, 500] })).unwrap();
    }
    s.execute("style", &json!({ "name": "DynamicStyle", "font": "CADCraft Stroke", "widthFactor": 1.0, "current": true })).unwrap();
    s.execute("mtext", &json!({ "at": [0.0, 0.0], "text": "DYNAMIC WIDTH", "height": 10.0, "style": "DynamicStyle" })).unwrap();
    let d = s.doc().unwrap();
    let h = d.model.last().unwrap().handle;

    let ix_initial = cadcraft_engine::spatial::index(d, &Space::Model).unwrap();
    let b1 = ix_initial.bounds(260);

    // Change style's widthFactor to 2.5
    s.execute("style", &json!({ "name": "DynamicStyle", "widthFactor": 2.5 })).unwrap();
    let d2 = s.doc().unwrap();
    let ix_updated = cadcraft_engine::spatial::index(d2, &Space::Model).unwrap();
    let b2 = ix_updated.bounds(260);

    assert!(b2.width() > b1.width() * 1.5, "b2.width ({}) should be significantly wider than b1.width ({})", b2.width(), b1.width());
    let extended_pt = Vec2::new(b1.max.x + 10.0, b1.center().y);
    assert_eq!(pick(d2, &Space::Model, extended_pt, 0.5), Some(h));
}

/// Annotative single-line Text and MText scale exactly once (never f^2) during pick, window, and polygon selection.
#[test]
fn annotative_text_and_mtext_do_not_double_scale_in_selection() {
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "AnnoStyle", "annotative": true, "current": true })).unwrap();
    let r_text = s.execute("text", &json!({ "at": [0.0, 0.0], "text": "SINGLE", "height": 2.0 })).unwrap();
    let h_text = Handle::parse_hex(r_text["handle"].as_str().unwrap()).unwrap();
    let r_mtext = s.execute("mtext", &json!({ "at": [0.0, 100.0], "text": "MULTI", "height": 2.0, "attach": 1 })).unwrap();
    let h_mtext = Handle::parse_hex(r_mtext["handle"].as_str().unwrap()).unwrap();

    s.execute("objectscale", &json!({ "handles": [h_text.hex(), h_mtext.hex()], "add": "2:1" })).unwrap();
    s.execute("objectscale", &json!({ "handles": [h_text.hex(), h_mtext.hex()], "add": "1:10" })).unwrap();

    // At 2:1 (factor = 0.5), paper height 2.0 becomes 1.0 in model units (not 0.5 from double-scaling).
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "2:1" })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(pick(d, &Space::Model, Vec2::new(1.0, 0.75), 0.05), Some(h_text), "upper half of 0.5x scaled Text must still pick");

    // At 1:10 (factor = 10.0), paper height 2.0 becomes 20.0 in model units (not 200.0 from double-scaling).
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:10" })).unwrap();
    let d = s.doc().unwrap();
    let win_text = Bounds2::new(Vec2::new(-5.0, -5.0), Vec2::new(150.0, 30.0));
    assert_eq!(select_window(d, &Space::Model, win_text, false), vec![h_text], "window sized for 1x scale factor must enclose Text");

    let win_mtext = Bounds2::new(Vec2::new(-5.0, 70.0), Vec2::new(150.0, 105.0));
    assert_eq!(select_window(d, &Space::Model, win_mtext, false), vec![h_mtext], "window sized for 1x scale factor must enclose MText");

    // Crossing polygon wholly inside the scaled MText (around y = 90, where unscaled height 2.0 at y = 98..100 wouldn't reach).
    let poly_inside = [Vec2::new(5.0, 88.0), Vec2::new(8.0, 88.0), Vec2::new(6.5, 92.0)];
    assert_eq!(select_polygon(d, &Space::Model, &poly_inside, true), vec![h_mtext], "crossing polygon inside scaled MText must select");
}

/// Blank MText (empty, whitespace-only, and rotated) is consistently selected by pick,
/// crossing window (including wholly inside), window polygon (WP), crossing polygon (CP), and fence.
#[test]
fn blank_mtext_selected_consistently_by_pick_crossing_wp_cp_and_fence() {
    for (contents, rot_deg) in [("", 0.0_f64), ("   ", 0.0), (" ", 30.0)] {
        let mut s = Session::new();
        s.execute(
            "mtext",
            &json!({
                "at": [0, 0],
                "text": contents,
                "height": 4.0,
                "width": 20.0,
                "rotation": rot_deg,
                "attach": 1,
            }),
        )
        .unwrap();
        let d = s.doc().unwrap();
        let h = d.model.last().unwrap().handle;
        let rot = rot_deg.to_radians();
        let to_world = |x: f64, y: f64| Vec2::new(x, y).rotate(rot);

        // 1. Pick inside vs outside
        assert_eq!(pick(d, &Space::Model, to_world(10.0, -2.0), 0.1), Some(h), "pick inside {contents:?} rot={rot_deg}");
        assert_eq!(pick(d, &Space::Model, to_world(10.0, 2.0), 0.1), None, "pick outside {contents:?} rot={rot_deg}");

        // 2. Crossing window wholly inside the blank frame
        let c = to_world(10.0, -2.0);
        let cross_inside = Bounds2::new(c - Vec2::new(0.2, 0.2), c + Vec2::new(0.2, 0.2));
        assert_eq!(select_window(d, &Space::Model, cross_inside, true), vec![h], "crossing inside {contents:?} rot={rot_deg}");

        // 3. Window polygon (WP) enclosing the rotated blank frame
        let wp = [to_world(-1.0, -5.0), to_world(21.0, -5.0), to_world(21.0, 1.0), to_world(-1.0, 1.0)];
        assert_eq!(select_polygon(d, &Space::Model, &wp, false), vec![h], "WP enclosing {contents:?} rot={rot_deg}");

        // 4. Crossing polygon (CP) wholly inside the blank frame
        let cp = [to_world(8.0, -2.5), to_world(12.0, -2.5), to_world(10.0, -1.5)];
        assert_eq!(select_polygon(d, &Space::Model, &cp, true), vec![h], "CP inside {contents:?} rot={rot_deg}");

        // 5. Fence crossing the blank frame vs missing it
        let fence_hit = [to_world(10.0, 2.0), to_world(10.0, -6.0)];
        assert_eq!(select_fence(d, &Space::Model, &fence_hit), vec![h], "fence crossing {contents:?} rot={rot_deg}");
        let fence_miss = [to_world(25.0, 2.0), to_world(25.0, -6.0)];
        assert!(select_fence(d, &Space::Model, &fence_miss).is_empty(), "fence missing {contents:?} rot={rot_deg}");
    }
}

/// Broadphase MText bounds in SpatialIndex cover wrapped, rotated, styled (widthFactor),
/// line-spaced, and inline-formatted (\H2x;) text across all 9 attachments.
#[test]
fn mtext_broad_bounds_cover_wrapped_rotated_styled_and_formatted_text_in_spatial_index() {
    let mut s = Session::new();
    for i in 0..260 {
        s.execute("point", &json!({ "at": [i * 10, 5000] })).unwrap();
    }
    s.execute("style", &json!({ "name": "WideStyle", "widthFactor": 2.5, "current": true })).unwrap();

    // Tall inline-formatted, rotated, wide-styled MText with attachment 9 (BR)
    s.execute(
        "mtext",
        &json!({
            "at": [100.0, 100.0],
            "text": "LINE ONE\\P{\\H2x;TALL LINE TWO}\\PLINE THREE",
            "height": 5.0,
            "width": 60.0,
            "rotation": 35.0,
            "attach": 9,
            "lineSpacing": 2.0,
            "style": "WideStyle",
        }),
    )
    .unwrap();
    let d = s.doc().unwrap();
    let h = d.model.last().unwrap().handle;
    assert!(cadcraft_engine::spatial::index(d, &Space::Model).is_some());

    // Find an actual stroke point on the entity and verify SpatialIndex pick & crossing match it.
    let e = d.entity(h).unwrap();
    let cadcraft_doc::EntityKind::MText(t) = &e.kind else { panic!("mtext") };
    let layout = render::layout_mtext_entity(d, t);
    let sample = layout.strokes.last().and_then(|st| st.first()).copied().unwrap();
    assert_eq!(pick(d, &Space::Model, sample, 0.5), Some(h), "indexed pick must find last stroke");
    let cross = Bounds2::new(sample - Vec2::new(0.2, 0.2), sample + Vec2::new(0.2, 0.2));
    assert_eq!(select_window(d, &Space::Model, cross, true), vec![h], "indexed crossing must find last stroke");
}

/// Matrix sweep over plain wrapped/unwrapped MText across all 9 attachments, wrap widths,
/// rotations, line spacings, width factors, oblique angles, and edge cases, verifying that
/// `SpatialIndex` broadphase bounds (`mtext_broad_bounds`) always enclose 100% of laid-out strokes
/// and the insertion point without bloating on huge wrap widths.
#[test]
fn mtext_broad_bounds_matrix_covers_all_plain_wrapped_strokes() {
    use cadcraft_doc::{Drawing, Entity, MText, TextStyle};
    use cadcraft_engine::geom::Vec3;
    use cadcraft_engine::spatial::SpatialIndex;

    let mut d = Drawing::new_metric();
    let styles = [
        ("WF05", 0.5, 0.0_f64),
        ("WF10", 1.0, 0.0),
        ("WF25", 2.5, 0.0),
        ("OB_NEG30", 1.0, -30.0_f64.to_radians()),
        ("OB_POS15", 1.0, 15.0_f64.to_radians()),
        ("OB_POS45", 1.0, 45.0_f64.to_radians()),
        ("WF_SMALL", 0.05, 0.0),
        ("WF_TINY", 1e-7, 0.0),
    ];
    for (name, wf, oblique) in styles {
        d.text_styles.push(TextStyle { name: name.to_string(), width_factor: wf, oblique, ..TextStyle::default() });
    }

    let mut add_mtext = |contents: &str, h: f64, width: f64, attach: u8, rot_deg: f64, ls: f64, style: &str| {
        let handle = d.new_handle();
        let mt = MText {
            insert: Vec3::new(10.0, 5.0, 0.0),
            height: h,
            width,
            attach,
            rotation: rot_deg.to_radians(),
            style: style.to_string(),
            contents: contents.to_string(),
            line_spacing: ls,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        d.model.push(Entity::new(handle, EntityKind::MText(mt)));
    };

    // 1. Full sweep: 9 attachments x 4 wrap widths x 3 width factors x 4 rotations
    for attach in 1..=9 {
        for wrap_w in [0.0, 20.0, 60.0, 120.0] {
            for style in ["WF05", "WF10", "WF25"] {
                for rot in [0.0, 35.0, 90.0, 210.0] {
                    add_mtext("NOTE 1: ALL DIMENSIONS IN MM UNLESS NOTED", 2.5, wrap_w, attach, rot, 1.0, style);
                }
            }
        }
    }

    // 2. Oblique angle sweep across all 9 attachments (unwrapped and wrapped)
    for attach in 1..=9 {
        for wrap_w in [0.0, 60.0] {
            for style in ["OB_NEG30", "OB_POS15", "OB_POS45"] {
                add_mtext("NOTE 1: ALL DIMENSIONS IN MM UNLESS NOTED", 2.5, wrap_w, attach, 15.0, 1.0, style);
            }
        }
    }

    // 3. Line spacing sweep across all 9 attachments
    for attach in 1..=9 {
        for wrap_w in [0.0, 60.0] {
            for ls in [0.5, 1.0, 2.0] {
                add_mtext("LINE ONE\\PLINE TWO\\PLINE THREE", 2.5, wrap_w, attach, 0.0, ls, "WF10");
            }
        }
    }

    // 4. Multi-paragraph, unbreakable long word, and Latin-1 diacritics across all 9 attachments
    let texts = [
        "NOTE 1: ALL DIMENSIONS IN MM UNLESS NOTED",
        "SHORT\\PA MUCH LONGER SECOND LINE OF TEXT\\PEND",
        "SUPERLONGUNBREAKABLEWORD TAIL",
        "ÅNGSTRÖM ÖVERALLT",
    ];
    for attach in 1..=9 {
        for wrap_w in [20.0, 60.0] {
            for text in texts {
                add_mtext(text, 2.5, wrap_w, attach, 0.0, 1.0, "WF10");
            }
        }
    }

    // 5. Small & tiny width_factor edge styles across all 9 attachments
    for attach in 1..=9 {
        for wrap_w in [0.0, 60.0] {
            for style in ["WF_SMALL", "WF_TINY"] {
                add_mtext("NOTE 1: ALL DIMENSIONS IN MM UNLESS NOTED", 2.5, wrap_w, attach, 0.0, 1.0, style);
            }
        }
    }

    // 6. Hostile huge wrap_w on short text must not inflate broadphase bounds
    add_mtext("HI", 2.5, 1e12, 1, 0.0, 1.0, "WF10");
    let huge_idx = (d.model.len() - 1) as u32;

    let ix = SpatialIndex::build(&d, &d.model);
    assert!(ix.bounds(huge_idx).width() < 100.0, "huge wrap_w must not bloat broadphase: {:?}", ix.bounds(huge_idx));

    for (idx, e) in d.model.iter().enumerate() {
        let EntityKind::MText(t) = &e.kind else { continue };
        let fast_box = ix.bounds(idx as u32);
        let layout = render::layout_mtext_entity(&d, t);
        let real_box = Bounds2::from_points(layout.strokes.iter().flatten().copied().filter(|p| p.is_finite()));
        assert!(!real_box.is_empty(), "empty strokes for {:?}", t.contents);
        assert!(
            fast_box.contains_box(&real_box),
            "fast_box {:?} missed real_box {:?} (attach={}, wrap_w={}, rot_deg={}, ls={}, style={}, text={:?})",
            fast_box,
            real_box,
            t.attach,
            t.width,
            t.rotation.to_degrees(),
            t.line_spacing,
            t.style,
            t.contents,
        );
        assert!(fast_box.contains(t.insert.xy()), "fast_box {:?} missed insert {:?}", fast_box, t.insert.xy());
    }
}

/// Exact reproducer from @2ez4gcx: when character-width over-estimation would wrap earlier than
/// the real font, the trailing end of the first wrapped line must still be pickable both with and
/// without `SpatialIndex`. Height 3.0 keeps the first line wrapping past 53 units with the current
/// stroke glyph widths.
#[test]
fn mtext_wrapped_line_end_is_picked_with_and_without_spatial_index() {
    let mut s = Session::new();
    s.execute(
        "mtext",
        &json!({
            "at": [10.0, 5.0],
            "text": "NOTE 1: ALL DIMENSIONS IN MM UNLESS NOTED",
            "height": 3.0,
            "width": 60.0,
            "attach": 1,
        }),
    )
    .unwrap();

    let d = s.doc().unwrap();
    let h = d.model.last().unwrap().handle;
    let EntityKind::MText(t) = &d.entity(h).unwrap().kind else { panic!("mtext") };
    let layout = render::layout_mtext_entity(d, t);
    let real_box = Bounds2::from_points(layout.strokes.iter().flatten().copied().filter(|p| p.is_finite()));

    // Find the rightmost stroke point on the first wrapped line (y in [5.0 - 3.5, 5.0 + 1.0]).
    let rightmost =
        layout.strokes.iter().flatten().copied().filter(|p| p.is_finite() && p.y >= 5.0 - 3.5).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    assert!(rightmost.x > 10.0 + 53.0, "expected real first line past 53 units from insert, got {rightmost:?}");

    // 1. Without SpatialIndex (< 256 entities)
    assert!(cadcraft_engine::spatial::index(d, &Space::Model).is_none());
    assert_eq!(pick(d, &Space::Model, rightmost, 0.05), Some(h), "unindexed pick at wrapped line end");
    let cross = Bounds2::new(rightmost - Vec2::new(0.05, 0.05), rightmost + Vec2::new(0.05, 0.05));
    assert_eq!(select_window(d, &Space::Model, cross, true), vec![h], "unindexed crossing at wrapped line end");

    // 2. With SpatialIndex (>= 256 entities)
    for i in 0..260 {
        s.execute("point", &json!({ "at": [i * 10, 5000] })).unwrap();
    }
    let d = s.doc().unwrap();
    let ix = cadcraft_engine::spatial::index(d, &Space::Model).expect("SpatialIndex active");
    assert!(ix.bounds(0).contains_box(&real_box), "indexed broadphase {:?} must contain real_box {:?}", ix.bounds(0), real_box);
    assert_eq!(pick(d, &Space::Model, rightmost, 0.05), Some(h), "indexed pick at wrapped line end");
    assert_eq!(select_window(d, &Space::Model, cross, true), vec![h], "indexed crossing at wrapped line end");
}

/// Dimensions and block references are picked on what they draw (and their text inside its box),
/// not along the edges of their bounding box, which run through empty space: a dimension's box
/// reaches out to its definition points, so its bottom edge lay on the line between them.
#[test]
fn bounding_box_edges_pick_nothing() {
    use cadcraft_engine::doc::entity_bounds;
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30], "text": "16.00"})).unwrap();
    let d = s.doc().unwrap();
    let dim = d.model.iter().last().unwrap();
    let b = entity_bounds(d, dim, 0);
    let (h, mid_x) = (dim.handle, (b.min.x + b.max.x) / 2.0);
    let d = s.doc().unwrap();
    assert_eq!(pick(d, &Space::Model, Vec2::new(mid_x, b.min.y), 0.01), None, "bottom edge, between the definition points");
    assert_eq!(pick(d, &Space::Model, Vec2::new(mid_x, 30.0), 0.01), Some(h), "the dimension line still is");

    // A block of a diagonal line, a text and an attribute definition, each value a word with a
    // wide gap between its letters, and a reference with an attribute. The block's text was
    // already picked on its strokes, never inside its box; a block reference never had its box
    // edges as pick lines.
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let a = s.execute("attdef", &json!({"tag": "ID", "prompt": "Id", "default": "I      I", "at": [20, 5], "height": 2})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Mark", "base": [0, 0], "handles": [l, t, a]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Mark", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
    let attribute = turned_box(d, &ins.attribs[0].text).0;
    let block_text = turned_box(d, &text_def(d, "Mark")).0 + Vec2::new(100.0, 100.0);
    // In the gap between the letters, inside the boxes: the reference.
    assert_eq!(pick(d, &Space::Model, block_text, 0.01), Some(h), "between the letters of the block's text");
    assert_eq!(pick(d, &Space::Model, attribute, 0.01), Some(h), "between the letters of the attribute");
    // On the line: the reference; on the box's bottom edge, away from the line: nothing.
    assert_eq!(pick(d, &Space::Model, Vec2::new(105.0, 105.0), 0.01), Some(h));
    let b = entity_bounds(d, d.entity(h).unwrap(), 0);
    assert_eq!(pick(d, &Space::Model, Vec2::new(108.0, b.min.y), 0.01), None);
}

/// The first TEXT of block `name`.
fn text_def(d: &cadcraft_engine::doc::Drawing, name: &str) -> cadcraft_engine::doc::Text {
    d.block(name).unwrap().entities.iter().find_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.clone()) } else { None }).unwrap()
}

/// The centre of the box around what `t` draws, turned with it, and that box's upright corners
/// (the box around the turned text, whose corners hold nothing drawn when it is turned).
fn turned_box(d: &cadcraft_engine::doc::Drawing, t: &cadcraft_engine::doc::Text) -> (Vec2, [Vec2; 4]) {
    let (shaped, _) = render::place_text_entity(d, t, &t.value);
    let pts: Vec<Vec2> = shaped.strokes.into_iter().flatten().chain(shaped.glyphs.into_iter().flatten().flatten()).collect();
    let b = Bounds2::from_points(pts.iter().map(|q| q.rotate(-t.rotation)));
    (b.center().rotate(t.rotation), Bounds2::from_points(pts.iter().copied()).corners())
}

/// A fence, a crossing window and a crossing polygon across a block reference's text select it,
/// away from the lines its block also draws; the edges of its bounding box still select nothing.
#[test]
fn a_fence_or_crossing_across_block_text_selects_the_reference() {
    use cadcraft_engine::select::{select_fence, select_polygon, select_window};
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "TAG"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Mark", "base": [0, 0], "handles": [l, t]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Mark", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    // Down through the text (x 120 to about 125, y 100 to 102), well right of the line.
    let fence = [Vec2::new(121.5, 110.0), Vec2::new(121.5, 95.0)];
    assert_eq!(select_fence(d, &Space::Model, &fence), [h]);
    let bx = Bounds2::new(Vec2::new(121.0, 100.5), Vec2::new(122.0, 101.5));
    assert_eq!(select_window(d, &Space::Model, bx, true), [h], "a crossing box inside the text");
    let poly = [Vec2::new(121.0, 95.0), Vec2::new(122.0, 95.0), Vec2::new(122.0, 101.0), Vec2::new(121.0, 101.0)];
    assert_eq!(select_polygon(d, &Space::Model, &poly, true), [h], "a crossing polygon over the text's edge");
    // A fence along the empty middle of the reference, crossing neither the line nor the text.
    assert!(select_fence(d, &Space::Model, &[Vec2::new(112.0, 108.0), Vec2::new(118.0, 108.0)]).is_empty());
}

/// A crossing box or polygon wholly inside a block reference's text, or inside a SOLID its block
/// fills, selects the reference, as it would select the text or the SOLID; one in the reference's
/// empty space, which its bounding box also covers, selects nothing.
#[test]
fn a_crossing_inside_block_text_or_fill_selects_the_reference_and_empty_space_does_not() {
    use cadcraft_engine::doc::{Common, Solid};
    use cadcraft_engine::geom::Vec3;
    use cadcraft_engine::select::{select_polygon, select_window};
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "TAG"})).unwrap()["handle"].clone();
    // A filled triangle at x 30 to 40.
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let solid = s
        .doc_mut()
        .unwrap()
        .add(&Space::Model, Common::default(), EntityKind::Solid(Solid { corners: [v(30.0, 0.0), v(40.0, 0.0), v(30.0, 10.0), v(30.0, 10.0)] }))
        .unwrap();
    s.execute("block", &json!({"name": "Mark", "base": [0, 0], "handles": [l, t, solid.hex()]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Mark", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let crossing = |x0: f64, y0: f64, x1: f64, y1: f64| select_window(d, &Space::Model, Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1)), true);
    assert!(crossing(112.0, 106.0, 114.0, 108.0).is_empty(), "empty space between the line and the text");
    assert_eq!(crossing(131.0, 101.0, 133.0, 103.0), [h], "inside the filled triangle");
    assert!(crossing(137.0, 107.0, 139.0, 109.0).is_empty(), "beside the triangle's slope, outside its fill");
    let poly = [Vec2::new(121.0, 100.5), Vec2::new(122.0, 100.5), Vec2::new(122.0, 101.5), Vec2::new(121.0, 101.5)];
    assert_eq!(select_polygon(d, &Space::Model, &poly, true), [h], "a crossing polygon inside the text");
}

/// A block reference's fills (SOLIDs, TRACEs, solid hatches, arrowheads), which are drawn
/// without outlines, are hit on the closed boundary of what they cover: a crossing box over any
/// edge of a filled triangle selects the reference, and nothing joins one fill to the next.
#[test]
fn block_fills_are_hit_on_their_closed_outline() {
    use cadcraft_engine::doc::{Common, Solid};
    use cadcraft_engine::geom::Vec3;
    use cadcraft_engine::select::{hit_polylines, select_window};
    let mut s = Session::new();
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let mut solids = Vec::new();
    for x in [30.0, 50.0] {
        let corners = [v(x, 0.0), v(x + 10.0, 0.0), v(x, 10.0), v(x, 10.0)];
        solids.push(s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Solid(Solid { corners })).unwrap().hex());
    }
    s.execute("block", &json!({"name": "Fills", "base": [0, 0], "handles": solids})).unwrap();
    let r = s.execute("insert", &json!({"name": "Fills", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let polys = hit_polylines(d, d.entity(h).unwrap(), 0.01);
    assert_eq!(polys.len(), 2, "one outline per fill, none joining them: {polys:?}");
    for pl in &polys {
        assert_eq!(pl.first(), pl.last(), "each outline is closed: {pl:?}");
        assert!(pl.iter().all(|p| p.x <= 140.0 + 1e-9 || p.x >= 150.0 - 1e-9), "no point between the fills: {pl:?}");
    }
    let crossing = |x0: f64, y0: f64, x1: f64, y1: f64| select_window(d, &Space::Model, Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1)), true);
    assert_eq!(crossing(134.0, 99.0, 136.0, 101.0), [h], "over the bottom edge");
    assert_eq!(crossing(129.0, 104.0, 131.0, 106.0), [h], "over the left edge");
    assert_eq!(crossing(134.0, 104.0, 136.0, 106.0), [h], "over the slope");
    assert!(crossing(144.0, 99.0, 146.0, 101.0).is_empty(), "between the fills");
}

/// A block reference is picked on its attributes only where ATTDISP shows them, as they are drawn:
/// Normal shows the visible attribute, ON also the invisible one, OFF neither.
#[test]
fn attribute_text_picks_only_what_attdisp_shows() {
    use cadcraft_engine::select::select_window;
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let shown = s.execute("attdef", &json!({"tag": "ID", "default": "A1", "at": [20, 0], "height": 2})).unwrap()["handle"].clone();
    let hidden =
        s.execute("attdef", &json!({"tag": "KEY", "default": "K9", "at": [20, 5], "height": 2, "invisible": true})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Tagged", "base": [0, 0], "handles": [l, shown, hidden]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Tagged", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    // A crossing box inside each attribute's text, well right of the block's line.
    let inside_shown = Bounds2::new(Vec2::new(121.0, 100.5), Vec2::new(122.0, 101.5));
    let inside_hidden = Bounds2::new(Vec2::new(121.0, 105.5), Vec2::new(122.0, 106.5));
    let picks = |s: &Session, bx: Bounds2| !select_window(s.doc().unwrap(), &Space::Model, bx, true).is_empty();
    assert!(picks(&s, inside_shown) && !picks(&s, inside_hidden), "Normal: the visible attribute only");
    s.cmdline("attdisp on").unwrap();
    assert!(picks(&s, inside_shown) && picks(&s, inside_hidden), "ON: both");
    s.cmdline("attdisp off").unwrap();
    assert!(!picks(&s, inside_shown) && !picks(&s, inside_hidden), "OFF: neither");
    // The block's own line is still there to pick.
    assert_eq!(pick(s.doc().unwrap(), &Space::Model, Vec2::new(105.0, 105.0), 0.01), Some(h));

    s.cmdline("attdisp normal").unwrap();
    s.execute("layer.new", &json!({"name": "Labels"})).unwrap();
    let d = s.doc_mut().unwrap();
    d.model.modify(h, |e| {
        let EntityKind::Insert(insert) = &mut e.kind else { panic!("expected block reference") };
        let attribute = insert.attribs.iter_mut().find(|a| a.tag == "ID").unwrap();
        attribute.props.layer = Some("Labels".into());
    });
    let frozen = ["Labels".to_string()];
    let text = inside_shown.center();
    assert_eq!(pick(d, &Space::Model, text, 0.01), Some(h));
    assert_eq!(cadcraft_engine::select::pick_in(d, &Space::Model, &frozen, text, 0.01), None);
    assert!(cadcraft_engine::select::select_window_in(d, &Space::Model, &frozen, inside_shown, true).is_empty());
}

/// Each copy of a block array (MINSERT rows and columns) is picked inside its text, as the first
/// one is.
#[test]
fn every_copy_of_a_block_array_is_picked_inside_its_text() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let r = s.execute("minsert", &json!({"name": "Word", "at": [100, 100], "rows": 2, "columns": 3, "rowSpacing": 20, "columnSpacing": 50})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let gap = turned_box(d, &text_def(d, "Word")).0 + Vec2::new(100.0, 100.0);
    for (col, row) in [(0.0, 0.0), (2.0, 0.0), (1.0, 1.0), (2.0, 1.0)] {
        let p = gap + Vec2::new(50.0 * col, 20.0 * row);
        assert_eq!(pick(d, &Space::Model, p, 0.01), Some(h), "copy in column {col}, row {row}");
    }
    assert_eq!(pick(d, &Space::Model, gap + Vec2::new(25.0, 10.0), 0.01), None, "between the copies");
}

/// A constant attribute definition's value, which the block draws with its geometry, picks the
/// reference inside its text, as an attribute does.
#[test]
fn a_constant_attribute_value_is_picked_inside_its_text() {
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let a = s.execute("attdef", &json!({"tag": "KIND", "default": "I      I", "at": [20, 0], "height": 2})).unwrap()["handle"].clone();
    let ah = Handle::parse_hex(a.as_str().unwrap()).unwrap();
    s.doc_mut().unwrap().model.modify(ah, |e| {
        let EntityKind::AttDef(a) = &mut e.kind else { panic!("expected an attribute definition") };
        a.constant = true;
    });
    s.execute("block", &json!({"name": "Fixed", "base": [0, 0], "handles": [l, a]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Fixed", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
    assert!(ins.attribs.is_empty(), "a constant definition gives the reference no attribute");
    let def = d
        .block("Fixed")
        .unwrap()
        .entities
        .iter()
        .find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.clone()) } else { None })
        .unwrap();
    let gap = turned_box(d, &def).0 + Vec2::new(100.0, 100.0);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h));
    s.cmdline("attdisp off").unwrap();
    assert_eq!(pick(s.doc().unwrap(), &Space::Model, gap, 0.01), None, "ATTDISP Off hides it");
}

/// A turned text in a block, and the attribute of a turned reference, are picked inside the box
/// along their baseline, not in the empty corners of the upright box around them.
#[test]
fn turned_block_text_and_attributes_are_picked_in_their_turned_box() {
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [0, -10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "IIIIIIIIIIII", "rotation": 45})).unwrap()["handle"].clone();
    let a = s.execute("attdef", &json!({"tag": "ID", "default": "IIIIIIIIIIII", "at": [-30, 0], "height": 2})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Turned", "base": [0, 0], "handles": [l, t, a]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Turned", "at": [100, 100], "rotation": 30})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
    // The attribute, in drawing coordinates, turned 30 degrees with the reference.
    let (inside, corners) = turned_box(d, &ins.attribs[0].text);
    assert_eq!(pick(d, &Space::Model, inside, 0.01), Some(h), "inside the attribute");
    assert_eq!(pick(d, &Space::Model, corners[1], 0.01), None, "an empty corner of the attribute's upright box");
    // The block's text, turned 45 degrees in the block and 30 more by the reference.
    let mut text = text_def(d, "Turned");
    text.rotation += 30f64.to_radians();
    // Left-justified: placed by its insertion point alone.
    assert!(text.align_pt.is_none());
    text.insert = (text.insert.xy().rotate(30f64.to_radians()) + Vec2::new(100.0, 100.0)).to3(0.0);
    let (inside, corners) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, inside, 0.01), Some(h), "inside the block's text");
    assert_eq!(pick(d, &Space::Model, corners[1], 0.01), None, "an empty corner of the text's upright box");
}

/// A dimension's text background (DIMTFILL), which is drawn without an outline, is hit on its
/// closed boundary, not on its two triangles read as one polyline (whose diagonal crosses the text).
#[test]
fn a_dimension_text_background_is_hit_on_its_outline() {
    use cadcraft_engine::select::hit_polylines;
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "DIMTFILL", "value": 1})).unwrap();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30], "text": "16.00"})).unwrap();
    let d = s.doc().unwrap();
    let dim = d.model.iter().last().unwrap();
    let list = render::build_entities_in_viewport(d, std::iter::once(&**dim), &render::Options { text: false, ..Default::default() }, &[]);
    let mask = list.prims.iter().find(|p| p.kind == render::Kind::Mask).expect("a text background");
    let tris = list.points(mask).to_vec();
    let polys = hit_polylines(d, dim, 0.01);
    assert!(!polys.contains(&tris), "not the triangle list as a polyline: {polys:?}");
    assert!(polys.iter().any(|pl| pl.len() > 3 && pl.first() == pl.last() && tris.iter().all(|q| pl.contains(q))), "one closed outline: {polys:?}");
}

/// A crossing polygon wholly inside a wipeout in a block selects the reference, as a crossing
/// window there does.
#[test]
fn a_crossing_polygon_inside_a_block_wipeout_selects_the_reference() {
    use cadcraft_engine::select::{select_polygon, select_window};
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let w = s.execute("wipeout", &json!({"points": [[20, 0], [30, 0], [30, 10], [20, 10]]})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Masked", "base": [0, 0], "handles": [l, w]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Masked", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let bx = Bounds2::new(Vec2::new(124.0, 104.0), Vec2::new(126.0, 106.0));
    assert_eq!(select_window(d, &Space::Model, bx, true), [h], "a crossing window");
    let poly = [Vec2::new(124.0, 104.0), Vec2::new(126.0, 104.0), Vec2::new(125.0, 106.0)];
    assert_eq!(select_polygon(d, &Space::Model, &poly, true), [h], "a crossing polygon");
}

/// Text in a block reference nested in another block (the copy drawn through each level's
/// placement) picks the outer reference inside its box, as text one level up does.
#[test]
fn text_of_a_nested_block_reference_is_picked_inside_its_box() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let inner = s.execute("insert", &json!({"name": "Word", "at": [20, 0], "rotation": 90})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [l, inner]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    // The word's box, turned a quarter with the inner reference and moved with both.
    let mut text = text_def(d, "Word");
    text.rotation += std::f64::consts::FRAC_PI_2;
    text.insert = (text.insert.xy().rotate(std::f64::consts::FRAC_PI_2) + Vec2::new(120.0, 100.0)).to3(0.0);
    let (gap, corners) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the nested text");
    assert_eq!(pick(d, &Space::Model, gap + (corners[2] - corners[0]) * 2.0, 0.01), None, "well past the nested text");
}

/// Nested text with "Match orientation to layout" on is drawn upright whatever its stored
/// rotation, so it is picked inside its upright box, not inside the box its stored rotation
/// would turn.
#[test]
fn nested_text_matching_layout_orientation_is_picked_upright() {
    use cadcraft_engine::doc::RawTag;
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I", "rotation": 90})).unwrap()["handle"].clone();
    let th = Handle::parse_hex(t.as_str().unwrap()).unwrap();
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    s.doc_mut().unwrap().modify_entity(th, |e| e.common.xdata = vec![tag(1001, "AcadAnnoPO"), tag(1070, "1")]).unwrap();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let l = s.execute("line", &json!({"points": [[0, -20], [40, 20]]})).unwrap()["handles"][0].clone();
    let inner = s.execute("insert", &json!({"name": "Word", "at": [20, 0]})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [l, inner]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Word");
    text.insert = (text.insert.xy() + Vec2::new(120.0, 100.0)).to3(0.0);
    let mut upright = text.clone();
    upright.rotation = 0.0;
    let (gap, _) = turned_box(d, &upright);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the upright text");
    let (turned_gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, turned_gap, 0.01), None, "inside the box the stored rotation would turn");
}

/// A block's own text is still picked inside its box when a block array nested after it has
/// more text than one pick looks at: the text past the limit is left out, not the text before it.
#[test]
fn block_text_is_picked_inside_its_box_beside_a_huge_nested_array() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Dot", "base": [0, 0], "handles": [t]})).unwrap();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let grid = s
        .execute("minsert", &json!({"name": "Dot", "at": [0, -1000], "rows": 10, "columns": 10000, "rowSpacing": -10, "columnSpacing": 10}))
        .unwrap()["handle"]
        .clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [word, grid]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Holder");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text");
}

/// The same with the array listed before the text in the block: a block's own text is boxed
/// before the references nested in it, whatever their order.
#[test]
fn block_text_is_picked_inside_its_box_after_a_huge_nested_array() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Dot", "base": [0, 0], "handles": [t]})).unwrap();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let grid = s
        .execute("minsert", &json!({"name": "Dot", "at": [0, -1000], "rows": 10, "columns": 10000, "rowSpacing": -10, "columnSpacing": 10}))
        .unwrap()["handle"]
        .clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [grid, word]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Holder");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text");
}

/// Every copy of a block array keeps its own text boxed when the block also holds a huge nested
/// array: the nested references take their work after the boxes of all copies are placed.
#[test]
fn every_copy_of_a_block_array_keeps_its_text_boxed_beside_a_huge_nested_array() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Dot", "base": [0, 0], "handles": [t]})).unwrap();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let grid = s
        .execute("minsert", &json!({"name": "Dot", "at": [0, -1000], "rows": 10, "columns": 10000, "rowSpacing": -10, "columnSpacing": 10}))
        .unwrap()["handle"]
        .clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [word, grid]})).unwrap();
    let r =
        s.execute("minsert", &json!({"name": "Holder", "at": [100, 100], "rows": 1, "columns": 2, "rowSpacing": 0, "columnSpacing": 500})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    for (copy, dx) in [(1, 100.0), (2, 600.0)] {
        let mut text = text_def(d, "Holder");
        text.insert = (text.insert.xy() + Vec2::new(dx, 100.0)).to3(0.0);
        let (gap, _) = turned_box(d, &text);
        assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text in copy {copy}");
    }
}

/// A huge block array whose block holds only a nested reference (no box of its own to place) is
/// picked in bounded time: every copy walked takes work.
#[test]
fn a_huge_block_array_of_a_nested_reference_is_picked_in_bounded_time() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let inner = s.execute("insert", &json!({"name": "Word", "at": [0, 0]})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [inner]})).unwrap();
    let r = s
        .execute("minsert", &json!({"name": "Holder", "at": [100, 100], "rows": 10000, "columns": 10000, "rowSpacing": 10, "columnSpacing": 10}))
        .unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Word");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    let started = std::time::Instant::now();
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the first copy's text");
    assert!(started.elapsed() < std::time::Duration::from_secs(30), "the pick walks only the work it is allowed");
}

/// A block of 100,000 or more objects keeps its own text boxed wherever the text is listed: the
/// block's own objects are scanned whole, not against the work the nested blocks may take.
#[test]
fn text_after_a_hundred_thousand_objects_of_a_block_is_picked_inside_its_box() {
    let mut s = Session::new();
    let points: Vec<_> = (0..=100_000).map(|i| json!([f64::from(i) * 0.001, 500])).collect();
    let lines = s.execute("line", &json!({"points": points})).unwrap()["handles"].clone();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let mut handles = lines.as_array().unwrap().clone();
    handles.push(word);
    s.execute("block", &json!({"name": "Big", "base": [0, 0], "handles": handles})).unwrap();
    let r = s.execute("insert", &json!({"name": "Big", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Big");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text");
}

/// The handle a drawing command reports for the one object it added.
fn added(r: &serde_json::Value) -> Handle {
    let v = r.get("handle").unwrap_or(&r["handles"][0]);
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

/// A line beside a single-line text, in the room the document's box for the text keeps past its
/// letters, is picked there although the text is drawn over it; the text is picked on its letters.
#[test]
fn a_line_beside_a_text_is_picked_in_the_room_past_its_letters() {
    use cadcraft_engine::doc::entity_bounds;
    // Narrow letters: the document's box allows each the widest glyph's room.
    let text = |j: &str| json!({"at": [0, 0], "text": "illi lil", "height": 1.0, "justify": j});
    for j in ["L", "C", "R"] {
        // Where the letters are and how far the document's box reaches past them.
        let mut s = Session::new();
        s.execute("text", &text(j)).unwrap();
        let d = s.doc().unwrap();
        let e = d.model.iter().last().unwrap();
        let EntityKind::Text(t) = &e.kind else { panic!("a text") };
        let (sh, _) = render::place_text_entity(d, t, &t.value);
        let ink = Bounds2::from_points(sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).copied());
        let doc_box = entity_bounds(d, e, 0);
        let (right, left) = (doc_box.max.x - ink.max.x, ink.min.x - doc_box.min.x);
        let room = right.max(left);
        assert!(room > 1.0, "{j}: the document's box reaches past the letters ({doc_box:?} around {ink:?})");
        let x = if right >= left { ink.max.x + room / 2.0 } else { ink.min.x - room / 2.0 };
        let p = Vec2::new(x, ink.center().y);

        // The same text, drawn after a line through that room.
        let mut s = Session::new();
        let line = added(&s.execute("line", &json!({"points": [[x, -2.0], [x, 3.0]]})).unwrap());
        let h = added(&s.execute("text", &text(j)).unwrap());
        let d = s.doc().unwrap();
        assert_eq!(pick(d, &Space::Model, p, 0.05), Some(line), "{j}: the line beside the letters");
        assert_eq!(pick(d, &Space::Model, ink.center(), 0.05), Some(h), "{j}: the text on its letters");
    }
}

/// A Fit text runs from its first point to its second whatever rotation is stored: it is picked
/// along that line, not in the empty corners of the upright box around it.
#[test]
fn a_fit_text_is_picked_along_its_points_only() {
    use cadcraft_engine::doc::{Common, Drawing, HAlign, Text, VAlign};
    use cadcraft_engine::geom::Vec3;
    let mut d = Drawing::new_metric();
    let t = Text {
        insert: Vec3::new(0.0, 0.0, 0.0),
        align_pt: Some(Vec3::new(20.0, 20.0, 0.0)),
        height: 1.0,
        value: "FIT ALONG".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Fit,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
    // Half a height above the middle of the baseline, across it.
    let on = Vec2::new(10.0, 10.0) + Vec2::new(-0.5, 0.5).normalized() * 0.5;
    assert_eq!(pick(&d, &Space::Model, on, 0.05), Some(h), "on the text");
    assert_eq!(pick(&d, &Space::Model, Vec2::new(15.0, 3.0), 0.05), None, "in the empty corner below the line");
}

/// A paper-space dimension whose negative DIMLFAC scales its number there is picked on the
/// scaled number it draws, not on the box of the unscaled one.
#[test]
fn paper_space_dimension_text_is_picked_on_its_scaled_number() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap()).unwrap();
    s.execute("dimoverride", &json!({"handles": [h.hex()], "DIMLFAC": -1000})).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Dimension(dm) = &d.entity(h).unwrap().kind else { panic!("not a dimension") };
    let text_box = |g: render::DimGeometry| {
        let b = Bounds2::from_points(g.text.iter().flatten().chain(g.text_glyphs.iter().flatten().flatten()).map(|q| q.rotate(-g.text_angle)));
        (b.center().rotate(g.text_angle), Vec2::new(b.width() / 2.0, b.height() / 2.0), g.text_angle)
    };
    let (c, half, angle) = text_box(render::dimension_in_space(d, dm, true));
    let (_, unscaled, _) = text_box(render::dimension_in(d, dm));
    assert!(half.x > unscaled.x, "the scaled number is wider: {half:?} vs {unscaled:?}");
    // Inside the drawn number, beyond the unscaled number's box.
    let p = at(c, half, angle, (1.0 + unscaled.x / half.x) / 2.0, 0.0);
    assert_eq!(pick(d, &Space::Paper("Layout1".into()), p, half.y * 0.01), Some(h));
}
