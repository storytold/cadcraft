//! HATCH pattern definition lines (groups 78, 53, 43–46, 79, 49) survive a DXF read and save: a
//! pattern the library doesn't define (issue #290), and a user-defined hatch's own families, which
//! a DWG keeps too.

use cadcraft_doc::library::PatternLine;
use cadcraft_doc::*;
use cadcraft_geom::{PolyVertex, Vec2};
use cadcraft_io::{read_dxf, write_dxf};

fn square() -> HatchLoop {
    let v = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].into_iter().map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).collect();
    HatchLoop { vertices: v, outer: true, boundary_flags: None, sources: Vec::new() }
}

fn hatch(pattern: &str, scale: f64, angle: f64, origin: Vec2, lines: Vec<PatternLine>) -> Hatch {
    Hatch {
        pattern: pattern.into(),
        solid: false,
        loops: vec![square()],
        scale,
        angle,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin,
        background: None,
        pattern_lines: lines,
        pixel_size: None,
    }
}

fn custom_lines() -> Vec<PatternLine> {
    vec![
        PatternLine { angle: 0.0, origin: (0.0, 0.0), delta: (0.5, 1.0), dashes: vec![0.75, -0.25, 0.0, -0.25], file: None },
        PatternLine { angle: 90.0, origin: (0.25, 0.0), delta: (0.0, 1.0), dashes: vec![], file: None },
    ]
}

fn drawing(h: Hatch) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).expect("add");
    d
}

fn save(h: Hatch) -> String {
    write_dxf(&drawing(h))
}

fn first_hatch_of(d: &Drawing) -> Hatch {
    d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).expect("hatch")
}

fn first_hatch(text: &str) -> Hatch {
    first_hatch_of(&read_dxf(text.as_bytes()).expect("read"))
}

/// (group code, value) pairs of a DXF text.
fn pairs(text: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).filter_map(|c| Some((c.first()?.trim().parse().ok()?, c.get(1)?.trim().to_string()))).collect()
}

/// Index of the HATCH's 78 group.
fn pattern_data(p: &[(i32, String)]) -> usize {
    let hatch = p.iter().position(|(c, v)| *c == 0 && v == "HATCH").expect("HATCH");
    p.iter().skip(hatch).position(|(c, _)| *c == 78).map(|k| hatch + k).expect("78")
}

/// The first value of group `code` in the first HATCH of a DXF text.
fn hatch_group(p: &[(i32, String)], code: i32) -> Option<String> {
    let hatch = p.iter().position(|(c, v)| *c == 0 && v == "HATCH")?;
    p.iter().skip(hatch).find(|(c, _)| *c == code).map(|(_, v)| v.clone())
}

fn join(p: &[(i32, String)]) -> String {
    p.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

fn near(a: &[PatternLine], b: &[PatternLine]) -> bool {
    let close = |x: f64, y: f64| (x - y).abs() < 1e-9;
    a.len() == b.len()
        && a.iter().zip(b).all(|(p, q)| {
            close(p.angle, q.angle)
                && close(p.origin.0, q.origin.0)
                && close(p.origin.1, q.origin.1)
                && close(p.delta.0, q.delta.0)
                && close(p.delta.1, q.delta.1)
                && p.dashes.len() == q.dashes.len()
                && p.dashes.iter().zip(&q.dashes).all(|(x, y)| close(*x, *y))
        })
}

/// A solid HATCH read with stale groups 52/41 holds the defaults (angle 0, scale 1): AutoCAD
/// rejects those groups on a solid fill and this writer omits them, so keeping the file's values
/// would change the hatch on its first save.
#[test]
fn a_solid_hatch_read_with_angle_and_scale_holds_defaults() {
    let src = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n5\n40\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n2\nSOLID\n70\n1\n71\n0\n\
91\n1\n92\n2\n72\n0\n73\n1\n93\n4\n10\n0\n20\n0\n10\n40\n20\n0\n10\n40\n20\n40\n10\n0\n20\n40\n97\n0\n\
75\n0\n76\n1\n52\n30\n41\n2\n77\n0\n98\n0\n0\nENDSEC\n0\nEOF\n";
    let h = first_hatch(src);
    assert!(h.solid);
    assert_eq!((h.angle, h.scale), (0.0, 1.0), "solid fill holds default angle and scale");
    let p = pairs(&save(h));
    let start = p.iter().position(|(c, v)| *c == 0 && v == "HATCH").expect("HATCH record");
    let end = p[start + 1..].iter().position(|(c, _)| *c == 0).map_or(p.len(), |i| start + 1 + i);
    let record = &p[start..end];
    assert!(!record.iter().any(|(c, _)| *c == 52 || *c == 41), "solid HATCH writes no angle or scale: {record:?}");
}

/// A solid HATCH with a negative or tilted extrusion still holds the default angle (0): the
/// mirrored/tilted transforms must not turn it into a nonzero angle that changes on save.
#[test]
fn a_solid_hatch_under_a_tilted_or_reversed_extrusion_keeps_default_angle() {
    for normal in ["210\n0\n220\n0\n230\n-1\n", "210\n0\n220\n0.5\n230\n-0.8660254037844386\n"] {
        let src = format!(
            "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n{normal}2\nSOLID\n70\n1\n71\n0\n91\n1\n\
             92\n2\n72\n0\n73\n1\n93\n4\n10\n1\n20\n0\n10\n3\n20\n0\n10\n3\n20\n2\n10\n1\n20\n2\n97\n0\n\
             75\n0\n76\n1\n52\n30\n41\n2\n98\n0\n0\nENDSEC\n0\nEOF\n"
        );
        let h = first_hatch(&src);
        assert!(h.solid);
        assert_eq!((h.angle, h.scale), (0.0, 1.0), "normal {normal:?}");
        let back = first_hatch(&save(h));
        assert_eq!((back.angle, back.scale), (0.0, 1.0), "after save normal {normal:?}");
    }
}

#[test]
fn custom_pattern_lines_roundtrip_scaled_and_rotated() {
    let angle = 30f64.to_radians();
    let text = save(hatch("MYPAT", 2.0, angle, Vec2::new(1.0, 2.0), custom_lines()));
    // In the file the lines are as drawn: rotated with the hatch, scaled, offset as a world vector.
    let p = pairs(&text);
    let at = pattern_data(&p);
    assert_eq!(p[at].1, "2");
    let num = |k: usize| p[at + k].1.parse::<f64>().expect("number");
    assert!((num(1) - 30.0).abs() < 1e-9, "53 angle");
    let off = Vec2::new(0.5, 1.0).rotate(angle) * 2.0;
    assert!((num(2) - 1.0).abs() < 1e-9 && (num(3) - 2.0).abs() < 1e-9, "43/44 base point at the origin");
    assert!((num(4) - off.x).abs() < 1e-9 && (num(5) - off.y).abs() < 1e-9, "45/46 offset");
    assert_eq!(p[at + 6], (79, "4".into()));
    assert!((num(7) - 1.5).abs() < 1e-9, "49 dash scaled");
    // Read back to the same definition, and saved again unchanged.
    let h = first_hatch(&text);
    assert!(near(&h.pattern_lines, &custom_lines()), "{:?}", h.pattern_lines);
    assert!(near(&first_hatch(&save(h)).pattern_lines, &custom_lines()));
}

#[test]
fn user_defined_hatches_save_their_type_double_flag_and_lines_and_read_back() {
    let lines = cadcraft_doc::library::user_defined_lines(true);
    let text = save(hatch(cadcraft_doc::library::USER_PATTERN, 2.0, 30f64.to_radians(), Vec2::new(1.0, 2.0), lines.clone()));
    let p = pairs(&text);
    assert_eq!(hatch_group(&p, 2).as_deref(), Some("_USER"));
    assert_eq!(hatch_group(&p, 76).as_deref(), Some("0"), "pattern type 0: user-defined");
    assert_eq!(hatch_group(&p, 77).as_deref(), Some("1"), "double hatch area");
    assert_eq!(hatch_group(&p, 78).as_deref(), Some("2"), "the two families are listed");
    // Each family is written as a pattern line is: its angle, base point, offset and dashes.
    let at = pattern_data(&p);
    let num = |k: usize| p[at + k].1.parse::<f64>().expect("number");
    let off = Vec2::new(0.0, 1.0).rotate(30f64.to_radians()) * 2.0;
    assert!((num(1) - 30.0).abs() < 1e-9, "53 angle: the family turned by the hatch's angle");
    assert!((num(2) - 1.0).abs() < 1e-9 && (num(3) - 2.0).abs() < 1e-9, "43/44 base point at the hatch origin");
    assert!((num(4) - off.x).abs() < 1e-9 && (num(5) - off.y).abs() < 1e-9, "45/46 offset: the spacing, turned");
    assert_eq!(p[at + 6], (79, "0".into()), "79 dashes");
    // Read back to the same angle, spacing and families, and saved again unchanged.
    let h = first_hatch(&text);
    assert_eq!(h.pattern, "_USER");
    assert!((h.scale - 2.0).abs() < 1e-12 && (h.angle - 30f64.to_radians()).abs() < 1e-12, "{} {}", h.scale, h.angle);
    assert!(near(&h.pattern_lines, &lines), "{:?}", h.pattern_lines);
    assert!(near(&first_hatch(&save(h)).pattern_lines, &lines));

    // One family is not doubled, and a predefined pattern is type 1 with its lines listed.
    let single = save(hatch(cadcraft_doc::library::USER_PATTERN, 2.0, 0.0, Vec2::ZERO, cadcraft_doc::library::user_defined_lines(false)));
    let p = pairs(&single);
    assert_eq!(hatch_group(&p, 76).as_deref(), Some("0"));
    assert_eq!(hatch_group(&p, 77).as_deref(), Some("0"));
    assert_eq!(hatch_group(&p, 78).as_deref(), Some("1"), "the one family is listed");
    assert_eq!(first_hatch(&single).pattern_lines.len(), 1);
    let ansi = save(hatch("ANSI31", 1.0, 0.0, Vec2::ZERO, custom_lines()));
    let p = pairs(&ansi);
    assert_eq!(hatch_group(&p, 76).as_deref(), Some("1"));
    assert_eq!(hatch_group(&p, 77).as_deref(), Some("0"));
    assert_eq!(hatch_group(&p, 78).as_deref(), Some("2"));
}

/// A user-defined hatch's families are a pattern definition like any other's, so an imported one
/// based away from its origin and doubled keeps both families' angle, base point, offset and count
/// through a DXF save and a DWG save. Written as 78 = 0 they were lost: a reader with no fallback
/// drew nothing, and this program's fallback moved the base point to the hatch's origin.
#[test]
fn a_user_defined_hatch_keeps_its_line_definitions_through_dxf_and_dwg() {
    // Two families based at (1,1): a double hatch whose lines do not start at its origin.
    let mut lines = cadcraft_doc::library::user_defined_lines(true);
    for l in &mut lines {
        l.origin = (1.0, 1.0);
    }
    let d = drawing(hatch(cadcraft_doc::library::USER_PATTERN, 2.0, 30f64.to_radians(), Vec2::ZERO, lines.clone()));
    let text = write_dxf(&d);
    assert_eq!(hatch_group(&pairs(&text), 78).as_deref(), Some("2"), "the file lists both families");
    let back = first_hatch(&text);
    assert_eq!(back.pattern_lines.len(), 2, "{:?}", back.pattern_lines);
    assert!(near(&back.pattern_lines, &lines), "{:?}", back.pattern_lines);
    // A DWG keeps them too: the DWG bridge converts the same written HATCH.
    #[cfg(not(target_arch = "wasm32"))]
    {
        cadcraft_io::dwg_worker::allow_in_process();
        let dwg = cadcraft_io::write(&d, "user-pattern.dwg").expect("write dwg");
        let h = first_hatch_of(&cadcraft_io::read(&dwg, "user-pattern.dwg").expect("read dwg"));
        assert_eq!(h.pattern_lines.len(), 2, "{:?}", h.pattern_lines);
        assert!(near(&h.pattern_lines, &lines), "{:?}", h.pattern_lines);
    }
}

/// A user-defined hatch a file lists with 78 = 0 (AutoCAD writes its own so) has no definition
/// lines: the reader makes its families from the double flag (77), and keeps the hatch's angle
/// (52) and spacing (41) to turn and space them.
#[test]
fn a_user_defined_hatch_listing_no_lines_gets_its_families_from_the_double_flag() {
    let lines = cadcraft_doc::library::user_defined_lines(false);
    let text = save(hatch(cadcraft_doc::library::USER_PATTERN, 2.0, 30f64.to_radians(), Vec2::new(1.0, 2.0), lines));
    let p = pairs(&text);
    let at = pattern_data(&p);
    let end = p.iter().skip(at).position(|(c, _)| *c == 98).map(|k| at + k).expect("98");
    for double in [false, true] {
        // The hatch as such a file has it: its double flag, then 78 = 0 and no lines.
        let mut q = p.clone();
        q.splice(at..end, [(78, "0".to_string())]);
        let flag = q[..at].iter().rposition(|(c, _)| *c == 77).expect("77");
        q[flag].1 = u8::from(double).to_string();
        assert_eq!(hatch_group(&q, 78).as_deref(), Some("0"));
        assert_eq!(hatch_group(&q, 53), None, "no definition line is left in the file");

        let h = first_hatch(&join(&q));
        assert_eq!(h.pattern, cadcraft_doc::library::USER_PATTERN);
        assert!((h.scale - 2.0).abs() < 1e-12 && (h.angle - 30f64.to_radians()).abs() < 1e-12, "{} {}", h.scale, h.angle);
        assert_eq!(h.pattern_lines.len(), if double { 2 } else { 1 }, "double = {double}: {:?}", h.pattern_lines);
        assert!(near(&h.pattern_lines, &cadcraft_doc::library::user_defined_lines(double)), "double = {double}: {:?}", h.pattern_lines);
    }
}

#[test]
fn library_named_patterns_keep_the_files_definition() {
    // The library's AR-CONC only approximates AutoCAD's: the file's own lines are kept and saved.
    let h = first_hatch(&save(hatch("AR-CONC", 2.0, 0.0, Vec2::ZERO, custom_lines())));
    assert!(near(&h.pattern_lines, &custom_lines()), "{:?}", h.pattern_lines);
    // A hatch without lines of its own saves the library's definition, which reads back as lines.
    let h = first_hatch(&save(hatch("ANSI31", 1.0, 0.0, Vec2::ZERO, vec![])));
    assert_eq!(h.pattern_lines.len(), 1);
}

#[test]
fn file_definition_is_drawn_instead_of_the_librarys() {
    let prims = |lines: Vec<PatternLine>| {
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch("ANSI31", 1.0, 0.0, Vec2::ZERO, lines))).expect("add");
        cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default()).prims.len()
    };
    // One horizontal family 5 units apart from y = 2.5 across the 10 × 10 square: two lines.
    let sparse = vec![PatternLine { angle: 0.0, origin: (0.0, 2.5), delta: (0.0, 5.0), dashes: vec![], file: None }];
    assert_eq!(prims(sparse), 2);
    // Without file lines, the library's ANSI31 (0.125 apart) is drawn.
    assert!(prims(vec![]) > 100);
}

#[test]
fn hostile_pattern_definitions_are_capped() {
    let text = save(hatch("MYPAT", 1.0, 0.0, Vec2::ZERO, custom_lines()));
    let p = pairs(&text);
    let at = pattern_data(&p);
    let end = p.iter().skip(at).position(|(c, _)| *c == 98).map(|k| at + k).expect("98");
    let mut hostile = vec![(78, "2000000000".to_string())];
    // A line with a NaN offset, a line with a million dashes, then far too many lines.
    hostile.extend([(53, "0"), (43, "0"), (44, "0"), (45, "nan"), (46, "1"), (79, "1"), (49, "1")].map(|(c, v)| (c, v.to_string())));
    hostile.extend([(53, "0"), (43, "0"), (44, "0"), (45, "0"), (46, "1"), (79, "1000000")].map(|(c, v)| (c, v.to_string())));
    hostile.extend((0..1_000).map(|_| (49, "0.5".to_string())));
    for _ in 0..3_000 {
        hostile.extend([(53, "45"), (43, "0"), (44, "0"), (45, "0"), (46, "1"), (79, "0")].map(|(c, v)| (c, v.to_string())));
    }
    let mut q = p[..at].to_vec();
    q.extend(hostile);
    q.extend_from_slice(&p[end..]);
    let h = first_hatch(&join(&q));
    assert!(h.pattern_lines.len() <= 1024 && h.pattern_lines.len() > 100, "{}", h.pattern_lines.len());
    assert!(h.pattern_lines.iter().all(|l| l.delta.0.is_finite() && l.dashes.len() <= 256));
    // Drawing the capped definition stays bounded.
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).expect("add");
    let _ = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
}

#[test]
fn a_hatch_too_small_to_scale_saves_the_same_lines_each_time() {
    // A spacing at or below 1e-9 is drawn and read at unit scale; the writer uses the same scale,
    // so saving again does not shrink the lines.
    let lines = cadcraft_doc::library::user_defined_lines(false);
    let d = drawing(hatch(cadcraft_doc::library::USER_PATTERN, 1e-9, 0.0, Vec2::ZERO, lines));
    let once = first_hatch(&write_dxf(&d));
    let twice = first_hatch(&write_dxf(&drawing(once.clone())));
    // Compared as a ratio: the values are far below any fixed tolerance.
    let spacing = |h: &Hatch| h.pattern_lines.first().map(|l| l.delta.1).unwrap_or(f64::NAN);
    let ratio = spacing(&twice) / spacing(&once);
    assert!((ratio - 1.0).abs() < 1e-6, "{:?} then {:?}", once.pattern_lines, twice.pattern_lines);
}

/// The pattern-line groups (53, 43-46, 49) of the first HATCH of a DXF text, as written. Groups
/// outside the HATCH (the next entity, a linetype table) are not counted.
fn line_groups(text: &str) -> Vec<(i32, String)> {
    let p = pairs(text);
    let from = p.iter().position(|(c, v)| *c == 0 && v == "HATCH").expect("HATCH");
    let to = p.iter().skip(from + 1).position(|(c, _)| *c == 0).map_or(p.len(), |k| from + 1 + k);
    p[from..to].iter().filter(|(c, _)| matches!(c, 43..=46 | 49 | 53)).cloned().collect()
}

/// #4586: an unedited hatch writes back the pattern numbers it read, digit for digit.
#[test]
fn pattern_line_numbers_survive_resave_unchanged() {
    let cases = [
        ("ANSI31", 1.0, 0.0, Vec2::ZERO, Vec::new()),
        ("ANSI31", 1.0, 45f64.to_radians(), Vec2::ZERO, Vec::new()),
        ("ANSI31", 0.3, 30f64.to_radians(), Vec2::new(1.7, -2.3), Vec::new()),
        ("CUSTOM", 1.0, 45f64.to_radians(), Vec2::ZERO, custom_lines()),
        ("CUSTOM", 0.3, 30f64.to_radians(), Vec2::new(1.7, -2.3), custom_lines()),
        ("CUSTOM", 2.5, 77f64.to_radians(), Vec2::new(-13.1, 4.9), custom_lines()),
    ];
    for (name, scale, angle, origin, lines) in cases {
        let lines_len = lines.len();
        let first = save(hatch(name, scale, angle, origin, lines));
        let second = write_dxf(&read_dxf(first.as_bytes()).expect("read"));
        let third = write_dxf(&read_dxf(second.as_bytes()).expect("read"));
        // One 53 group per pattern line, so the comparison below cannot pass on nothing.
        let n =
            if lines_len == 0 { cadcraft_doc::library::pattern_for(&Drawing::new_imperial(), name).map_or(0, |p| p.lines.len()) } else { lines_len };
        assert!(n > 0 && line_groups(&first).iter().filter(|(c, _)| *c == 53).count() == n, "{name}");
        assert_eq!(line_groups(&first), line_groups(&second), "{name} scale {scale} angle {angle}");
        assert_eq!(line_groups(&second), line_groups(&third), "{name} scale {scale} angle {angle}");
    }
}

/// The file's numbers are not reused once the hatch changed: an edited hatch writes what a new
/// hatch with the same values writes.
#[test]
fn edited_hatch_does_not_reuse_stale_file_numbers() {
    let read = |h: Hatch| first_hatch(&save(h));
    let origin = Vec2::new(1.7, -2.3);
    for lines in [Vec::new(), custom_lines()] {
        let base = || read(hatch("ANSI31", 1.0, 45f64.to_radians(), origin, lines.clone()));
        // One edit per term of the writer's guard, each of which must drop the file's numbers.
        let edits: [(&str, fn(&mut Hatch)); 6] = [
            ("scale", |h| h.scale = 0.3),
            ("angle", |h| h.angle = 10f64.to_radians()),
            ("hatch origin", |h| h.origin = Vec2::new(-4.0, 3.0)),
            ("line origin", |h| h.pattern_lines[0].origin.0 += 0.5),
            ("line delta", |h| h.pattern_lines[0].delta.1 *= 2.0),
            ("line dashes", |h| h.pattern_lines[0].dashes.push(0.5)),
        ];
        for (what, edit) in edits {
            let mut edited = base();
            edit(&mut edited);
            let mut fresh = edited.clone();
            for l in &mut fresh.pattern_lines {
                l.file = None;
            }
            assert_eq!(line_groups(&save(edited)), line_groups(&save(fresh)), "{what}");
        }
    }
}

/// A dash edited from 0.0 to -0.0 is an edit: it writes what a new hatch with that dash writes.
#[test]
fn signed_zero_dash_edit_does_not_reuse_stale_file_numbers() {
    let mut edited = first_hatch(&save(hatch("CUSTOM", 1.0, 0.0, Vec2::ZERO, custom_lines())));
    let dash = edited.pattern_lines[0].dashes.iter().position(|d| *d == 0.0).expect("a zero dash");
    edited.pattern_lines[0].dashes[dash] = -0.0;
    let mut fresh = edited.clone();
    for l in &mut fresh.pattern_lines {
        l.file = None;
    }
    let (edited, fresh) = (line_groups(&save(edited)), line_groups(&save(fresh)));
    assert_eq!(edited, fresh);
    assert!(edited.iter().any(|(c, v)| *c == 49 && v.starts_with('-') && v.trim_start_matches('-').parse::<f64>() == Ok(0.0)), "{edited:?}");
}

/// #5697: a hatch read in a mirrored OCS (extrusion 0,0,-1) is saved in the world frame, its
/// pattern lines mirrored in x with its boundary. Unedited, each line writes back the numbers it
/// was read with, mirrored and nothing more (angle 180 - a, x negated), not numbers worked out
/// again from the unit-scale form, and a second save leaves them unchanged.
#[test]
fn mirrored_ocs_hatch_writes_back_the_pattern_numbers_it_read() {
    // Two lines whose numbers, derived again through the hatch's angle and scale, drift.
    let lines =
        [(33.3, 0.1, 0.7, -0.123456789, 0.987654321, vec![0.3, -0.17, 0.0, -0.13]), (123.456, -1.234567, 2.345678, 0.311111, -0.733333, vec![])];
    let mut src = String::from(
        "0\nSECTION\n2\nENTITIES\n0\nHATCH\n8\n0\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n-1\n2\nMINE\n70\n0\n71\n0\n91\n1\n\
         92\n2\n72\n0\n73\n1\n93\n4\n10\n1\n20\n0\n10\n3\n20\n0\n10\n3\n20\n2\n10\n1\n20\n2\n97\n0\n\
         75\n0\n76\n1\n52\n17.3\n41\n0.7\n77\n0\n78\n2\n",
    );
    for (a, bx, by, ox, oy, dashes) in &lines {
        src += &format!("53\n{a}\n43\n{bx}\n44\n{by}\n45\n{ox}\n46\n{oy}\n79\n{}\n", dashes.len());
        for d in dashes {
            src += &format!("49\n{d}\n");
        }
    }
    src += "98\n0\n0\nENDSEC\n0\nEOF\n";
    let first = write_dxf(&read_dxf(src.as_bytes()).expect("read"));
    let mut want = Vec::new();
    for (a, bx, by, ox, oy, dashes) in &lines {
        want.extend([(53, 180.0 - a), (43, -bx), (44, *by), (45, -ox), (46, *oy)]);
        want.extend(dashes.iter().map(|d| (49, *d)));
    }
    let got: Vec<(i32, f64)> = line_groups(&first).iter().map(|(c, v)| (*c, v.parse().expect("number"))).collect();
    assert_eq!(got, want, "the read numbers, mirrored");
    let second = write_dxf(&read_dxf(first.as_bytes()).expect("read"));
    assert_eq!(line_groups(&first), line_groups(&second), "a second save");
}
