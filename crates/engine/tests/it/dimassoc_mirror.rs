//! Reflection reverses the parameter order of arcs, including elliptical arcs.
mod values;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{AssocSnap, DimAssoc, Dimension, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn dimension(s: &Session, h: Handle) -> &Dimension {
    let EntityKind::Dimension(dm) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    dm
}

fn check(s: &Session, dim: Handle, sources: [Handle; 2], snaps: [AssocSnap; 2]) {
    let dm = dimension(s, dim);
    assert_eq!(dm.assoc.len(), 2);
    for ((slot, pt), (source, snap)) in [("p13", dm.p13), ("p14", dm.p14)].into_iter().zip(sources.into_iter().zip(snaps)) {
        let link = dm.assoc.iter().find(|a| a.point == slot).unwrap();
        assert_eq!(link.handle, source);
        assert_eq!(link.snap, snap);
        let p = cadcraft_engine::assoc::snap_point(s.doc().unwrap(), link).unwrap();
        assert!(pt.xy().near(p, 1e-6), "{slot} {pt:?} vs {p:?}");
    }
}

fn arc(s: &mut Session) -> Handle {
    handle(&s.execute("arc", &json!({"center":[0,0],"radius":10,"start":0,"end":90})).unwrap()["handle"])
}

fn mirror(s: &mut Session, hs: &[Handle], copy: bool) -> Vec<Handle> {
    let handles = hs.iter().map(|h| h.hex()).collect::<Vec<_>>();
    let r = s.execute("mirror", &json!({"handles":handles,"p1":[0,0],"p2":[0,1],"erase":!copy})).unwrap();
    r["handles"].as_array().unwrap().iter().map(handle).collect()
}

fn shift(s: &mut Session, h: Handle) {
    s.execute("move", &json!({"handles":[h.hex()],"delta":[3,4]})).unwrap();
}

fn setup() -> (Session, [Handle; 3]) {
    let mut s = Session::new();
    let a = arc(&mut s);
    let l = handle(&s.execute("line", &json!({"points":[[30,0],[30,40]]})).unwrap()["handles"][0]);
    let d = handle(&s.execute("dimlinear", &json!({"p1":[10,0],"p2":[30,0],"at":[20,-5]})).unwrap()["handle"]);
    assert_eq!(dimension(&s, d).measurement, 20.);
    (s, [a, l, d])
}

fn arc_and_line(copy: bool) {
    let (mut s, [a, l, d]) = setup();
    let out = mirror(&mut s, &[a, l, d], copy);
    let (ma, ml, md) = (out[0], out[1], out[2]);
    assert!((dimension(&s, md).measurement - 20.).abs() < 1e-6);
    check(&s, md, [ma, ml], [AssocSnap::End, AssocSnap::Start]);
    s.undo().unwrap();
    check(&s, d, [a, l], [AssocSnap::Start, AssocSnap::Start]);
    s.redo().unwrap();
    check(&s, md, [ma, ml], [AssocSnap::End, AssocSnap::Start]);
    shift(&mut s, ma);
    assert!(dimension(&s, md).p13.xy().near(Vec2::new(-7., 4.), 1e-6));
    check(&s, md, [ma, ml], [AssocSnap::End, AssocSnap::Start]);
    if copy {
        check(&s, d, [a, l], [AssocSnap::Start, AssocSnap::Start]);
    }
}

#[test]
fn mirror_in_place_keeps_twenty() {
    arc_and_line(false);
}
#[test]
fn mirrored_copy_follows_the_reflected_arc() {
    arc_and_line(true);
}

#[test]
fn mirrored_copy_keeps_radial_and_linear_dimensions_on_the_same_arc() {
    for cmd in ["dimradius", "dimdiameter"] {
        let (mut s, [a, l, d]) = setup();
        let r = handle(&s.execute(cmd, &json!({"handle":a.hex(),"at":[12,12]})).unwrap()["handle"]);
        let tip = dimension(&s, r).p15.xy();
        let out = mirror(&mut s, &[r, d, a, l], true);
        let (mr, md, ma, ml) = (out[0], out[1], out[2], out[3]);
        shift(&mut s, ma);
        let moved = dimension(&s, mr);
        assert!(moved.p15.xy().near(Vec2::new(-tip.x, tip.y) + Vec2::new(3., 4.), 1e-6), "{cmd}");
        assert_eq!(moved.assoc.len(), 2);
        assert!(moved.assoc.iter().all(|a| a.handle == ma));
        check(&s, md, [ma, ml], [AssocSnap::End, AssocSnap::Start]);
        assert!(dimension(&s, r).p15.xy().near(tip, 1e-6));
    }
}

fn assert_span(s: &Session, d: Handle, x1: f64, x2: f64) {
    let dm = dimension(s, d);
    assert!((dm.measurement - (x2 - x1).abs()).abs() < 1e-6, "{} from {:?} to {:?}", dm.measurement, dm.p13, dm.p14);
    assert!(dm.p13.xy().near(Vec2::new(x1, 0.), 1e-6));
    assert!(dm.p14.xy().near(Vec2::new(x2, 0.), 1e-6));
}

fn grip_mirror(interactive: bool, copy: bool) {
    let (mut s, [a, l, d]) = setup();
    if interactive {
        s.set_selection(vec![d, l, a]);
        s.start_grip_edit(&[(l, 0)]).unwrap();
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
    } else {
        s.execute("grip.mirror", &json!({"handles":[l.hex(),a.hex(),d.hex()],"base":[0,0],"to":[0,1],"copy":copy})).unwrap();
    }
    let [ma, ml, md] = if copy {
        let store = &s.doc().unwrap().model;
        let other = |h| {
            store
                .iter()
                .find(|e| e.handle != h && std::mem::discriminant(&e.kind) == std::mem::discriminant(&store.get(h).unwrap().kind))
                .unwrap()
                .handle
        };
        [other(a), other(l), other(d)]
    } else {
        [a, l, d]
    };
    assert_span(&s, md, -10., -30.);
    check(&s, md, [ma, ml], [AssocSnap::End, AssocSnap::Start]);
    if copy {
        assert_span(&s, d, 10., 30.);
        check(&s, d, [a, l], [AssocSnap::Start, AssocSnap::Start]);
    }
    s.undo().unwrap();
    assert_span(&s, d, 10., 30.);
    check(&s, d, [a, l], [AssocSnap::Start, AssocSnap::Start]);
    s.redo().unwrap();
    assert_span(&s, md, -10., -30.);
    check(&s, md, [ma, ml], [AssocSnap::End, AssocSnap::Start]);
}

#[test]
fn grip_mirror_in_place() {
    grip_mirror(false, false);
}
#[test]
fn grip_mirror_copy() {
    grip_mirror(false, true);
}
#[test]
fn interactive_grip_mirror_in_place() {
    grip_mirror(true, false);
}
#[test]
fn interactive_grip_mirror_copy() {
    grip_mirror(true, true);
}

fn follow_unselected(both: bool, sheet: bool) {
    let (mut s, [a, l, d]) = setup();
    if sheet {
        // Model and paper space share the association lookup. Move the linked
        // dimension to a layout without changing the two source handles.
        let doc = s.doc_mut().unwrap();
        let dm = doc.remove_entity(d).unwrap();
        doc.layouts[0].entities.push((*dm).clone());
    }
    let selected = if both { vec![l, a] } else { vec![a] };
    mirror(&mut s, &selected, false);
    let end = if both { -30. } else { 30. };
    assert_span(&s, d, -10., end);
    check(&s, d, [a, l], [AssocSnap::End, AssocSnap::Start]);
    s.undo().unwrap();
    assert_span(&s, d, 10., 30.);
    check(&s, d, [a, l], [AssocSnap::Start, AssocSnap::Start]);
    s.redo().unwrap();
    assert_span(&s, d, -10., end);
    check(&s, d, [a, l], [AssocSnap::End, AssocSnap::Start]);
}

#[test]
fn arc_only_updates_unselected_dimension() {
    follow_unselected(false, false);
}
#[test]
fn both_sources_update_unselected_dimension() {
    follow_unselected(true, false);
}
#[test]
fn reflected_model_arc_updates_link_on_a_sheet() {
    follow_unselected(false, true);
}

#[test]
fn partial_mirrors_leave_unselected_sources_alone() {
    let (mut s, [a, l, d]) = setup();
    mirror(&mut s, &[a], true);
    assert_span(&s, d, 10., 30.);
    check(&s, d, [a, l], [AssocSnap::Start, AssocSnap::Start]);
    mirror(&mut s, &[d, a], false);
    assert_span(&s, d, -10., 30.);
    check(&s, d, [a, l], [AssocSnap::End, AssocSnap::Start]);

    let (mut s, [a, l, d]) = setup();
    mirror(&mut s, &[d], false);
    assert_span(&s, d, -10., -30.);
    assert_eq!(
        dimension(&s, d).assoc.iter().map(|link| (link.handle, link.snap.clone())).collect::<Vec<_>>(),
        [(a, AssocSnap::Start), (l, AssocSnap::Start)]
    );
}

#[test]
fn all_selection_orders_agree() {
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        for copy in [false, true] {
            let (mut s, hs) = setup();
            let out = mirror(&mut s, &order.map(|i| hs[i]), copy);
            let mut dst = hs;
            for (i, h) in order.into_iter().zip(out) {
                dst[i] = h;
            }
            let [a, l, d] = dst;
            assert_span(&s, d, -10., -30.);
            check(&s, d, [a, l], [AssocSnap::End, AssocSnap::Start]);
        }
    }
}

fn endpoints(s: &mut Session, ellipse: bool) -> (Handle, Handle) {
    let a = if ellipse {
        handle(&s.execute("ellipse", &json!({"center":[0,0],"major":[10,0],"ratio":0.5,"start":0,"end":90})).unwrap()["handle"])
    } else {
        arc(s)
    };
    let y = if ellipse { 5 } else { 10 };
    let d = handle(&s.execute("dimlinear", &json!({"p1":[10,0],"p2":[0,y],"at":[5,-5]})).unwrap()["handle"]);
    if ellipse {
        // Ellipse endpoints can be linked on import but aren't auto-picked by DIMLINEAR.
        s.doc_mut()
            .unwrap()
            .modify_entity(d, |e| {
                let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
                dm.assoc = vec![
                    DimAssoc { point: "p13".into(), handle: a, snap: AssocSnap::Start },
                    DimAssoc { point: "p14".into(), handle: a, snap: AssocSnap::End },
                ];
            })
            .unwrap();
    }
    check(s, d, [a, a], [AssocSnap::Start, AssocSnap::End]);
    (a, d)
}

fn both_ends(ellipse: bool, copy: bool) {
    let mut s = Session::new();
    let (a, d) = endpoints(&mut s, ellipse);
    let out = mirror(&mut s, &[d, a], copy);
    let (md, ma) = (out[0], out[1]);
    check(&s, md, [ma, ma], [AssocSnap::End, AssocSnap::Start]);
    shift(&mut s, ma);
    check(&s, md, [ma, ma], [AssocSnap::End, AssocSnap::Start]);
    if copy {
        check(&s, d, [a, a], [AssocSnap::Start, AssocSnap::End]);
    }
}

#[test]
fn both_arc_ends() {
    both_ends(false, false);
    both_ends(false, true);
}
#[test]
fn both_elliptical_arc_ends() {
    both_ends(true, false);
    both_ends(true, true);
}

fn reopen(path: &str) {
    cadcraft_io::dwg_worker::allow_in_process();
    for ellipse in [false, true] {
        for copy in [false, true] {
            let mut s = Session::new();
            let (a, d) = endpoints(&mut s, ellipse);
            let out = mirror(&mut s, &[a, d], copy);
            let bytes = cadcraft_io::write(s.doc().unwrap(), path).unwrap();
            let mut back = Session::new();
            back.open_drawing(cadcraft_io::read(&bytes, path).unwrap(), path, None);
            shift(&mut back, out[0]);
            check(&back, out[1], [out[0]; 2], [AssocSnap::End, AssocSnap::Start]);
        }
    }
}

#[test]
fn reflected_ends_dxf() {
    reopen("mirror.dxf");
}
#[test]
fn reflected_ends_dwg() {
    reopen("mirror.dwg");
}

#[test]
fn rotation_and_plain_copy_keep_the_order() {
    let mut s = Session::new();
    let (a, d) = endpoints(&mut s, false);
    let hs = json!([a.hex(), d.hex()]);
    s.execute("rotate", &json!({"handles":hs,"base":[0,0],"angle":90})).unwrap();
    check(&s, d, [a, a], [AssocSnap::Start, AssocSnap::End]);
    let r = s.execute("copy", &json!({"handles":hs,"delta":[0,30]})).unwrap();
    check(&s, handle(&r["handles"][1]), [handle(&r["handles"][0]); 2], [AssocSnap::Start, AssocSnap::End]);
}

#[test]
fn unselected_arc_keeps_its_endpoint_names() {
    for copy in [false, true] {
        let mut s = Session::new();
        let (a, d) = endpoints(&mut s, false);
        let out = mirror(&mut s, &[d], copy);
        assert_eq!(dimension(&s, out[0]).assoc[0].snap, AssocSnap::Start);
        assert_eq!(dimension(&s, out[0]).assoc[1].snap, AssocSnap::End);
        assert!(dimension(&s, out[0]).assoc.iter().all(|link| link.handle == a));
    }
}

#[test]
fn polyline_vertex_and_circle_centre_keep_their_snaps() {
    for copy in [false, true] {
        let mut s = Session::new();
        let p = handle(&s.execute("pline", &json!({"points":[[10,0],[10,20],[15,20]]})).unwrap()["handle"]);
        let c = handle(&s.execute("circle", &json!({"center":[30,0],"radius":3})).unwrap()["handle"]);
        let d = handle(&s.execute("dimlinear", &json!({"p1":[10,0],"p2":[30,0],"at":[20,-5]})).unwrap()["handle"]);
        let out = mirror(&mut s, &[p, c, d], copy);
        check(&s, out[2], [out[0], out[1]], [AssocSnap::Vertex { index: 0 }, AssocSnap::Center]);
    }
}
