//! EXPLODE of a mirrored or unevenly scaled block reference leaves hatches that draw the lines the
//! reference drew.

use cadcraft_engine::Session;
use cadcraft_engine::doc::library::{PatternLine, USER_PATTERN, user_defined_lines};
use cadcraft_engine::doc::{Drawing, EntityKind, Handle, Hatch, Space};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// Mirrors, uneven scales, and both.
const SCALES: [[f64; 2]; 5] = [[2.0, 1.0], [1.0, 3.0], [-1.0, 1.0], [1.0, -1.0], [-2.0, 1.5]];

/// Two families that are no mirror image of themselves, with dashes and shifted lines.
const CUSTOM: &str = "*EXPLODE5541,Lopsided\n17,0.2,0.4,0.3,0.8,0.5,-0.2\n67,0.1,0.3,0.2,0.9,0.1,-0.4\n";

/// A model with only a turned hatch in it, its origin and corners away from the pattern's lines.
fn hatched(metric: bool, pattern: &Value) -> Session {
    let mut s = Session::empty();
    s.new_drawing(metric);
    let outline = s.execute("rectang", &json!({"p1": [1.37, 2.11], "p2": [17.93, 11.71]})).unwrap()["handle"].clone();
    let mut params = json!({"handles": [outline], "associative": false, "angle": 20, "origin": [3.3, 1.7]});
    params.as_object_mut().unwrap().extend(pattern.as_object().unwrap().clone());
    s.execute("hatch", &params).unwrap();
    s.execute("erase", &json!({"handles": [outline]})).unwrap();
    s
}

/// The model's only hatch.
fn hatch(d: &Drawing) -> (Handle, Hatch) {
    let mut found = d.model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((e.handle, h.clone())) } else { None });
    let only = found.next().expect("a hatch");
    assert!(found.next().is_none(), "one hatch");
    only
}

/// Put the hatch in a block and insert it at `scale`; the reference's handle.
fn insert(s: &mut Session, scale: [f64; 2]) -> Value {
    let h = hatch(s.doc().unwrap()).0.hex();
    s.execute("block", &json!({"name": "B", "base": [1, 2], "handles": [h], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [100, 50], "scale": scale, "rotation": 30})).unwrap()["handle"].clone()
}

/// The two ends of every stroke (a dot's are one point) drawn in the model.
fn strokes(d: &Drawing) -> Vec<(Vec2, Vec2)> {
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    list.prims.iter().filter_map(|p| Some((*list.points(p).first()?, *list.points(p).last()?))).collect()
}

/// Every stroke of `expected` is in `got`, in either direction, and there are no others.
fn assert_same_strokes(got: &[(Vec2, Vec2)], expected: &[(Vec2, Vec2)], case: &str) {
    assert!(expected.len() > 3, "{case}: the reference draws the pattern");
    assert_eq!(got.len(), expected.len(), "{case}: strokes");
    let near = |a: Vec2, b: Vec2| a.near(b, 1e-6);
    for (a, b) in expected {
        let found = got.iter().any(|(p, q)| (near(*p, *a) && near(*q, *b)) || (near(*p, *b) && near(*q, *a)));
        assert!(found, "{case}: nothing drawn from {a:?} to {b:?}");
    }
}

fn reopened(d: &Drawing) -> Drawing {
    cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap()
}

/// Explode the only reference of `s`, inserted at `scale`, and compare the strokes, also once saved.
fn check(mut s: Session, scale: [f64; 2], case: &str) -> Session {
    let reference = insert(&mut s, scale);
    let expected = strokes(s.doc().unwrap());
    s.execute("explode", &json!({"handles": [reference]})).unwrap();
    let d = s.doc().unwrap();
    hatch(d);
    assert_same_strokes(&strokes(d), &expected, case);
    assert_same_strokes(&strokes(&reopened(d)), &expected, &format!("{case}, saved"));
    s
}

#[test]
fn an_exploded_hatch_draws_the_lines_of_its_reference() {
    // The library's patterns are 25.4 times larger in a metric drawing.
    for (metric, scale) in [(false, 10.0), (true, 0.4)] {
        for pattern in ["ANSI31", "ANSI36", "HONEY"] {
            for at in SCALES {
                let s = hatched(metric, &json!({"pattern": pattern, "scale": scale}));
                check(s, at, &format!("{pattern} at {at:?}, metric {metric}"));
            }
        }
    }
}

#[test]
fn an_exploded_hatch_with_its_own_lines_draws_those_of_its_reference() {
    for at in SCALES {
        let custom = hatched(false, &json!({"pattern": "EXPLODE5541", "patternText": CUSTOM, "scale": 2}));
        check(custom, at, &format!("custom at {at:?}"));
        // A library pattern has its own lines once read from a file.
        let mut s = hatched(false, &json!({"pattern": "ANSI36", "scale": 10}));
        let d = reopened(s.doc().unwrap());
        assert!(!hatch(&d).1.pattern_lines.is_empty());
        s.open_drawing(d, "reopened.dxf", None);
        check(s, at, &format!("reopened at {at:?}"));
    }
}

#[test]
fn an_exploded_user_defined_hatch_keeps_its_angle_and_spacing_readable() {
    for at in SCALES {
        for double in [false, true] {
            let case = format!("user-defined at {at:?}, double {double}");
            let mut s = hatched(false, &json!({"pattern": "ANSI31", "scale": 1.3}));
            let h = hatch(s.doc().unwrap()).0;
            let set = |k: &mut EntityKind| {
                if let EntityKind::Hatch(h) = k {
                    h.pattern = USER_PATTERN.into();
                    h.pattern_lines = user_defined_lines(double);
                }
            };
            s.doc_mut().unwrap().modify_entity(h, |e| set(&mut e.kind)).unwrap();
            let mut s = check(s, at, &case);
            if double {
                continue;
            }
            // Its angle and scale alone still say what it draws, as they do for a new one.
            let drawn = strokes(s.doc().unwrap());
            let h = hatch(s.doc().unwrap()).0;
            s.doc_mut().unwrap().modify_entity(h, |e| set(&mut e.kind)).unwrap();
            assert_same_strokes(&strokes(s.doc().unwrap()), &drawn, &format!("{case}, lines made again"));
        }
    }
}

#[test]
fn an_evenly_scaled_reference_leaves_a_library_hatch_without_lines_of_its_own() {
    let s = check(hatched(false, &json!({"pattern": "ANSI31", "scale": 5})), [2.0, 2.0], "even");
    let h = hatch(s.doc().unwrap()).1;
    assert!(h.pattern_lines.is_empty(), "{:?}", h.pattern_lines);
    assert!((h.scale - 10.0).abs() < 1e-9, "{}", h.scale);
}

/// The lines a new hatch called EXPLODE5541 gets in `s`, which is left as it was.
fn new_hatch_lines(s: &mut Session) -> Vec<PatternLine> {
    new_lines_of(s, "EXPLODE5541")
}

fn new_lines_of(s: &mut Session, pattern: &str) -> Vec<PatternLine> {
    let before: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    let outline = s.execute("rectang", &json!({"p1": [200, 0], "p2": [210, 10]})).unwrap()["handle"].clone();
    s.execute("hatch", &json!({"handles": [outline], "associative": false, "pattern": pattern, "scale": 2})).unwrap();
    let is_new = |h: &Handle| !before.contains(h);
    let made: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).filter(is_new).collect();
    let lines =
        made.iter().find_map(|h| if let EntityKind::Hatch(h) = &s.doc().unwrap().entity(*h)?.kind { Some(h.pattern_lines.clone()) } else { None });
    let made: Vec<String> = made.iter().map(|h| h.hex()).collect();
    s.execute("erase", &json!({ "handles": made })).unwrap();
    lines.expect("a new hatch")
}

fn assert_same_lines(got: &[PatternLine], want: &[PatternLine], case: &str) {
    let numbers = |lines: &[PatternLine]| -> Vec<f64> {
        lines.iter().flat_map(|l| [l.angle, l.origin.0, l.origin.1, l.delta.0, l.delta.1].into_iter().chain(l.dashes.clone())).collect()
    };
    let (got, want) = (numbers(got), numbers(want));
    assert!(got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-9), "{case}: {got:?}, not {want:?}");
}

/// A reference to a hatch of a custom pattern, stretched or mirrored, and the pattern's own lines.
fn custom_reference(scale: [f64; 2]) -> (Session, Value, Vec<PatternLine>) {
    let mut s = hatched(false, &json!({"pattern": "EXPLODE5541", "patternText": CUSTOM, "scale": 2}));
    let own = hatch(s.doc().unwrap()).1.pattern_lines;
    let reference = insert(&mut s, scale);
    (s, reference, own)
}

#[test]
fn a_new_hatch_does_not_take_the_lines_an_explode_changed() {
    for at in SCALES {
        let (mut s, reference, own) = custom_reference(at);
        s.execute("explode", &json!({"handles": [reference]})).unwrap();
        assert_same_lines(&new_hatch_lines(&mut s), &own, &format!("{at:?}"));
        let changed = hatch(s.doc().unwrap()).1.pattern_lines;
        let choices = cadcraft_engine::pattern_choices_in(s.doc().unwrap());
        assert_same_lines(&choices.iter().find(|c| c.name == "EXPLODE5541").unwrap().lines, &own, "the pattern list");
        // MATCHPROP gives the lines on, and the new owner is passed over as well.
        let outline = s.execute("rectang", &json!({"p1": [0, 0], "p2": [10, 10]})).unwrap()["handle"].clone();
        let source = hatch(s.doc().unwrap()).0;
        s.execute("hatch", &json!({"handles": [outline], "associative": false, "pattern": "ANSI31"})).unwrap();
        let hatches = |s: &Session| -> Vec<(Handle, Hatch)> {
            s.doc()
                .unwrap()
                .model
                .iter()
                .filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((e.handle, h.clone())) } else { None })
                .collect()
        };
        let target = hatches(&s).into_iter().find(|h| h.0 != source).unwrap().0;
        s.execute("matchprop", &json!({"source": source.hex(), "targets": [target.hex()]})).unwrap();
        s.execute("erase", &json!({"handles": [source.hex()]})).unwrap();
        assert_same_lines(&hatch(s.doc().unwrap()).1.pattern_lines, &changed, "MATCHPROP");
        assert_same_lines(&new_hatch_lines(&mut s), &own, &format!("{at:?} after MATCHPROP"));
        // The mark is in the file.
        let d = reopened(s.doc().unwrap());
        s.open_drawing(d, "reopened.dxf", None);
        assert_same_lines(&new_hatch_lines(&mut s), &own, &format!("{at:?} once reopened"));
    }
}

#[test]
fn a_new_hatch_does_not_take_the_lines_ncopy_changed() {
    for at in SCALES {
        let (mut s, reference, own) = custom_reference(at);
        s.execute("ncopy", &json!({"handle": reference})).unwrap();
        assert_same_lines(&new_hatch_lines(&mut s), &own, &format!("NCOPY at {at:?}"));
    }
}

/// REFEDIT takes a mirrored reference, not a stretched one.
#[test]
fn a_new_hatch_does_not_take_the_lines_refedit_shows() {
    for at in [[-1.0, 1.0], [1.0, -1.0]] {
        let (mut s, reference, own) = custom_reference(at);
        s.execute("refedit", &json!({"handle": reference})).unwrap();
        assert!(s.doc().unwrap().refedit.is_some());
        assert_same_lines(&new_hatch_lines(&mut s), &own, &format!("{at:?}"));
    }
}

/// An evenly scaled reference leaves the pattern's lines alone, so the piece still defines it.
#[test]
fn an_evenly_scaled_piece_still_defines_its_pattern() {
    let (mut s, reference, own) = custom_reference([2.0, 2.0]);
    s.execute("explode", &json!({"handles": [reference]})).unwrap();
    let h = hatch(s.doc().unwrap()).0;
    assert!(s.doc().unwrap().entity(h).unwrap().common.xdata.is_empty());
    assert_same_lines(&new_hatch_lines(&mut s), &own, "even");
}

/// A changed hatch that takes another pattern, then its first one again, has that pattern's own
/// lines: it defines the pattern once more, here against another definition loaded since.
#[test]
fn a_hatch_given_its_pattern_again_defines_it() {
    for (command, name) in [("hatchedit", "AGAIN5546A"), ("properties.set", "AGAIN5546B")] {
        let mut s = hatched(false, &json!({"pattern": name, "patternText": CUSTOM.replace("EXPLODE5541", name), "scale": 2}));
        let own = hatch(s.doc().unwrap()).1.pattern_lines;
        let reference = insert(&mut s, [-1.0, 1.0]);
        s.execute("explode", &json!({"handles": [reference]})).unwrap();
        let h = hatch(s.doc().unwrap()).0;
        for pattern in ["ANSI31", name] {
            s.execute(command, &json!({"handles": [h.hex()], "pattern": pattern})).unwrap();
        }
        assert_same_lines(&hatch(s.doc().unwrap()).1.pattern_lines, &own, command);
        s.execute("purge", &json!({})).unwrap();
        assert!(s.doc().unwrap().blocks.values().all(|b| b.name != "B"), "the block is gone");
        hatched(false, &json!({"pattern": name, "patternText": format!("*{name},Other\n0,0,0,0,3\n"), "scale": 2}));
        assert_same_lines(&new_lines_of(&mut s, name), &own, command);
    }
}

/// The hatches of block `name`.
fn block_hatches(s: &Session, name: &str) -> Vec<(Hatch, usize)> {
    let block = s.doc().unwrap().blocks.values().find(|b| b.name == name).unwrap();
    block.entities.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((h.clone(), e.common.xdata.len())) } else { None }).collect()
}

/// A copy made in a mirrored reference shows mirrored lines, and gets its own back in the block.
#[test]
fn a_new_hatch_does_not_take_the_lines_of_a_copy_made_in_refedit() {
    let (mut s, reference, own) = custom_reference([-1.0, 1.0]);
    s.execute("refedit", &json!({"handle": reference})).unwrap();
    let shown = hatch(s.doc().unwrap()).0.hex();
    s.execute("copy", &json!({"handles": [shown], "from": [0, 0], "to": [40, 0]})).unwrap();
    assert_same_lines(&new_hatch_lines(&mut s), &own, "during the edit");
    s.execute("refclose", &json!({"save": true})).unwrap();
    let saved = block_hatches(&s, "B");
    assert_eq!(saved.len(), 2);
    for (h, xdata) in &saved {
        assert_same_lines(&h.pattern_lines, &own, "in the block");
        assert_eq!(*xdata, 0, "they define the pattern");
    }
}

/// A hatch drawn in a mirrored reference is mirrored into the block, which a later one passes over.
/// Exploding the reference gives its lines back.
#[test]
fn a_new_hatch_does_not_take_the_lines_refclose_mirrored() {
    let mut s = Session::empty();
    s.new_drawing(false);
    let line = s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap()["handles"][0].clone();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [line], "keep": "delete"})).unwrap();
    let reference = s.execute("insert", &json!({"name": "B", "at": [0, 0], "scale": [-1, 1]})).unwrap()["handle"].clone();
    s.execute("refedit", &json!({"handle": reference})).unwrap();
    let outline = s.execute("rectang", &json!({"p1": [0, 0], "p2": [10, 10]})).unwrap()["handle"].clone();
    s.execute("hatch", &json!({"handles": [outline], "associative": false, "pattern": "EXPLODE5541", "patternText": CUSTOM, "scale": 2})).unwrap();
    let own = hatch(s.doc().unwrap()).1.pattern_lines;
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert_eq!(block_hatches(&s, "B").len(), 1);
    assert_same_lines(&new_hatch_lines(&mut s), &own, "after REFCLOSE");
    s.execute("explode", &json!({"handles": [reference]})).unwrap();
    let (h, exploded) = hatch(s.doc().unwrap());
    assert_same_lines(&exploded.pattern_lines, &own, "exploded");
    assert!(s.doc().unwrap().entity(h).unwrap().common.xdata.is_empty(), "it defines the pattern again");
}

/// A hatch the block already held with changed lines is still passed over after an edit of it.
#[test]
fn refedit_keeps_the_mark_of_a_changed_hatch() {
    for at in [[-1.0, 1.0], [2.0, 1.0]] {
        let (mut s, reference, own) = custom_reference(at);
        s.execute("explode", &json!({"handles": [reference]})).unwrap();
        let h = hatch(s.doc().unwrap()).0.hex();
        s.execute("block", &json!({"name": "C", "base": [0, 0], "handles": [h], "keep": "delete"})).unwrap();
        let outer = s.execute("insert", &json!({"name": "C", "at": [0, 0], "scale": [1, -1]})).unwrap()["handle"].clone();
        s.execute("purge", &json!({})).unwrap();
        let before = block_hatches(&s, "C");
        s.execute("refedit", &json!({"handle": outer})).unwrap();
        let shown = hatch(s.doc().unwrap()).0.hex();
        s.execute("move", &json!({"handles": [shown], "from": [0, 0], "to": [3, 0]})).unwrap();
        assert_same_lines(&new_hatch_lines(&mut s), &own, &format!("{at:?} during the edit"));
        s.execute("refclose", &json!({"save": true})).unwrap();
        let after = block_hatches(&s, "C");
        assert_same_lines(&after[0].0.pattern_lines, &before[0].0.pattern_lines, "in the block");
        assert!(after[0].1 > 0 && after[0].1 == before[0].1, "the mark");
        assert_same_lines(&new_hatch_lines(&mut s), &own, &format!("{at:?} after REFCLOSE"));
    }
}

fn grip_mirror(s: &mut Session, h: Handle) {
    s.execute("grip.mirror", &json!({"handles": [h.hex()], "base": [0, 0], "to": [3, 10]})).unwrap();
}

/// Grip MIRROR reflects a hatch's lines, unlike MIRROR, and a second one gives them back.
#[test]
fn a_new_hatch_does_not_take_the_lines_grip_mirror_changed() {
    let mut s = hatched(false, &json!({"pattern": "EXPLODE5541", "patternText": CUSTOM, "scale": 2}));
    let (h, own) = hatch(s.doc().unwrap());
    grip_mirror(&mut s, h);
    assert_ne!(hatch(s.doc().unwrap()).1.pattern_lines, own.pattern_lines);
    assert_same_lines(&new_hatch_lines(&mut s), &own.pattern_lines, "mirrored");
    grip_mirror(&mut s, h);
    assert_same_lines(&hatch(s.doc().unwrap()).1.pattern_lines, &own.pattern_lines, "mirrored back");
    assert!(s.doc().unwrap().entity(h).unwrap().common.xdata.is_empty(), "it defines the pattern again");
}

/// An exploded mirrored hatch that grip MIRROR reflects back has the pattern's lines, so the next
/// mirrored reference changes them once more.
#[test]
fn a_grip_mirror_between_two_mirrored_references_keeps_the_mark_right() {
    let (mut s, reference, own) = custom_reference([-1.0, 1.0]);
    s.execute("explode", &json!({"handles": [reference]})).unwrap();
    let h = hatch(s.doc().unwrap()).0;
    grip_mirror(&mut s, h);
    assert_same_lines(&hatch(s.doc().unwrap()).1.pattern_lines, &own, "mirrored back");
    assert!(s.doc().unwrap().entity(h).unwrap().common.xdata.is_empty(), "it defines the pattern again");
    s.execute("block", &json!({"name": "C", "base": [0, 0], "handles": [h.hex()], "keep": "delete"})).unwrap();
    let outer = s.execute("insert", &json!({"name": "C", "at": [0, 0], "scale": [1, -1]})).unwrap()["handle"].clone();
    s.execute("explode", &json!({"handles": [outer]})).unwrap();
    assert_same_lines(&new_hatch_lines(&mut s), &own, "exploded again");
}

/// An associative array of the object `h`, mirrored.
fn mirrored_array(s: &mut Session, h: &Value) -> Value {
    let a = s.execute("arrayrect", &json!({"handles": [h], "cols": 2, "rows": 1, "colSpacing": 40, "base": [0, 0]})).unwrap()["handle"].clone();
    s.execute("mirror", &json!({"handles": [a], "p1": [0, 0], "p2": [0, 1], "erase": true})).unwrap();
    a
}

/// ARRAYEDIT Source shows the objects of a mirrored array mirrored, and ARRAYCLOSE takes them back.
#[test]
fn a_new_hatch_does_not_take_the_lines_of_a_mirrored_array_source() {
    let mut s = hatched(false, &json!({"pattern": "EXPLODE5541", "patternText": CUSTOM, "scale": 2}));
    let (h, own) = hatch(s.doc().unwrap());
    let a = mirrored_array(&mut s, &json!(h.hex()));
    s.execute("arrayedit", &json!({"handle": a, "source": {}})).unwrap();
    assert_ne!(hatch(s.doc().unwrap()).1.pattern_lines, own.pattern_lines);
    assert_same_lines(&new_hatch_lines(&mut s), &own.pattern_lines, "during the edit");
    s.execute("arrayclose", &json!({})).unwrap();
    assert_same_lines(&new_hatch_lines(&mut s), &own.pattern_lines, "after ARRAYCLOSE");
    s.execute("explode", &json!({"handles": [a]})).unwrap();
    assert_same_lines(&new_hatch_lines(&mut s), &own.pattern_lines, "exploded");
}

#[test]
fn a_new_hatch_does_not_take_the_lines_of_a_mirrored_array_replacement() {
    let mut s = hatched(false, &json!({"pattern": "EXPLODE5541", "patternText": CUSTOM, "scale": 2}));
    let (h, own) = hatch(s.doc().unwrap());
    let line = s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap()["handles"][0].clone();
    let a = mirrored_array(&mut s, &line);
    s.execute("arrayedit", &json!({"handle": a, "replace": {"handles": [h.hex()], "items": [[1, 0, 0]]}})).unwrap();
    if s.doc().unwrap().entity(h).is_some() {
        s.execute("erase", &json!({"handles": [h.hex()]})).unwrap();
    }
    assert_same_lines(&new_hatch_lines(&mut s), &own.pattern_lines, "a replaced item");
}

/// ARRAYCLOSE of a stretched array whose source kept its lines leaves the hatch the definition of its
/// pattern, here against another one loaded since. Lines changed during the edit stay marked.
#[test]
fn a_hatch_of_a_stretched_array_source_still_defines_its_pattern() {
    for (changed, name) in [(false, "ARRAY5546A"), (true, "ARRAY5546B")] {
        let mut s = hatched(false, &json!({"pattern": name, "patternText": CUSTOM.replace("EXPLODE5541", name), "scale": 2}));
        let (h, own) = hatch(s.doc().unwrap());
        let a = s.execute("arrayrect", &json!({"handles": [h.hex()], "cols": 2, "rows": 1, "colSpacing": 40, "base": [0, 0]})).unwrap();
        let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
        let stretch = |k: &mut EntityKind| {
            if let EntityKind::Insert(i) = k {
                i.scale.x = 2.0;
            }
        };
        s.doc_mut().unwrap().modify_entity(a, |e| stretch(&mut e.kind)).unwrap();
        s.execute("arrayedit", &json!({"handle": a.hex(), "source": {}})).unwrap();
        let (shown, lines) = hatch(s.doc().unwrap());
        assert_ne!(lines.pattern_lines, own.pattern_lines);
        if changed {
            s.execute("grip.mirror", &json!({"handles": [shown.hex()], "base": [0, 0], "to": [3, 10]})).unwrap();
        } else {
            s.execute("move", &json!({"handles": [shown.hex()], "delta": [3, 0]})).unwrap();
        }
        s.execute("arrayclose", &json!({})).unwrap();
        hatched(false, &json!({"pattern": name, "patternText": format!("*{name},Other\n0,0,0,0,3\n"), "scale": 2}));
        let lines = new_lines_of(&mut s, name);
        if changed {
            assert_eq!(lines.len(), 1, "the one loaded since");
        } else {
            assert_same_lines(&lines, &own.pattern_lines, "the source's own");
        }
    }
}
