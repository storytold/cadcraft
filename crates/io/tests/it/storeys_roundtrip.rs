//! Storeys survive saving as DXF and DWG and reopening: the storey list and the current storey
//! (the `CADCRAFT_STOREYS` XRECORD), each object's storey (its `CADCRAFT_STOREY` xdata, next to
//! other applications' xdata), never the session's ghost storey.
#![cfg(not(target_arch = "wasm32"))]

use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Line, RawTag, Space, Storey, StoreyView, Storeys};
use cadcraft_geom::Vec3;

fn line(d: &mut Drawing, x: f64, storey: Option<u32>, other_app: bool) -> Handle {
    let mut c = Common::default();
    if other_app {
        c.xdata = vec![RawTag { code: 1001, value: "ACME".into() }, RawTag { code: 1000, value: "hello".into() }];
    }
    c.set_storey(storey);
    d.add(&Space::Model, c, EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) })).unwrap()
}

/// Three storeys, OG1 current, EG the ghost; one object per storey, one with another
/// application's xdata too.
fn building() -> (Drawing, [Handle; 3]) {
    let mut d = Drawing::new_metric();
    d.storeys = Storeys {
        list: vec![Storey { id: 1, name: "UG".into() }, Storey { id: 2, name: "EG — Wohnen".into() }, Storey { id: 5, name: "OG1".into() }],
        current: 5,
        // EG is the start storey (number 0): it travels with the list.
        home: 2,
        ..Storeys::default()
    };
    d.storeys.sanitize();
    d.ghost_storey = Some(2);
    let a = line(&mut d, 0.0, Some(1), false);
    let b = line(&mut d, 1.0, Some(2), true);
    let c = line(&mut d, 2.0, Some(5), false);
    (d, [a, b, c])
}

/// Each line's x position and storey, in drawing order (handles may change through DWG).
fn storeys_by_position(d: &Drawing) -> Vec<(i64, Option<u32>)> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((l.a.x.round() as i64, e.common.storey())),
            _ => None,
        })
        .collect()
}

fn check(how: &str, r: &Drawing, d: &Drawing) {
    assert_eq!(r.storeys, d.storeys, "{how}: storey list and current storey");
    assert_eq!(r.storeys.home, 2, "{how}: the start storey");
    assert_eq!(storeys_by_position(r), vec![(0, Some(1)), (1, Some(2)), (2, Some(5))], "{how}: each object's storey");
    assert_eq!(r.ghost_storey, None, "{how}: the ghost is a view of the session, not saved");
    let acme = r.model.iter().find(|e| e.common.xdata.iter().any(|t| t.value == "ACME"));
    assert!(acme.is_some_and(|e| e.common.storey() == Some(2) && e.common.xdata.iter().any(|t| t.value == "hello")), "{how}: other xdata kept");
}

#[test]
fn storeys_round_trip_through_dxf() {
    let (d, _) = building();
    let r = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    check("DXF", &r, &d);
    // Twice: nothing doubles up.
    let r2 = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&r).as_bytes()).unwrap();
    check("DXF twice", &r2, &d);
    let text = cadcraft_io::write_dxf(&r2);
    assert_eq!(text.matches("CADCRAFT_STOREYS").count(), 1, "one storeys record");
    assert_eq!(text.lines().filter(|l| l.trim() == "CADCRAFT_STOREY").count(), 3 + 1, "xdata on three objects and the APPID record");
}

#[test]
fn storeys_round_trip_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let (d, _) = building();
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let r = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    check("DWG", &r, &d);
}

#[test]
fn a_drawing_without_storeys_writes_none() {
    let mut d = Drawing::new_metric();
    line(&mut d, 0.0, None, false);
    let text = cadcraft_io::write_dxf(&d);
    assert!(!text.contains("CADCRAFT_STOREY"));
    let r = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert!(!r.storeys.active());
}

#[test]
fn a_damaged_storeys_record_is_ignored_or_repaired() {
    let (d, _) = building();
    let text = cadcraft_io::write_dxf(&d);
    // Not JSON at all: no storeys (the objects keep their xdata, which then means nothing).
    let broken = text.replace("\"version\":1", "\"version\":9");
    let r = cadcraft_io::read_dxf(broken.as_bytes()).unwrap();
    assert!(!r.storeys.active());
    assert!(r.read_notes.iter().any(|n| n.contains("storeys could not be read")), "and that is said: {:?}", r.read_notes);
    let d0 = r.model.iter().next().unwrap();
    assert_eq!(r.storey_view(d0), StoreyView::Current, "without storeys every object shows");
    // A current storey that doesn't exist: the bottom one.
    let odd = text.replace("\"current\":5", "\"current\":77");
    let r = cadcraft_io::read_dxf(odd.as_bytes()).unwrap();
    assert_eq!(r.storeys.current, 1);
}

#[test]
fn exported_pictures_leave_the_blueprint_out() {
    let (mut d, _) = building();
    d.ghost_storey = None;
    let plain = (cadcraft_io::svg::export(&d, &Space::Model), cadcraft_io::png(&d, &Space::Model, 200, 100).unwrap());
    let ghost = d.storeys.list.iter().map(|s| s.id).find(|id| *id != d.storeys.current && d.model.iter().any(|e| e.common.storey() == Some(*id)));
    d.ghost_storey = Some(ghost.expect("a storey with objects besides the current one"));
    let shown = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
    assert!(shown.prims.iter().any(|p| d.model.get(p.handle).is_some_and(|e| d.is_ghost(e))), "on the screen it is drawn");
    assert!(cadcraft_io::svg::export(&d, &Space::Model) == plain.0, "SVG");
    assert!(cadcraft_io::png(&d, &Space::Model, 200, 100).unwrap() == plain.1, "PNG");
}

#[test]
fn what_an_old_version_writes_in_parts_keeps_its_storey() {
    use cadcraft_doc::{HatchLoop, MLeader, MText, Region};
    use cadcraft_geom::PolyVertex;
    cadcraft_io::dwg_worker::allow_in_process();
    let (mut d, _) = building();
    let on = |id| {
        let mut c = Common::default();
        c.set_storey(Some(id));
        c
    };
    let text = MText {
        insert: Vec3::new(56.0, 5.0, 0.0),
        height: 1.0,
        width: 0.0,
        attach: 4,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "Note".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let leader = MLeader {
        leaders: vec![vec![Vec3::new(50.0, 0.0, 0.0)]],
        landing: Vec3::new(55.0, 5.0, 0.0),
        dogleg: 1.0,
        text: Some(text),
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: false,
        block: None,
    };
    d.add(&Space::Model, on(1), EntityKind::MLeader(leader)).unwrap();
    // Two loops of 200 corners each: written as two polylines.
    let ring = |r: f64| HatchLoop {
        vertices: (0..200).map(|i| PolyVertex::new(cadcraft_geom::Vec2::from_angle(f64::from(i) * std::f64::consts::TAU / 200.0) * r)).collect(),
        outer: r > 5.0,
        boundary_flags: None,
        sources: Vec::new(),
    };
    d.add(&Space::Model, on(2), EntityKind::Region(Region { loops: vec![ring(9.0), ring(3.0)] })).unwrap();
    for (version, name) in [("AC1015", "x.dxf"), ("AC1018", "x.dxf"), ("AC1018", "x.dwg")] {
        d.header.set_str("ACADVER", version);
        let r = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
        let storeys = |of: fn(&EntityKind) -> bool| r.model.iter().filter(|e| of(&e.kind)).map(|e| e.common.storey()).collect::<Vec<_>>();
        let leader = storeys(|k| matches!(k, EntityKind::Leader(_) | EntityKind::MText(_)));
        assert!(leader.len() == 2 && leader.iter().all(|s| *s == Some(1)), "{name} {version}: {leader:?}");
        let loops = storeys(|k| matches!(k, EntityKind::LwPolyline(_) | EntityKind::Region(_)));
        assert!(!loops.is_empty() && loops.iter().all(|s| *s == Some(2)), "{name} {version}: {loops:?}");
    }
}

#[test]
fn an_object_full_of_other_xdata_keeps_its_storey() {
    let (mut d, [a, ..]) = building();
    let max = cadcraft_doc::MAX_XDATA_GROUPS;
    d.model.modify(a, |e| {
        e.common.xdata = vec![RawTag { code: 1000, value: "x".into() }; max];
        e.common.xdata[0] = RawTag { code: 1001, value: "ACME".into() };
        e.common.set_storey(Some(1));
    });
    let r = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let e = r.model.iter().next().unwrap();
    assert_eq!((e.common.storey(), e.common.xdata.len()), (Some(1), max + 2));
}
