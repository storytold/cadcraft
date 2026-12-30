//! Command-line behaviour of the SPLINE, POLYGON and CIRCLE prompt machines.

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_engine::Session;
use cadcraft_geom::{Vec2, Vec3};

fn last(s: &Session) -> EntityKind {
    s.doc().unwrap().model.iter().last().map(|e| e.kind.clone()).unwrap()
}

fn logged(s: &Session, text: &str) -> bool {
    s.log.iter().any(|l| l.contains(text))
}

#[test]
fn spline_close_makes_a_smooth_periodic_curve() {
    let mut s = Session::new();
    s.cmdline("spline 0,0 4,0 4,3 0,3 c").unwrap();
    assert!(s.running.is_none());
    let EntityKind::Spline(sp) = last(&s) else { panic!("no spline") };
    assert!(sp.closed && sp.is_periodic());
    assert_eq!(sp.fit.len(), 4, "the first point is not repeated");
    let (lo, hi) = sp.domain();
    assert!(sp.eval(lo).near(Vec2::ZERO, 1e-9) && sp.eval(hi).near(Vec2::ZERO, 1e-9));
    let h = 1e-6;
    let out = (sp.eval(lo + h) - sp.eval(lo)).normalized();
    let back = (sp.eval(hi) - sp.eval(hi - h)).normalized();
    assert!(out.near(back, 1e-4), "no corner at the seam");
}

#[test]
fn spline_rejects_text_and_switches_method() {
    let mut s = Session::new();
    s.cmdline("spline 0,0 5,5 10,0 xyz").unwrap();
    assert!(logged(&s, "Point or option keyword required."));
    s.cmdline("").unwrap();
    let EntityKind::Spline(sp) = last(&s) else { panic!("no spline") };
    assert_eq!(sp.fit, [Vec2::ZERO, Vec2::new(5.0, 5.0), Vec2::new(10.0, 0.0)], "no point was swallowed");

    // Method > CV switches to drawing by control vertices.
    s.cmdline("spline m cv 0,0 1,1 2,0 3,1").unwrap();
    s.cmdline("").unwrap();
    let EntityKind::Spline(sp) = last(&s) else { panic!("no spline") };
    assert!(sp.fit.is_empty() && sp.control.len() == 4);
}

#[test]
fn circle_radius_point_on_the_centre_is_refused() {
    for input in ["circle 2,3 2,3", "circle 2,3 d 2,3"] {
        let mut s = Session::new();
        s.cmdline(input).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 0, "{input}: no circle");
        assert!(logged(&s, "Value must be positive and nonzero."), "{input}: {:?}", s.log);
        assert!(s.running.is_some(), "{input}: still at the radius prompt");
        s.cmdline("4").unwrap();
        assert!(s.running.is_none(), "{input}: a positive value finishes");
        assert_eq!(s.doc().unwrap().model.len(), 1, "{input}: one circle");
        let want = if input.contains(" d ") { 2.0 } else { 4.0 };
        assert!(
            matches!(last(&s), EntityKind::Circle(c) if c.center.xy().near(Vec2::new(2.0, 3.0), 1e-9) && (c.radius - want).abs() < 1e-9),
            "{input}: the centre is kept"
        );
    }
}

/// The two lowest vertices of a closed polyline share their y (the bottom edge is horizontal).
fn bottom_y(k: &EntityKind) -> Option<f64> {
    let EntityKind::LwPolyline(p) = k else { return None };
    let mut ys: Vec<f64> = p.vertices.iter().map(|v| v.p.y).collect();
    ys.sort_by(f64::total_cmp);
    ((ys[0] - ys[1]).abs() < 1e-9).then_some(ys[0])
}

#[test]
fn polygon_typed_radius_has_a_horizontal_bottom_edge() {
    let mut s = Session::new();
    let pentagon = -2.0 * (std::f64::consts::PI / 5.0).cos();
    for (input, low) in
        [("polygon 6 0,0 i 2", -(3f64.sqrt())), ("polygon 6 0,0 c 2", -2.0), ("polygon 4 0,0 i 2", -(2f64.sqrt())), ("polygon 5 0,0 i 2", pentagon)]
    {
        s.cmdline(input).unwrap();
        let y = bottom_y(&last(&s));
        assert!(y.is_some_and(|y| (y - low).abs() < 1e-9), "{input}: bottom edge at {y:?}, want {low}");
    }
}

#[test]
fn polygon_edge_endpoints_must_differ() {
    let mut s = Session::new();
    s.cmdline("polygon 4 e 1,1 1,1").unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 0, "no polygon");
    assert!(logged(&s, "Edge endpoints must differ."), "{:?}", s.log);
    assert!(s.running.is_some(), "still at the second endpoint prompt");
    s.cmdline("3,1").unwrap();
    assert!(s.running.is_none(), "a distinct endpoint finishes");
    let EntityKind::LwPolyline(p) = last(&s) else { panic!("no polygon") };
    assert!(p.closed && p.vertices.len() == 4);
    assert!(p.vertices.iter().any(|v| v.p.near(Vec2::new(3.0, 1.0), 1e-9)), "the edge runs from 1,1 to 3,1");
}

#[test]
fn circle_center_prompt_rejects_garbage() {
    let mut s = Session::new();
    s.cmdline("circle d").unwrap();
    assert!(logged(&s, "Point or option keyword required."));
    assert!(s.running.is_some(), "still at the centre prompt");
    s.cmdline("0,0 5").unwrap();
    assert!(matches!(last(&s), EntityKind::Circle(c) if (c.radius - 5.0).abs() < 1e-9));
}

#[test]
fn polygon_radius_must_be_positive() {
    for input in ["polygon 4 0,0 i 0", "polygon 4 0,0 c 0", "polygon 5 0,0 i -5", "polygon 5 0,0 c -5", "polygon 4 0,0 i 0,0", "polygon 4 0,0 c 0,0"]
    {
        let mut s = Session::new();
        s.cmdline(input).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 0, "{input}: no polygon");
        assert!(logged(&s, "Value must be positive and nonzero."), "{input}: {:?}", s.log);
        assert!(s.running.is_some(), "{input}: still at the radius prompt");
        s.cmdline("2").unwrap();
        assert!(s.running.is_none(), "{input}: a positive radius finishes");
        assert_eq!(s.doc().unwrap().model.len(), 1, "{input}: one polygon");
        assert!(matches!(last(&s), EntityKind::LwPolyline(p) if p.closed), "{input}");
    }
}

/// The ends of the lines drawn, in order.
fn drawn_lines(s: &Session) -> Vec<(Vec2, Vec2)> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.xy(), l.b.xy())) } else { None }).collect()
}

/// Enter at LINE's first point starts where the last line or arc ended. After an arc the line is
/// tangent to it and only its length is asked.
#[test]
fn line_enter_continues_the_last_line_or_arc() {
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n\n").unwrap();
    s.script("LINE\n\n@0,5\n\n").unwrap();
    assert_eq!(drawn_lines(&s), [(at(0.0, 0.0), at(10.0, 0.0)), (at(10.0, 0.0), at(10.0, 5.0))]);

    // At its height too, which `@` keeps.
    let mut s = Session::new();
    s.script("LINE 0,0,5 10,0,5\n\nLINE\n\n@0,5\n\n").unwrap();
    let level = |e: &EntityKind| matches!(e, EntityKind::Line(l) if l.a.z == 5.0 && l.b.z == 5.0);
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| level(&e.kind)).count(), 2);

    // A vertical line's top end.
    let mut s = Session::new();
    s.script("LINE 0,0,0 10,0,0\n\nLINE 3,3,0 3,3,5\n\nLINE\n\n@0,5\n\n").unwrap();
    let EntityKind::Line(l) = last(&s) else { panic!("no line") };
    assert!((l.a.z, l.b.z) == (5.0, 5.0) && l.b.xy().near(at(3.0, 8.0), 1e-9), "{l:?}");

    // A half circle drawn clockwise from 0,0 over 5,5 to 10,0 leaves downwards.
    let mut s = Session::new();
    s.script("ARC 0,0 5,5 10,0\n").unwrap();
    s.script("LINE\n\n").unwrap();
    let shown = s.preview(at(13.0, 4.0));
    let Some(EntityKind::Line(l)) = shown.first().map(|e| &e.kind) else { panic!("no rubber band") };
    assert!(l.b.xy().near(at(10.0, -5.0), 1e-9), "{l:?}");
    s.script("3\n").unwrap();
    // Relative polar tracking measures from the segment drawn.
    assert!(s.last_segment.is_some_and(|(a, b)| a.near(at(10.0, 0.0), 1e-9) && b.near(at(10.0, -3.0), 1e-9)), "{:?}", s.last_segment);
    // Undo asks for the length again, and once more for the first point, where Enter finds the
    // same end; then points as usual.
    s.script("U\nU\n\n4\n@1,0\n\n").unwrap();
    let lines = drawn_lines(&s);
    let near = |a: Vec2, b: Vec2| a.near(b, 1e-9);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(near(lines[0].0, at(10.0, 0.0)) && near(lines[0].1, at(10.0, -4.0)) && near(lines[1].1, at(11.0, -4.0)), "{lines:?}");

    // A first point given after Undo is an ordinary one: the next point is asked, not a length.
    let mut s = Session::new();
    s.script("ARC 0,0 5,5 10,0\nLINE\n\nU\n20,0\n@1,0\n\n").unwrap();
    assert_eq!(drawn_lines(&s), [(at(20.0, 0.0), at(21.0, 0.0))]);

    let mut s = Session::new();
    s.script("LINE\n\n").unwrap();
    assert!(s.running.is_none() && logged(&s, "No line or arc to continue."));
}

/// A polyline's elevation runs along its normal: one facing down at elevation 5 lies at Z -5, and
/// the line continued from it starts there.
#[test]
fn line_enter_continues_a_polyline_at_its_world_height() {
    for (normal_z, height) in [(-1.0, -5.0), (1.0, 5.0)] {
        let mut s = Session::new();
        let made = s.execute("pline", &serde_json::json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let handle = Handle::parse_hex(made["handle"].as_str().unwrap()).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(handle, |e| {
                e.common.extrusion = Vec3::new(0.0, 0.0, normal_z);
                if let EntityKind::LwPolyline(p) = &mut e.kind {
                    p.elevation = 5.0;
                }
            })
            .unwrap();
        s.script("LINE\n\n@0,5\n\n").unwrap();
        let EntityKind::Line(l) = last(&s) else { panic!("no line") };
        assert_eq!((l.a.z, l.b.z), (height, height), "normal Z {normal_z}");
    }
}

/// The end Enter continued from belongs to the space it was found in: a program switching to
/// paper space while LINE waits ends LINE instead of drawing from a model-space point.
#[test]
fn line_continuation_ends_when_the_space_changes() {
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n\n").unwrap();
    s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    let vp = s.execute("mview", &serde_json::json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    s.execute("mspace", &serde_json::json!({ "handle": vp["viewports"][0] })).unwrap();
    s.script("LINE\n\n").unwrap();
    assert!(s.running.is_some(), "continues from the model-space line");
    s.execute("pspace", &serde_json::json!({})).unwrap();
    let paper = cadcraft_doc::Space::Paper("Layout1".into());
    let before = s.doc().unwrap().space(&paper).unwrap().iter().count();
    s.script("10,5\n").unwrap();
    assert!(s.running.is_none(), "LINE ends");
    assert_eq!(s.doc().unwrap().space(&paper).unwrap().iter().count(), before, "nothing drawn in paper space");
    assert_eq!(drawn_lines(&s).len(), 1);
}

/// A command that takes one object or point after another goes on in the space shown, once it is done
/// with those of the other space (#5072).
#[test]
fn a_command_between_two_steps_goes_on_when_the_space_changes() {
    let paper = cadcraft_doc::Space::Paper("Layout1".into());
    // What is done on the Model tab, then on the layout; each space has the same two lines.
    for (model, layout) in [
        ("LENGTHEN DE 1 9,0", "9,0\n"),
        ("TRIM 9,0", "9,0\n"),
        ("OFFSET 1 5,0 5,1", "5,0 5,1\n"),
        ("FILLET R 1 M 3,0 8,-3", "3,0 8,-3\n"),
        ("XLINE O 1 5,0 5,1", "5,0 5,1\n"),
        ("DONUT 1 2 1,1", "1,1\n"),
        // Undo takes the only point back.
        ("LINE 1,1 U", "1,1 2,2\n"),
        ("PLINE 1,1 U", "1,1 2,2\n"),
        ("3DPOLY 1,1 U", "1,1 2,2\n"),
        // Enter drops the modifier with the point it kept.
        ("LINE M2P 5,5\n", "1,1 2,2\n"),
    ] {
        let mut s = Session::new();
        s.script("LINE 0,0 10,0\n\nLINE 8,-5 8,5\n\n").unwrap();
        s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
        s.script("LINE 0,0 10,0\n\nLINE 8,-5 8,5\n\n").unwrap();
        let on_paper = |s: &Session| s.doc().unwrap().space(&paper).unwrap().iter().map(|e| e.kind.clone()).collect::<Vec<_>>();
        let before = on_paper(&s);
        s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
        s.script(&format!("{model}\n")).unwrap();
        s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
        s.script(layout).unwrap();
        assert!(s.running.is_some(), "{model}: goes on");
        assert_ne!(on_paper(&s), before, "{model}: worked on the layout");
    }

    // LENGTHEN's dynamic mode keeps the object it asks a new end for.
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n\nLENGTHEN\n\n9,0\n").unwrap();
    s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    s.script("20,0\n").unwrap();
    assert!(s.running.is_none());

    // TEXTEDIT, one text on each tab.
    let mut s = Session::new();
    s.execute("text", &serde_json::json!({ "at": [0, 0], "height": 1, "text": "MODEL" })).unwrap();
    s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    s.execute("text", &serde_json::json!({ "at": [0, 0], "height": 1, "text": "SHEET" })).unwrap();
    s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
    s.script("TEXTEDIT 0.4,0.5\nONE\n").unwrap();
    s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    s.script("0.4,0.5\nTWO\n\n").unwrap();
    let texts: Vec<_> = [&cadcraft_doc::Space::Model, &paper]
        .into_iter()
        .flat_map(|sp| s.doc().unwrap().space(sp).unwrap().iter().map(|e| e.kind.clone()).collect::<Vec<_>>())
        .filter_map(|k| if let EntityKind::Text(t) = k { Some(t.value) } else { None })
        .collect();
    assert_eq!(texts, ["ONE", "TWO"]);
}

/// A command that draws only when it ends goes on in the space shown too, once it keeps no point.
#[test]
fn a_command_that_draws_at_its_end_goes_on_when_the_space_changes() {
    let paper = cadcraft_doc::Space::Paper("Layout1".into());
    for (model, layout) in [("MLINE 1,1 U", "1,1 2,2 3,3\n\n"), ("BOUNDARY 5,5", "5,5\n\n")] {
        let mut s = Session::new();
        s.script("RECTANG 0,0 10,10\n").unwrap();
        s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
        s.script("RECTANG 0,0 10,10\n").unwrap();
        s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
        s.script(&format!("{model}\n")).unwrap();
        s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
        s.script(layout).unwrap();
        assert_eq!(s.doc().unwrap().space(&paper).unwrap().iter().count(), 2, "{model}: drew on the layout");
    }
}

/// An object selected before the command, or at its prompt, is not worked on by a point of another
/// space.
#[test]
fn a_command_with_a_selected_object_ends_when_the_space_changes() {
    let dim = |s: &mut Session| s.script("DIMLINEAR 0,0 10,0 5,5\n").unwrap();
    let line = |s: &mut Session| s.script("LINE 0,0 10,0\n\n").unwrap();
    for (draw, preselect, begun, next) in
        [(&line as &dyn Fn(&mut Session), true, "OFFSET 1\n", "5,5\n"), (&dim, true, "DIMTEDIT\n", "9,9\n"), (&dim, false, "DIMTEDIT L\n", "9,9\n")]
    {
        let mut s = Session::new();
        draw(&mut s);
        if preselect {
            let h = s.doc().unwrap().model.iter().next().unwrap().handle;
            s.set_selection(vec![h]);
        }
        let objects = |s: &Session| -> Vec<_> {
            let d = s.doc().unwrap();
            d.space(&cadcraft_doc::Space::Model)
                .into_iter()
                .chain(d.space(&cadcraft_doc::Space::Paper("Layout1".into())))
                .flat_map(|e| e.iter().map(|e| e.kind.clone()))
                .collect()
        };
        s.script(begun).unwrap();
        let before = objects(&s);
        s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
        s.script(next).unwrap();
        assert!(s.running.is_none(), "{begun}: ends");
        assert_eq!(objects(&s), before, "{begun}: changed or added an object");
    }
}

/// Objects a command keeps from a selection, picked or named by a keyword, lie in the space they were
/// selected in: what it asks next, a number or Enter included, is not for the objects of another one.
#[test]
fn a_command_with_selected_objects_ends_when_the_space_changes() {
    let layout = |name: &str| serde_json::json!({ "name": name });
    let table = serde_json::json!({ "at": [0, 20], "cells": [["1", ""], ["2", ""]], "rowHeight": 1.0, "colWidth": 3.0 });
    let kinds = |s: &Session| -> Vec<EntityKind> {
        let d = s.doc().unwrap();
        [cadcraft_doc::Space::Model, cadcraft_doc::Space::Paper("Layout1".into()), cadcraft_doc::Space::Paper("Layout2".into())]
            .iter()
            .filter_map(|sp| d.space(sp))
            .flat_map(|st| st.iter().map(|e| e.kind.clone()).collect::<Vec<_>>())
            .collect()
    };
    let out = std::env::temp_dir().join(format!("cadcraft-5111-{}", std::process::id())).join("table.csv");
    let out = out.to_str().unwrap().to_string();
    // What is drawn first, how the command starts and keeps its objects, and what is typed on Layout1.
    for (draw, begun, next) in [
        ("LINE 0,0 10,0\n\n", "STRETCH ALL\n\n", "5,5"),
        ("RECTANG 0,0 10,10\n", "HATCH S 5,0\n", ""),
        ("", "TABLE.BREAK 1,19.5\n", "5"),
        ("", "TABLEEXPORT 1,19.5\n", out.as_str()),
    ] {
        let mut s = Session::new();
        s.script(draw).unwrap();
        if begun.contains("TABLE") {
            s.execute("table", &table).unwrap();
        }
        s.script(begun).unwrap();
        assert!(s.running.is_some(), "{begun}: waits");
        let before = kinds(&s);
        s.execute("layout.set", &layout("Layout1")).unwrap();
        s.cmdline(next).unwrap();
        assert!(s.running.is_none(), "{begun}: ends");
        assert_eq!(kinds(&s), before, "{begun}: changed or added an object");
    }
    assert!(!std::path::Path::new(&out).exists(), "nothing exported");

    // A viewport selected before VPCLIP belongs to its layout.
    let mut s = Session::new();
    s.execute("layout.set", &layout("Layout1")).unwrap();
    let vp = s.execute("mview", &serde_json::json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    s.set_selection(vec![Handle::parse_hex(vp["viewports"][0].as_str().unwrap()).unwrap()]);
    s.script("VPCLIP\n").unwrap();
    assert!(s.running.is_some(), "VPCLIP waits");
    s.execute("layout.set", &layout("Layout2")).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "VPCLIP ends");
}

/// A finished area waits for a height that is typed: the space it was measured in does not matter.
/// The first point of a height given by two points does.
#[test]
fn a_volume_height_is_taken_when_the_space_changes() {
    let layout = serde_json::json!({ "name": "Layout1" });
    let volumes = |s: &Session| s.log.iter().filter(|l| l.contains("Volume = ")).count();
    let mut s = Session::new();
    s.script("MEASUREGEOM V 0,0 10,0 10,10 0,10\n\n").unwrap();
    assert!(s.running.is_some());
    s.execute("layout.set", &layout).unwrap();
    s.cmdline("2").unwrap();
    assert!(s.running.is_none() && volumes(&s) == 1, "{:?}", s.log);

    let mut s = Session::new();
    s.script("MEASUREGEOM V 0,0 10,0 10,10 0,10\n\n0,0\n").unwrap();
    s.execute("layout.set", &layout).unwrap();
    s.cmdline("5,5").unwrap();
    assert!(s.running.is_none() && volumes(&s) == 0, "{:?}", s.log);
}

/// The pattern origin given with a point is kept when another mode is chosen and "Use current" brings it back.
#[test]
fn a_hatch_origin_brought_back_belongs_to_its_space() {
    let mut s = Session::new();
    for line in ["hatch", "o", "1,1", "o", "c", "o", "u"] {
        s.cmdline(line).unwrap();
    }
    s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
    s.cmdline("5,5").unwrap();
    assert!(s.running.is_none(), "HATCH ends");
}

/// A DVIEW that ends in the Block Editor opened over its drawing puts the viewport's twist step on
/// that drawing's undo list, not on the editor's.
#[test]
fn a_dview_ended_in_the_block_editor_keeps_its_undo_step_in_the_drawing() {
    for ending in ["", "\n"] {
        let mut s = Session::new();
        s.execute("layout.set", &serde_json::json!({ "name": "Layout1" })).unwrap();
        let vp = s.execute("mview", &serde_json::json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
        s.execute("mspace", &serde_json::json!({ "handle": vp["viewports"][0] })).unwrap();
        for line in ["dview", "", "tw", "30", "pa", "0,0"] {
            s.cmdline(line).unwrap();
        }
        let steps = s.state().unwrap().undo.len();
        s.execute("bedit", &serde_json::json!({ "name": "<Current Drawing>" })).unwrap();
        s.script(ending).unwrap();
        if ending.is_empty() {
            s.cancel();
        }
        assert!(s.running.is_none());
        assert!(s.state().unwrap().undo.is_empty(), "{ending:?}: no step in the editor");
        s.execute("bclose", &serde_json::json!({ "save": false })).unwrap();
        let undo = &s.state().unwrap().undo;
        assert_eq!(undo.len(), steps + 1, "{ending:?}: the twist is a step of the drawing");
        assert_eq!(undo.last().map(|u| u.label.as_str()), Some("DView"));
    }
}

/// A block save that is refused changes nothing: the command that waits keeps its one undo step.
#[test]
fn a_refused_block_save_leaves_the_undo_of_a_waiting_command_alone() {
    let mut s = Session::new();
    s.script("LINE 0,5 10,5\n\n").unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
    s.execute("block", &serde_json::json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "retain" })).unwrap();
    s.script("LINE 0,0 10,0\n").unwrap();
    s.execute("bedit", &serde_json::json!({ "name": "B" })).unwrap();
    // A block can't contain a reference to itself.
    s.execute("insert", &serde_json::json!({ "name": "B", "at": [0, 0] })).unwrap();
    s.execute("bsave", &serde_json::json!({})).unwrap_err();
    s.execute("bclose", &serde_json::json!({ "save": false })).unwrap();
    s.script("20,0\n").unwrap();
    s.cancel();
    assert_eq!(drawn_lines(&s).len(), 3);
    s.execute("undo", &serde_json::json!({})).unwrap();
    assert_eq!(drawn_lines(&s).len(), 1, "Undo takes back everything LINE drew in one step");
}

/// A command goes on too once a pick was used or found nothing, or Undo took back its point.
#[test]
fn a_command_that_keeps_no_pick_goes_on_when_the_space_changes() {
    let show = |s: &mut Session, name: &str| s.execute("layout.set", &serde_json::json!({ "name": name })).unwrap();
    let frozen = |s: &Session, name: &str| {
        let d = s.doc().unwrap();
        let sheet = d.space(&cadcraft_doc::Space::Paper(name.into())).unwrap();
        sheet.iter().any(|e| matches!(&e.kind, EntityKind::Viewport(v) if !v.frozen_layers.is_empty()))
    };
    let mut s = Session::new();
    s.execute("layer.new", &serde_json::json!({ "name": "Hidden" })).unwrap();
    for name in ["Layout2", "Layout1"] {
        show(&mut s, name);
        s.execute("mview", &serde_json::json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    }
    s.script("VPLAYER F Hidden S 50,50\n\n").unwrap();
    assert!(frozen(&s, "Layout1") && !frozen(&s, "Layout2"));
    show(&mut s, "Layout2");
    s.script("F Hidden S 50,50\n\n").unwrap();
    assert!(s.running.is_some() && frozen(&s, "Layout2"), "VPLAYER goes on");
    // A viewport picked and not used yet belongs to its layout.
    s.script("T Hidden S 50,50\n").unwrap();
    show(&mut s, "Layout1");
    s.script("\n").unwrap();
    assert!(s.running.is_none() && frozen(&s, "Layout1") && frozen(&s, "Layout2"), "VPLAYER ends");

    for begun in [
        "TABLEDIT 900,900\n",
        "TABLEEXPORT 900,900\n",
        "VPCLIP 900,900\n",
        "MVIEW O 900,900\n",
        "MVIEW OFF 900,900\n",
        "MVIEW P 900,900 U\n",
        "HATCH 900,900\n",
        "AREA 900,900 U\n",
        "STRETCH 900,900 U\n",
        "DIMRADIUS 900,900\n",
        "DIMANGULAR 900,900\n",
        "DIMARC 900,900\n",
        "DIMJOGGED 900,900\n",
        "BREAK 900,900\n",
        "BREAKATPOINT 900,900\n",
        "ANGLE.MEASURE 900,900\n",
        "RADIUS.MEASURE 900,900\n",
        "PARALLEL.CHECK 900,900\n",
        "GCPARALLEL 900,900\n",
        "GEOMCONSTRAINT Parallel 900,900\n",
        "DCALIGNED 900,900\n",
        "MEASUREGEOM Radius 900,900\n",
        "MEASUREGEOM Angle 900,900\n",
        "DIMLINEAR\n\n900,900\n",
        "DIMALIGNED Multiple 500,500 510,500 505,505\n",
        "HATCHPICK Points 900,900\n",
    ] {
        show(&mut s, "Layout1");
        s.script(begun).unwrap();
        show(&mut s, "Layout2");
        s.script("901,901\n").unwrap();
        assert!(s.running.is_some(), "{begun}: goes on");
        s.cancel();
    }
    for begun in ["MVIEW OFF 50,50\n", "MVIEW P 900,900\n", "MEASUREGEOM ARea 900,900\n", "DIMLINEAR 900,900\n", "HATCHPICK TileRect 900,900\n"] {
        show(&mut s, "Layout1");
        s.script(begun).unwrap();
        show(&mut s, "Layout2");
        s.script("901,901\n").unwrap();
        assert!(s.running.is_none(), "{begun}: ends");
    }
}

/// The Block Editor opened and closed while LINE waits brings LINE's drawing back: it goes on, and
/// what it drew is its own undo step.
#[test]
fn a_command_goes_on_after_the_block_editor_closes_on_its_drawing() {
    for (next, drawn) in [("20,0\n\n", 3), ("", 2)] {
        let mut s = Session::new();
        s.script("LINE 0,5 10,5\n\n").unwrap();
        let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
        s.execute("block", &serde_json::json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "retain" })).unwrap();
        s.script("LINE 0,0 10,0\n").unwrap();
        s.execute("bedit", &serde_json::json!({ "name": "B" })).unwrap();
        s.execute("bclose", &serde_json::json!({ "save": false })).unwrap();
        s.script(next).unwrap();
        s.cancel();
        assert_eq!(drawn_lines(&s).len(), drawn);
        s.execute("undo", &serde_json::json!({})).unwrap();
        assert_eq!(drawn_lines(&s).len(), 1, "Undo takes back what LINE drew");
        assert!(s.doc().unwrap().block("B").is_some(), "and nothing older");
    }
}

/// LINE ended while the Block Editor is open keeps its undo step on the drawing it drew in.
#[test]
fn a_command_ended_in_the_block_editor_keeps_its_undo_step_in_the_drawing() {
    for inside in ["10,0\n", "20,0\n", "\n", ""] {
        let mut s = Session::new();
        s.script("LINE 0,5 10,5\n\n").unwrap();
        let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
        s.execute("block", &serde_json::json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "retain" })).unwrap();
        s.script("LINE 0,0 10,0\n").unwrap();
        s.execute("bedit", &serde_json::json!({ "name": "B" })).unwrap();
        s.script(inside).unwrap();
        s.cancel();
        assert!(s.state().unwrap().undo.is_empty(), "{inside:?}: no step in the editor");
        s.execute("bclose", &serde_json::json!({ "save": false })).unwrap();
        assert_eq!(drawn_lines(&s).len(), 2);
        s.execute("undo", &serde_json::json!({})).unwrap();
        assert_eq!(drawn_lines(&s).len(), 1, "{inside:?}: Undo takes back what LINE drew");
        assert!(s.doc().unwrap().block("B").is_some(), "{inside:?}: and nothing older");
    }
}

/// What is drawn in the editor of `<Current Drawing>`, which opens on the drawing itself, stays out
/// of that drawing's undo list when a command that has changed nothing waits behind it.
#[test]
fn an_edit_discarded_in_the_block_editor_does_not_come_back_with_undo() {
    for redone in [false, true] {
        let mut s = Session::new();
        let edit = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).map(|_| ()).unwrap();
        s.script("LINE 0,5 10,5\n\n").unwrap();
        s.script("STRETCH\n").unwrap();
        edit(&mut s, "bedit", serde_json::json!({ "name": "<Current Drawing>" }));
        edit(&mut s, "circle", serde_json::json!({ "center": [5, 5], "radius": 1 }));
        if redone {
            s.undo().unwrap();
            s.redo().unwrap();
        }
        s.cancel();
        edit(&mut s, "bclose", serde_json::json!({ "save": false }));
        edit(&mut s, "undo", serde_json::json!({}));
        assert_eq!(s.doc().unwrap().model.len(), 0, "redone: {redone}: Undo takes back LINE, and the circle stays away");
    }
}

/// A block saved while LINE waits is a step of its own on the drawing: Undo takes back the save and
/// what LINE drew one at a time, last first, however LINE ends.
#[test]
fn a_block_saved_while_a_command_waits_is_its_own_undo_step() {
    let edit = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).map(|_| ()).unwrap();
    // How the block is saved, and how LINE ends: in the editor opened again, in the same editor or
    // back in the drawing, there with one more segment.
    for save in ["bsave", "bclose"] {
        for end in ["reopened", "same", "drawing", "segment"] {
            let case = format!("{save}, {end}");
            let mut s = Session::new();
            s.script("LINE 0,5 10,5\n\n").unwrap();
            let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
            edit(&mut s, "block", serde_json::json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "retain" }));
            s.script("LINE 0,0 10,0\n").unwrap();
            edit(&mut s, "bedit", serde_json::json!({ "name": "B" }));
            edit(&mut s, "circle", serde_json::json!({ "center": [5, 5], "radius": 1 }));
            assert_eq!(s.state().unwrap().undo.len(), 1, "{case}: only CIRCLE is a step in the editor");
            if save == "bsave" {
                edit(&mut s, "bsave", serde_json::json!({}));
                if end == "same" {
                    s.cancel();
                }
            }
            edit(&mut s, "bclose", serde_json::json!({ "save": true }));
            if end == "reopened" {
                edit(&mut s, "bedit", serde_json::json!({ "name": "B" }));
                s.cancel();
                edit(&mut s, "bclose", serde_json::json!({ "save": false }));
            }
            if end == "segment" {
                s.script("20,0\n").unwrap();
            }
            s.cancel();
            // The lines in the drawing and the objects in the block.
            let now = |s: &Session| (drawn_lines(s).len(), s.doc().unwrap().block("B").map_or(0, |b| b.entities.iter().count()));
            if end == "segment" {
                assert_eq!(now(&s), (3, 2), "{case}");
                edit(&mut s, "undo", serde_json::json!({}));
            }
            assert_eq!(now(&s), (2, 2), "{case}");
            edit(&mut s, "undo", serde_json::json!({}));
            assert_eq!(now(&s), (2, 1), "{case}: Undo takes back the save");
            edit(&mut s, "undo", serde_json::json!({}));
            assert_eq!(now(&s), (1, 1), "{case}: then what LINE drew");
        }
    }
}

/// A selection made in the Block Editor is not put back in the drawing behind it, which has the
/// same handles.
#[test]
fn a_command_left_in_the_block_editor_does_not_select_in_the_drawing() {
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n\n").unwrap();
    s.execute("bedit", &serde_json::json!({ "name": "<Current Drawing>" })).unwrap();
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.set_selection(vec![h]);
    s.script("CIRCLE 5,5\n").unwrap();
    s.execute("bclose", &serde_json::json!({ "save": false })).unwrap();
    s.script("10\n").unwrap();
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().model.iter().any(|e| e.handle == h));
    assert!(s.state().unwrap().selection.is_empty());
}

/// A routine paused for a point stops when the space change ends its command, as with Esc. One that
/// ends a transparent command of the user's leaves the routine waiting.
#[test]
fn a_paused_routine_stops_when_the_space_change_ends_its_command() {
    use cadcraft_engine::lisp::value::Value;
    let layout = serde_json::json!({ "name": "Layout1" });
    let mut s = Session::new();
    s.cmdline("(progn (command \"_.LINE\" pause pause \"\") (setq after 1))").unwrap();
    s.cmdline("0,0").unwrap();
    s.execute("layout.set", &layout).unwrap();
    s.cmdline("5,5").unwrap();
    assert!(s.running.is_none());
    assert!(matches!(s.lisp_var("after"), Value::Nil), "the forms after the command did not run");

    let mut s = Session::new();
    s.cmdline("(progn (command \"_.LINE\" pause \"5,5\" \"\") (setq after 1))").unwrap();
    s.script("'ZOOM W 0,0\n").unwrap();
    s.execute("layout.set", &layout).unwrap();
    s.cmdline("9,9").unwrap();
    assert!(s.running.as_ref().is_some_and(|r| r.id == "line"), "ZOOM ended, LINE waits");
    s.cmdline("1,1").unwrap();
    assert!(s.running.is_none());
    assert!(!matches!(s.lisp_var("after"), Value::Nil), "the routine went on");
}

/// A command left in the Block Editor ends without touching the Undo and Redo of the drawing.
#[test]
fn a_command_left_in_the_block_editor_keeps_the_drawings_undo() {
    for (begun, next) in [("CIRCLE 5,5\n", "10\n"), ("LINE M2P 5,5\n", "10,10\n")] {
        let mut s = Session::new();
        s.script("LINE 0,0 10,0\n\n").unwrap();
        let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
        s.execute("block", &serde_json::json!({ "name": "B", "base": [0, 0], "handles": [h], "keep": "retain" })).unwrap();
        s.script("CIRCLE 50,50 1\n").unwrap();
        s.execute("undo", &serde_json::json!({})).unwrap();
        let lines = |s: &Session| s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>();
        let before = lines(&s);
        s.execute("bedit", &serde_json::json!({ "name": "B" })).unwrap();
        s.script(begun).unwrap();
        s.execute("bclose", &serde_json::json!({ "save": false })).unwrap();
        s.script(next).unwrap();
        assert!(s.running.is_none());
        assert_eq!(lines(&s), before);
        s.execute("redo", &serde_json::json!({})).unwrap();
        assert_eq!(lines(&s).len(), before.len() + 1, "the circle undone before comes back");
    }
}

/// A command given a point on the Model tab ends at its next input on a layout: nothing is drawn or
/// moved by a point of the other space (#5072). Going back to the Model tab first, it carries on.
#[test]
fn a_command_with_a_point_ends_when_the_space_changes() {
    let show = |s: &mut Session, name: &str| s.execute("layout.set", &serde_json::json!({ "name": name })).unwrap();
    let paper = cadcraft_doc::Space::Paper("Layout1".into());
    for (begun, next) in [
        ("LINE 5,5", "50,50\n"),
        ("LINE 5,5 6,6 7,5", "C\n"),
        ("PLINE 5,5", "50,50\n"),
        ("CIRCLE 5,5", "10\n"),
        ("RECTANG 5,5", "50,50\n"),
        ("MOVE L  5,5", "50,50\n"),
        ("AREA 5,5", "50,50\n"),
        ("HATCH O 5,5", "50,50\n"),
        ("STRETCH 50,50", "-5,-5\n"),
        ("BREAK 5,0", "8,0\n"),
        ("DIMANGULAR 5,0", "50,50\n"),
        ("PARALLEL.CHECK 5,0", "50,50\n"),
        ("GCPARALLEL 5,0", "50,50\n"),
        // The point a modifier keeps is one of the command's too.
        ("LINE M2P 5,5", "50,50\n"),
        ("LINE FROM 5,5", "@50,50\n"),
        ("LINE .X 5,5", "50,50\n"),
        ("LINE TK 5,5", "50,50\n"),
        ("LINE TK 5,5", "\n"),
        ("LINE TT 5,5", "50,50\n"),
        ("LINE TT 5,5", "\n"),
        // An angle override measured from the point does not move it to this space.
        ("LINE 5,5", "<0\n50,50\n"),
        ("CIRCLE 5,5", "<0\n10\n"),
        // Nor is a distance measured from it here.
        ("LINE <0", "5\n"),
    ] {
        let mut s = Session::new();
        s.script("LINE 0,0 10,0\n\n").unwrap();
        s.script(&format!("{begun}\n")).unwrap();
        assert!(s.running.is_some(), "{begun}: waits");
        let model: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
        show(&mut s, "Layout1");
        assert!(s.preview(cadcraft_geom::Vec2::new(50.0, 50.0)).is_empty(), "{begun}: a preview from the other space");
        assert!(s.drag(cadcraft_geom::Vec2::new(50.0, 50.0)).is_none(), "{begun}: dragged from the other space");
        s.script(next).unwrap();
        assert!(s.running.is_none(), "{begun}: ends");
        assert_eq!(s.doc().unwrap().space(&paper).unwrap().iter().count(), 0, "{begun}: drew on the layout");
        assert_eq!(s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(), model, "{begun}: changed the model");
    }

    let mut s = Session::new();
    s.script("LINE 5,5\n").unwrap();
    show(&mut s, "Layout1");
    show(&mut s, "Model");
    s.script("50,50\n\n").unwrap();
    assert_eq!(drawn_lines(&s).len(), 1, "back in the space of its point, LINE goes on");

    // A new name for the layout is not another space, also while a transparent command waits.
    for (during, after) in [("", ""), ("'ZOOM W 0,0\n", "9,9\n")] {
        let mut s = Session::new();
        show(&mut s, "Layout1");
        s.script(&format!("LINE 1,1\n{during}")).unwrap();
        s.execute("layout.rename", &serde_json::json!({ "from": "Layout1", "to": "Plan" })).unwrap();
        s.script(&format!("{after}5,1 5,5\n\n")).unwrap();
        let plan = cadcraft_doc::Space::Paper("Plan".into());
        assert_eq!(s.doc().unwrap().space(&plan).unwrap().iter().count(), 2, "{during:?}: LINE goes on");
    }

    // With no point given yet, the command goes on in the space shown.
    let mut s = Session::new();
    s.script("LINE\n").unwrap();
    show(&mut s, "Layout1");
    s.script("0,0 5,5\n\n").unwrap();
    assert_eq!(s.doc().unwrap().space(&paper).unwrap().iter().count(), 1);
}

/// The Block Editor shows another drawing as model space: a LINE continued before it opens or
/// closes ends instead of drawing there.
#[test]
fn line_continuation_ends_when_the_block_editor_swaps_the_drawing() {
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n\nLINE\n\n").unwrap();
    s.execute("bedit", &serde_json::json!({ "name": "K", "create": true })).unwrap();
    s.script("10,5\n").unwrap();
    assert!(s.running.is_none(), "LINE ends");
    assert_eq!(drawn_lines(&s), [], "nothing drawn in the block");

    s.script("LINE 0,0 0,10\n\nLINE\n\n").unwrap();
    s.execute("bclose", &serde_json::json!({ "save": false })).unwrap();
    s.script("10,5\n").unwrap();
    assert!(s.running.is_none(), "LINE ends");
    assert_eq!(drawn_lines(&s).len(), 1, "only the line the drawing had");
}
