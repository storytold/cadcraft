//! MIRROR retains a hatch pattern's direction by default, while reflecting its boundary.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Hatch};
use cadcraft_engine::geom::Vec2;
use serde_json::{Value, json};

/// Create a rectangular hatch with an oblique pattern direction for reflection checks.
fn fixture() -> (Session, Handle) {
    fixture_with(json!({"pattern": "ANSI31", "angle": 30}))
}

/// Create a nonassociative rectangular hatch with the supplied synthetic fill parameters.
fn fixture_with(mut params: Value) -> (Session, Handle) {
    let mut s = Session::new();
    let outline = s.execute("rectang", &json!({"p1": [2, 1], "p2": [8, 4]})).unwrap()["handle"].clone();
    params["handles"] = json!([outline]);
    params["associative"] = json!(false);
    let result = s.execute("hatch", &params).unwrap();
    let h = result["handles"][0].as_str().unwrap();
    let h = Handle::parse_hex(h).unwrap();
    (s, h)
}

/// Clone the asserted hatch so its geometry and fill can be compared across edits.
fn hatch(s: &Session, h: Handle) -> Hatch {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Hatch(h) => h.clone(),
        _ => panic!("expected hatch"),
    }
}

/// A diagonal mirror reflects the boundary while retaining the fill direction through DXF readback.
#[test]
fn diagonal_mirror_keeps_pattern_direction_and_reflects_boundary() {
    let (mut s, source) = fixture();
    let before = hatch(&s, source);
    let result = s.execute("mirror", &json!({"handles": [source.hex()], "p1": [0, 0], "p2": [10, 10]})).unwrap();
    let mirrored = Handle::parse_hex(result["handles"][0].as_str().unwrap()).unwrap();
    let after = hatch(&s, mirrored);
    assert!((after.angle - before.angle).abs() < 1e-12, "pattern turned from {} to {} degrees", before.angle.to_degrees(), after.angle.to_degrees());
    for (a, b) in before.loops[0].vertices.iter().zip(&after.loops[0].vertices) {
        assert!((a.p.x - b.p.y).abs() < 1e-12);
        assert!((a.p.y - b.p.x).abs() < 1e-12);
    }
    assert_eq!(hatch(&s, source), before, "retained source is unchanged");
    let saved = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let EntityKind::Hatch(saved) = &saved.entity(mirrored).unwrap().kind else { panic!("hatch lost on save") };
    assert!((saved.angle - before.angle).abs() < 1e-12);
}

/// Typed MIRROR previews and committed geometry agree, including undo and redo.
#[test]
fn typed_mirror_previews_match_the_result_and_undo_redo() {
    let (mut s, h) = fixture();
    let before = hatch(&s, h);
    s.set_selection(vec![h]);
    s.cmdline("MIRROR 0,0").unwrap();
    let cursor = Vec2::new(10., 10.);
    let previews = s.preview(cursor);
    let preview = previews
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Hatch(h) => Some(h),
            _ => None,
        })
        .unwrap();
    assert_eq!(preview.angle, before.angle);
    let (drag, _) = s.drag(cursor).unwrap();
    assert!(!drag.handles.contains(&h), "GPU reflection would turn the hatch pattern");
    let drag_hatch = drag
        .extra
        .iter()
        .find_map(|k| match k {
            EntityKind::Hatch(h) => Some(h),
            _ => None,
        })
        .unwrap();
    assert_eq!(drag_hatch, preview);
    s.cmdline("10,10").unwrap();
    s.cmdline("Y").unwrap();
    assert!(s.running.is_none());
    let after = hatch(&s, h);
    assert_eq!(&after, preview);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(hatch(&s, h), before);
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(hatch(&s, h), after);
}

/// Patterned and gradient fills keep their definitions when the mirrored result replaces its source.
#[test]
fn another_pattern_and_gradient_directions_are_retained() {
    for gradient in [false, true] {
        let (mut s, h) = fixture();
        if gradient {
            s.execute("hatchedit", &json!({"handles": [h.hex()], "gradient": {"name": "LINEAR", "angle": 20}})).unwrap();
        } else {
            s.execute("hatchedit", &json!({"handles": [h.hex()], "pattern": "ANSI32"})).unwrap();
        }
        let before = hatch(&s, h);
        s.execute("mirror", &json!({"handles": [h.hex()], "p1": [1, 2], "p2": [5, -1], "erase": true})).unwrap();
        let after = hatch(&s, h);
        assert_eq!(after.angle, before.angle);
        assert_eq!(after.pattern, before.pattern);
        assert_eq!(after.pattern_lines, before.pattern_lines);
        assert_eq!(after.gradient, before.gradient);
    }
}

/// Original asymmetric pattern families retain their line definitions under reflection.
#[test]
fn custom_pattern_line_families_are_not_reflected() {
    let (mut s, h) = fixture_with(json!({
        "pattern": "ORIGINAL", "angle": 30,
        "patternText": "*ORIGINAL,Original asymmetric regression pattern\n17,0.2,0.4,0.3,0.8,0.5,-0.2\n67,0.1,0.3,0.2,0.9,0.1,-0.4\n"
    }));
    let before = hatch(&s, h);
    assert_eq!(before.pattern_lines.len(), 2);
    s.execute("mirror", &json!({"handles": [h.hex()], "p1": [0, 0], "p2": [10, 10], "erase": true})).unwrap();
    let after = hatch(&s, h);
    assert_eq!(after.angle, before.angle);
    assert_eq!(after.pattern_lines, before.pattern_lines);
}

/// Solid hatches remain eligible for the shared GPU reflection preview.
#[test]
fn solid_fills_can_still_use_the_gpu_preview() {
    let (mut s, h) = fixture_with(json!({"pattern": "SOLID"}));
    s.set_selection(vec![h]);
    s.cmdline("MIRROR 0,0").unwrap();
    let (drag, _) = s.drag(Vec2::new(10., 10.)).unwrap();
    assert!(drag.handles.contains(&h));
    assert!(!drag.extra.iter().any(|k| matches!(k, EntityKind::Hatch(_))));
}

/// MIRROR, its mirrored copy and the grip mirrors leave the pattern's base point where it was, as
/// they do its angle: only the boundary is reflected.
#[test]
fn every_mirror_keeps_the_pattern_base_point() {
    for angle in [0, 30] {
        for way in ["mirror", "copy", "grip.mirror", "grip.mirror copy", "grip", "grip copy"] {
            let (mut s, h) = fixture_with(json!({"pattern": "ANSI31", "angle": angle, "origin": [3, 2]}));
            let before = hatch(&s, h);
            assert_eq!(before.origin, Vec2::new(3., 2.));
            match way {
                "mirror" => drop(s.execute("mirror", &json!({"handles": [h.hex()], "p1": [0, 0], "p2": [10, 10], "erase": true})).unwrap()),
                "copy" => drop(s.execute("mirror", &json!({"handles": [h.hex()], "p1": [0, 0], "p2": [10, 10]})).unwrap()),
                "grip.mirror" => drop(s.execute("grip.mirror", &json!({"handles": [h.hex()], "base": [0, 0], "to": [10, 10]})).unwrap()),
                "grip.mirror copy" => {
                    drop(s.execute("grip.mirror", &json!({"handles": [h.hex()], "base": [0, 0], "to": [10, 10], "copy": true})).unwrap())
                }
                _ => {
                    s.set_selection(vec![h]);
                    let grip = s.grips_of(h).unwrap()[0];
                    s.start_grip_edit(&[(h, 0)]).unwrap();
                    for _ in 0..4 {
                        s.cmdline("").unwrap();
                    }
                    assert!(s.prompt_text().contains("** MIRROR **"), "{}", s.prompt_text());
                    if way == "grip copy" {
                        s.cmdline("C").unwrap();
                    }
                    let to = grip + Vec2::new(10., 10.);
                    let preview = s.preview(to);
                    let EntityKind::Hatch(shown) = &preview[0].kind else { panic!("{preview:?}") };
                    assert_eq!((shown.angle, shown.origin), (before.angle, before.origin), "preview");
                    s.cmdline(&format!("{},{}", to.x, to.y)).unwrap();
                }
            }
            let mirrored: Vec<Hatch> = s
                .doc()
                .unwrap()
                .model
                .iter()
                .filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None })
                .filter(|h| h.loops != before.loops)
                .collect();
            assert_eq!(mirrored.len(), 1, "{way}");
            if way.ends_with("copy") {
                assert_eq!(hatch(&s, h), before, "{way}: the source stays");
            } else {
                assert_ne!(hatch(&s, h).loops, before.loops, "{way}: the source is mirrored itself");
            }
            assert_eq!(mirrored[0].origin, before.origin, "{way} {angle}");
            assert_eq!(mirrored[0].angle, before.angle, "{way} {angle}");
        }
    }
}

/// The grip mirrors keep a gradient's angle as MIRROR does, and turn nothing else of it.
#[test]
fn every_mirror_keeps_the_gradient_angle() {
    for way in ["mirror", "grip.mirror"] {
        let (mut s, h) = fixture();
        s.execute("hatchedit", &json!({"handles": [h.hex()], "gradient": {"name": "LINEAR", "angle": 20}})).unwrap();
        let before = hatch(&s, h);
        let angle = before.gradient.as_ref().expect("a gradient fill").angle;
        assert!((angle - 20f64.to_radians()).abs() < 1e-12, "{angle}");
        match way {
            "mirror" => s.execute("mirror", &json!({"handles": [h.hex()], "p1": [0, 0], "p2": [10, 10], "erase": true})).unwrap(),
            _ => s.execute("grip.mirror", &json!({"handles": [h.hex()], "base": [0, 0], "to": [10, 10]})).unwrap(),
        };
        let after = hatch(&s, h);
        assert_ne!(after.loops, before.loops, "{way}");
        assert_eq!(after.gradient, before.gradient, "{way}");
    }
}
