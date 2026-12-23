//! Stored measurements and the lengths and angles drawn from definition points.
use super::*;
use cadcraft_engine::doc::{DimKind, Space};

fn measured(dm: &Dimension, expected: f64) {
    let g = cadcraft_render::dimension_geometry(dm, &Default::default(), 1.);
    assert!(
        (dm.measurement - expected).abs() < 1e-6 && (g.measurement - expected).abs() < 1e-6,
        "expected {expected}, stored {}, drawn {} ({})",
        dm.measurement,
        g.measurement,
        g.value
    );
}

fn on_arc(s: &mut Session, sweep: f64, command: &str) -> (Handle, Handle) {
    let a = handle(&s.execute("arc", &json!({"center":[0,0],"radius":10,"start":0,"end":sweep})).unwrap()["handle"]);
    let at = if sweep == 90. { [12, 12] } else { [-12, 12] };
    let d = handle(&s.execute(command, &json!({"handle":a.hex(),"arc":a.hex(),"at":at})).unwrap()["handle"]);
    (a, d)
}

fn linked_length(s: &Session, a: Handle, d: Handle, length: f64) {
    let dm = dimension(s, d);
    assert!(matches!(dm.kind, DimKind::ArcLength));
    measured(dm, length);
    for (name, point, snap) in [("p13", dm.p13, AssocSnap::Start), ("p14", dm.p14, AssocSnap::End), ("p15", dm.p15, AssocSnap::Center)] {
        let link = dm.assoc.iter().find(|l| l.point == name).unwrap();
        assert_eq!((link.handle, &link.snap), (a, &snap));
        let p = cadcraft_engine::assoc::snap_point(s.doc().unwrap(), link).unwrap();
        assert!(point.xy().near(p, 1e-6));
    }
}

fn reflect_length(copy: bool, grip: bool, arc_only: bool) {
    for sweep in [90_f64, 250.] {
        let length = 10. * sweep.to_radians();
        let mut s = Session::new();
        let (a, d) = on_arc(&mut s, sweep, "dimarc");
        linked_length(&s, a, d, length);
        let (ma, md) = if arc_only {
            mirror(&mut s, &[a], false);
            (a, d)
        } else if grip {
            let r = s.execute("grip.mirror", &json!({"handles":[a.hex(),d.hex()],"base":[0,0],"to":[0,1],"copy":copy})).unwrap();
            (handle(&r["handles"][0]), handle(&r["handles"][1]))
        } else {
            let out = mirror(&mut s, &[d, a], copy);
            (out[1], out[0])
        };
        linked_length(&s, ma, md, length);
        s.undo().unwrap();
        linked_length(&s, a, d, length);
        s.redo().unwrap();
        linked_length(&s, ma, md, length);
        shift(&mut s, ma);
        linked_length(&s, ma, md, length);
        if copy {
            linked_length(&s, a, d, length);
        }
    }
}

fn reflect_single_link(slot: &str, on_line: bool, diagonal: bool) {
    // Keep the line's start off the mirror axis even for p14.
    let sweep: f64 = if diagonal || slot == "p13" { 90. } else { 250. };
    let length = 10. * sweep.to_radians();
    for copy in [true, false] {
        let mut s = Session::new();
        let (arc, d) = on_arc(&mut s, sweep, "dimarc");
        let dm = dimension(&s, d);
        let (point, exchanged, arc_snap) = if slot == "p13" { (dm.p13, "p14", AssocSnap::End) } else { (dm.p14, "p13", AssocSnap::Start) };
        let source = if on_line { handle(&s.execute("line", &json!({"points":[[point.x,point.y],[30,40]]})).unwrap()["handles"][0]) } else { arc };
        s.doc_mut()
            .unwrap()
            .modify_entity(d, |e| {
                let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
                dm.assoc.retain(|a| a.point == slot);
                if on_line {
                    dm.assoc[0].handle = source;
                    dm.assoc[0].snap = AssocSnap::Start;
                }
            })
            .unwrap();
        let out = if diagonal {
            let r = s.execute("mirror", &json!({"handles":[source.hex(),d.hex()],"p1":[0,0],"p2":[1,1],"erase":!copy})).unwrap();
            r["handles"].as_array().unwrap().iter().map(handle).collect()
        } else {
            mirror(&mut s, &[source, d], copy)
        };
        let snap = if on_line { AssocSnap::Start } else { arc_snap };
        let check = |s: &Session, expected: Vec2| {
            let dm = dimension(s, out[1]);
            measured(dm, length);
            assert_eq!(dm.assoc.len(), 1, "{slot} copy={copy}");
            let link = &dm.assoc[0];
            assert_eq!((link.point.as_str(), link.handle, &link.snap), (exchanged, out[0], &snap));
            let p = if exchanged == "p13" { dm.p13 } else { dm.p14 };
            assert!(p.xy().near(expected, 1e-6), "{p:?} vs {expected:?}");
        };
        let reflected = if diagonal { Vec2::new(point.y, point.x) } else { Vec2::new(-point.x, point.y) };
        check(&s, reflected);
        shift(&mut s, out[0]);
        check(&s, reflected + Vec2::new(3., 4.));
        if copy {
            let original = dimension(&s, d);
            assert_eq!(original.assoc[0].point, slot);
            assert_eq!(original.assoc[0].handle, source);
        }
    }
}

#[test]
fn dimarc_single_p13_line() {
    reflect_single_link("p13", true, false);
}

#[test]
fn dimarc_single_p14_line() {
    reflect_single_link("p14", true, false);
}

#[test]
fn dimarc_single_p13_arc() {
    reflect_single_link("p13", false, false);
}

#[test]
fn dimarc_single_p14_arc() {
    reflect_single_link("p14", false, false);
}

fn reassociate_endpoint(slot: &str) {
    let mut s = Session::new();
    let (arc, d) = on_arc(&mut s, 90., "dimarc");
    // Leave only the stale link on the opposite end.
    s.doc_mut()
        .unwrap()
        .modify_entity(d, |e| {
            let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
            if slot == "p13" {
                dm.assoc.retain(|a| a.point == "p14");
                dm.p14.y = 25.;
            } else {
                dm.assoc.retain(|a| a.point == "p13");
                dm.p13.x = 25.;
            }
        })
        .unwrap();
    s.execute("dimreassociate", &json!({"handles":[d.hex()]})).unwrap();
    let (point, snap) = if slot == "p13" { (Vec2::new(10., 0.), AssocSnap::Start) } else { (Vec2::new(0., 10.), AssocSnap::End) };
    let check = |s: &Session, expected: Vec2| {
        let dm = dimension(s, d);
        assert!(dm.assoc.iter().any(|a| a.point == slot && a.handle == arc && a.snap == snap), "{slot}: {:?}", dm.assoc);
        let origin = if slot == "p13" { dm.p13 } else { dm.p14 };
        assert!(origin.xy().near(expected, 1e-6));
    };
    check(&s, point);
    shift(&mut s, arc);
    check(&s, point + Vec2::new(3., 4.));
}

#[test]
fn dimarc_reassociate_start_after_end_moved_off_arc() {
    reassociate_endpoint("p13");
}

#[test]
fn dimarc_reassociate_end_after_start_moved_off_arc() {
    reassociate_endpoint("p14");
}

#[test]
fn dimarc_single_link_across_diagonal() {
    // Reflection in y=x exchanges the ends of this quarter circle, so
    // p13 and p14 have the same coordinates before and after the swap.
    for slot in ["p13", "p14"] {
        for on_line in [false, true] {
            reflect_single_link(slot, on_line, true);
        }
    }
}

#[test]
fn dimarc_both() {
    reflect_length(false, false, false);
}
#[test]
fn dimarc_arc_only() {
    reflect_length(false, false, true);
}
#[test]
fn dimarc_copy() {
    reflect_length(true, false, false);
}
#[test]
fn dimarc_grip() {
    reflect_length(false, true, false);
}
#[test]
fn dimarc_grip_copy() {
    reflect_length(true, true, false);
}

#[test]
fn dimarc_interactive_grip_mirror() {
    for sweep in [90_f64, 250.] {
        for copy in [false, true] {
            let mut s = Session::new();
            let (a, d) = on_arc(&mut s, sweep, "dimarc");
            s.set_selection(vec![a, d]);
            s.start_grip_edit(&[(a, 0)]).unwrap();
            for key in ["", "", "", "", "B", "0,0"] {
                s.cmdline(key).unwrap();
            }
            assert!(s.prompt_text().contains("** MIRROR **"));
            if copy {
                s.cmdline("C").unwrap();
            }
            s.cmdline("0,1").unwrap();
            if copy {
                s.cmdline("").unwrap();
            }
            assert!(s.running.is_none());
            let model = &s.doc().unwrap().model;
            let ma = model.iter().find(|e| matches!(e.kind, EntityKind::Arc(_)) && (e.handle != a) == copy).unwrap().handle;
            let md = model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_)) && (e.handle != d) == copy).unwrap().handle;
            assert!(dimension(&s, md).p14.xy().near(Vec2::new(-10., 0.), 1e-6));
            linked_length(&s, ma, md, 10. * sweep.to_radians());
            shift(&mut s, ma);
            linked_length(&s, ma, md, 10. * sweep.to_radians());
        }
    }
}

#[test]
fn dimarc_reopen() {
    cadcraft_io::dwg_worker::allow_in_process();
    for sweep in [90_f64, 250.] {
        for copy in [false, true] {
            let mut s = Session::new();
            let (a, d) = on_arc(&mut s, sweep, "dimarc");
            let out = mirror(&mut s, &[a, d], copy);
            for path in ["length.dxf", "length.dwg"] {
                let bytes = cadcraft_io::write(s.doc().unwrap(), path).unwrap();
                let mut back = Session::new();
                back.open_drawing(cadcraft_io::read(&bytes, path).unwrap(), path, None);
                linked_length(&back, out[0], out[1], 10. * sweep.to_radians());
                shift(&mut back, out[0]);
                linked_length(&back, out[0], out[1], 10. * sweep.to_radians());
            }
        }
    }
}

fn dimension_only(linked: bool, copy: bool) {
    for sweep in [90_f64, 250.] {
        let mut s = Session::new();
        let (a, d) = on_arc(&mut s, sweep, "dimarc");
        if !linked {
            s.doc_mut()
                .unwrap()
                .modify_entity(d, |e| {
                    let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
                    dm.assoc.clear();
                })
                .unwrap();
        }
        let md = mirror(&mut s, &[d], copy)[0];
        let length = 10. * sweep.to_radians();
        let dm = dimension(&s, md);
        measured(dm, length);
        assert!(dm.p14.xy().near(Vec2::new(-10., 0.), 1e-6));
        if linked {
            assert!(dm.assoc.iter().any(|l| l.point == "p14" && l.handle == a && l.snap == AssocSnap::Start));
            assert!(dm.assoc.iter().any(|l| l.point == "p13" && l.handle == a && l.snap == AssocSnap::End));
        } else {
            assert!(dm.assoc.is_empty());
        }
        shift(&mut s, a);
        let moved = dimension(&s, md);
        measured(moved, length);
        // Only picks still on the unmoved source before MOVE can follow it.
        if linked {
            assert!(moved.p15.xy().near(Vec2::new(3., 4.), 1e-6));
            assert_eq!(moved.assoc.len(), if sweep == 90. { 2 } else { 1 });
        } else {
            assert!(moved.assoc.is_empty());
        }
    }
}

#[test]
fn dimarc_dimension_alone() {
    dimension_only(true, false);
}
#[test]
fn dimarc_unlinked() {
    dimension_only(false, false);
}
#[test]
fn dimarc_unlinked_copy() {
    dimension_only(false, true);
}

#[test]
fn dimarc_in_reflected_block_and_after_explode() {
    for sweep in [90_f64, 250.] {
        let mut s = Session::new();
        let (a, d) = on_arc(&mut s, sweep, "dimarc");
        s.execute("block", &json!({"name":"B","base":[0,0],"handles":[a.hex(),d.hex()],"keep":"delete"})).unwrap();
        let i = handle(&s.execute("insert", &json!({"name":"B","at":[0,0],"scale":[-1,1]})).unwrap()["handle"]);
        let length = 10. * sweep.to_radians();
        let doc = s.doc().unwrap();
        let find = |e: &cadcraft_engine::doc::Entity| if let EntityKind::Dimension(dm) = &e.kind { Some(dm.clone()) } else { None };
        measured(&doc.block("B").unwrap().entities.iter().find_map(|e| find(e)).unwrap(), length);
        assert!(!cadcraft_render::build(doc, &Space::Model, &Default::default()).prims.is_empty());
        s.execute("explode", &json!({"handles":[i.hex()]})).unwrap();
        measured(&s.doc().unwrap().model.iter().find_map(|e| find(e)).unwrap(), length);
    }
}

#[test]
fn angular_uses_the_placement_point() {
    for sweep in [90_f64, 250.] {
        for copy in [false, true] {
            let mut s = Session::new();
            let (a, d) = on_arc(&mut s, sweep, "dimangular");
            let out = mirror(&mut s, &[a, d], copy);
            measured(dimension(&s, out[1]), sweep.to_radians());
        }
        let mut s = Session::new();
        let (a, d) = on_arc(&mut s, sweep, "dimangular");
        mirror(&mut s, &[a], false);
        // As on main, (12,12) is now outside the reflected 90 degree sector.
        measured(dimension(&s, d), if sweep == 90. { 270_f64.to_radians() } else { sweep.to_radians() });
    }
}

#[test]
fn angular_between_lines() {
    for copy in [false, true] {
        let mut s = Session::new();
        let mut line = |end| handle(&s.execute("line", &json!({"points":[[0,0],end]})).unwrap()["handles"][0]);
        let (a, b) = (line([10, 0]), line([10, 10]));
        let d = handle(&s.execute("dimangular", &json!({"lines":[a.hex(),b.hex()],"at":[6,2]})).unwrap()["handle"]);
        let out = mirror(&mut s, &[d, a, b], copy);
        measured(dimension(&s, out[0]), 45_f64.to_radians());
    }
}

#[test]
fn radius_diameter_and_ordinate_values() {
    for copy in [false, true] {
        for (cmd, value) in [("dimradius", 10.), ("dimdiameter", 20.), ("dimordinate", 10.)] {
            let mut s = Session::new();
            let a = arc(&mut s);
            let d = handle(&s.execute(cmd, &json!({"handle":a.hex(),"at":[12,12],"feature":[10,0],"leader":[10,14]})).unwrap()["handle"]);
            let out = mirror(&mut s, &[a, d], copy);
            measured(dimension(&s, out[1]), value);
        }
    }
}

#[test]
fn full_ellipse_keeps_its_start() {
    for copy in [false, true] {
        let mut s = Session::new();
        let a = handle(&s.execute("ellipse", &json!({"center":[0,0],"major":[10,0],"ratio":0.5})).unwrap()["handle"]);
        let d = handle(&s.execute("dimlinear", &json!({"p1":[10,0],"p2":[0,0],"at":[5,-5]})).unwrap()["handle"]);
        s.doc_mut()
            .unwrap()
            .modify_entity(d, |e| {
                let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
                dm.assoc = vec![
                    DimAssoc { point: "p13".into(), handle: a, snap: AssocSnap::Start },
                    DimAssoc { point: "p14".into(), handle: a, snap: AssocSnap::Center },
                ];
            })
            .unwrap();
        let out = mirror(&mut s, &[a, d], copy);
        check(&s, out[1], [out[0]; 2], [AssocSnap::Start, AssocSnap::Center]);
        measured(dimension(&s, out[1]), 10.);
    }
}
