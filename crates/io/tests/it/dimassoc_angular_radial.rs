//! #1651: angular, diameter and radius dimensions are saved with a DIMASSOC object, as linear
//! and ordinate dimensions already are, so AutoCAD follows their geometry. The standard objects
//! alone (CADCraft xdata stripped) must associate the same points, in DXF and in DWG.

use cadcraft_doc::{Arc, AssocSnap, Circle, Common, DimAssoc, DimKind, Dimension, Drawing, EntityKind, Handle, Line, Space};
use cadcraft_geom::{Mat4, Vec3};
use cadcraft_io::{Version, read, read_dxf, write_dxf};

/// A dimension entity of the given kind with all its definition points and associations, for
/// adding straight to a drawing; the style and text are left at defaults since only the
/// geometry and associations are under test.
fn dim(kind: DimKind, defpt: Vec3, p13: Vec3, p14: Vec3, p15: Vec3, p16: Vec3, assoc: Vec<DimAssoc>) -> EntityKind {
    EntityKind::Dimension(Dimension {
        kind,
        defpt,
        text_mid: Vec3::ZERO,
        p13,
        p14,
        p15,
        p16,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc,
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    })
}

/// The drawing of the issue's repro: a circle with a diameter and a radius dimension, two lines
/// with an angular dimension between them, and a line with a linear dimension. The associations
/// are the ones the commands make (`assoc::radial_assoc` and `assoc::reassociate`).
struct Case {
    d: Drawing,
    circle: Handle,
    l1: Handle,
    l2: Handle,
    hd: Handle,
    hr: Handle,
    ha: Handle,
    hl: Handle,
}

fn case() -> Case {
    let mut d = Drawing::new_metric();
    let c = Common::default;
    let circle = d.add(&Space::Model, c(), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 30.0 })).unwrap();
    let l1 = d.add(&Space::Model, c(), EntityKind::Line(Line { a: Vec3::new(100.0, 0.0, 0.0), b: Vec3::new(200.0, 0.0, 0.0) })).unwrap();
    let l2 = d.add(&Space::Model, c(), EntityKind::Line(Line { a: Vec3::new(100.0, 0.0, 0.0), b: Vec3::new(180.0, 60.0, 0.0) })).unwrap();
    let l3 = d.add(&Space::Model, c(), EntityKind::Line(Line { a: Vec3::new(0.0, -80.0, 0.0), b: Vec3::new(100.0, -80.0, 0.0) })).unwrap();

    let on = |point: &str, angle: f64| DimAssoc { point: point.into(), handle: circle, snap: AssocSnap::OnCircle { angle } };
    let diameter = dim(
        DimKind::Diameter,
        Vec3::new(30.0, 0.0, 0.0),
        Vec3::ZERO,
        Vec3::ZERO,
        Vec3::new(-30.0, 0.0, 0.0),
        Vec3::ZERO,
        vec![on("defpt", 0.0), on("p15", std::f64::consts::PI)],
    );
    let side = 30.0 / std::f64::consts::SQRT_2;
    let radius = dim(
        DimKind::Radius,
        Vec3::ZERO,
        Vec3::ZERO,
        Vec3::ZERO,
        Vec3::new(-side, -side, 0.0),
        Vec3::ZERO,
        vec![DimAssoc { point: "defpt".into(), handle: circle, snap: AssocSnap::Center }, on("p15", 225f64.to_radians())],
    );
    let angular = dim(
        DimKind::Angular3P,
        Vec3::new(160.0, 20.0, 0.0),
        Vec3::new(200.0, 0.0, 0.0),
        Vec3::new(180.0, 60.0, 0.0),
        Vec3::new(100.0, 0.0, 0.0),
        Vec3::ZERO,
        vec![
            DimAssoc { point: "p13".into(), handle: l1, snap: AssocSnap::End },
            DimAssoc { point: "p14".into(), handle: l2, snap: AssocSnap::End },
            DimAssoc { point: "p15".into(), handle: l1, snap: AssocSnap::Intersection { other: l2 } },
        ],
    );
    let linear = dim(
        DimKind::Linear { rotation: 0.0 },
        Vec3::new(50.0, -100.0, 0.0),
        Vec3::new(0.0, -80.0, 0.0),
        Vec3::new(100.0, -80.0, 0.0),
        Vec3::ZERO,
        Vec3::ZERO,
        vec![
            DimAssoc { point: "p13".into(), handle: l3, snap: AssocSnap::Start },
            DimAssoc { point: "p14".into(), handle: l3, snap: AssocSnap::End },
        ],
    );
    let hd = d.add(&Space::Model, Common::default(), diameter).unwrap();
    let hr = d.add(&Space::Model, Common::default(), radius).unwrap();
    let ha = d.add(&Space::Model, Common::default(), angular).unwrap();
    let hl = d.add(&Space::Model, Common::default(), linear).unwrap();
    Case { d, circle, l1, l2, hd, hr, ha, hl }
}

/// The DXF tag pairs, `(code, value)`.
fn pairs(text: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for chunk in lines.chunks(2) {
        let [code, value] = chunk else { break };
        let Ok(c) = code.trim().parse::<i32>() else { continue };
        out.push((c, value.trim().to_string()));
    }
    out
}

/// The records of a DXF (0-group name and the groups that follow it).
fn records(text: &str) -> Vec<Vec<(i32, String)>> {
    let mut out = Vec::new();
    let mut cur: Option<Vec<(i32, String)>> = None;
    for (c, v) in pairs(text) {
        if c == 0 {
            if let Some(r) = cur.take() {
                out.push(r);
            }
            cur = Some(vec![(c, v)]);
        } else if let Some(r) = cur.as_mut() {
            r.push((c, v));
        }
    }
    if let Some(r) = cur {
        out.push(r);
    }
    out
}

/// The DIMASSOC object of a dimension, if the file has one.
fn dimassoc(text: &str, dim: Handle) -> Option<Vec<(i32, String)>> {
    let hex = dim.hex();
    records(text)
        .into_iter()
        .filter(|r| r.first().is_some_and(|(c, v)| *c == 0 && v == "DIMASSOC"))
        .find(|r| r.iter().rfind(|(c, _)| *c == 330).is_some_and(|(_, v)| v.eq_ignore_ascii_case(&hex)))
}

/// The AcDbOsnapPointRef blocks of a DIMASSOC record.
fn point_refs(rec: &[(i32, String)]) -> Vec<Vec<(i32, String)>> {
    let mut out = Vec::new();
    let mut cur: Option<Vec<(i32, String)>> = None;
    for (c, v) in rec {
        if *c == 1 && v == "AcDbOsnapPointRef" {
            if let Some(r) = cur.take() {
                out.push(r);
            }
            cur = Some(Vec::new());
        } else if let Some(r) = cur.as_mut() {
            r.push((*c, v.clone()));
        }
    }
    if let Some(r) = cur {
        out.push(r);
    }
    out
}

/// The first integer value of a group code in a record (72 the osnap type, 90 the flags).
fn int(rec: &[(i32, String)], code: i32) -> Option<i64> {
    rec.iter().find(|(c, _)| *c == code).and_then(|(_, v)| v.parse().ok())
}

/// The first string value of a group code in a record (331 the referenced entity, 332 the other
/// entity of an intersection).
fn string(rec: &[(i32, String)], code: i32) -> Option<&str> {
    rec.iter().find(|(c, _)| *c == code).map(|(_, v)| v.as_str())
}

/// A DXF without CADCraft's xdata, as a file from another writer (whose DIMASSOC objects must
/// stand on their own).
fn without_cadcraft_xdata(text: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for (c, v) in pairs(text) {
        if c == 1001 {
            skipping = v == "CADCRAFT";
        } else if c < 1000 {
            skipping = false;
        }
        if !skipping {
            out.push_str(&format!("{c}\n{v}\n"));
        }
    }
    out
}

/// The associations a read-back dimension carries, or none if the handle is not a dimension.
fn assoc_of(d: &Drawing, h: Handle) -> Vec<DimAssoc> {
    match d.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Dimension(dm)) => dm.assoc.clone(),
        _ => Vec::new(),
    }
}

/// Whether two angles name the same direction, allowing for a whole turn and rounding.
fn same_angle(a: f64, b: f64) -> bool {
    let turn = std::f64::consts::TAU;
    let d = (a - b).rem_euclid(turn);
    d.min(turn - d) < 1e-6
}

/// The associations the standard objects give, without CADCraft's xdata.
fn assert_standard_assoc(c: &Case, d: &Drawing, what: &str) {
    let dia = assoc_of(d, c.hd);
    assert_eq!(dia.len(), 2, "{what}: diameter defpt and p15");
    assert!(dia.iter().all(|a| a.handle == c.circle), "{what}: diameter follows the circle: {dia:?}");
    assert!(matches!(dia[0].snap, AssocSnap::OnCircle { angle } if same_angle(angle, 0.0)), "{what}: {:?}", dia[0]);
    assert!(matches!(dia[1].snap, AssocSnap::OnCircle { angle } if same_angle(angle, std::f64::consts::PI)), "{what}: {:?}", dia[1]);

    let rad = assoc_of(d, c.hr);
    assert_eq!(rad.len(), 2, "{what}: radius defpt and p15");
    assert_eq!(rad[0].handle, c.circle, "{what}: radius centre: {rad:?}");
    assert!(matches!(rad[0].snap, AssocSnap::Center), "{what}: {:?}", rad[0]);
    assert!(matches!(rad[1].snap, AssocSnap::OnCircle { angle } if same_angle(angle, 225f64.to_radians())), "{what}: {:?}", rad[1]);

    let ang = assoc_of(d, c.ha);
    assert_eq!(ang.len(), 3, "{what}: angular leg points and vertex");
    assert_eq!((ang[0].handle, &ang[0].snap), (c.l1, &AssocSnap::End), "{what}: {ang:?}");
    assert_eq!((ang[1].handle, &ang[1].snap), (c.l2, &AssocSnap::End), "{what}: {ang:?}");
    assert_eq!(ang[2].handle, c.l1, "{what}: the vertex is the lines' intersection: {ang:?}");
    assert!(matches!(ang[2].snap, AssocSnap::Intersection { other } if other == c.l2), "{what}: {ang:?}");

    let lin = assoc_of(d, c.hl);
    assert_eq!(lin.len(), 2, "{what}: linear is unchanged");
    assert_eq!((lin[0].handle, &lin[0].snap), (lin[1].handle, &AssocSnap::Start), "{what}: {lin:?}");
    assert!(matches!(lin[1].snap, AssocSnap::End), "{what}: {lin:?}");
}

/// The writer half of #1651: the DXF of the repro's drawing has one DIMASSOC per dimension, with
/// the references AutoCAD writes for each kind -- one centre reference (flag 2) for radius and
/// diameter, three for an angular dimension (both leg ends and the lines' intersection), and the
/// two origins of the linear control. Guards the kind-to-slot table and the radial/diametric
/// branch in `std_assoc_refs`, which used to emit no reference for those kinds at all.
#[test]
fn angular_diameter_and_radius_dimensions_are_saved_with_dimassoc() {
    let c = case();
    let text = write_dxf(&c.d);

    let dia = dimassoc(&text, c.hd).unwrap_or_else(|| panic!("diameter dimension {} has a DIMASSOC", c.hd.hex()));
    let rad = dimassoc(&text, c.hr).unwrap_or_else(|| panic!("radius dimension {} has a DIMASSOC", c.hr.hex()));
    let ang = dimassoc(&text, c.ha).unwrap_or_else(|| panic!("angular dimension {} has a DIMASSOC", c.ha.hex()));
    assert!(dimassoc(&text, c.hl).is_some(), "the linear control still has one");

    // Radial and diametric dimensions associate their circle once, by its centre, as AutoCAD
    // writes them (90 = 2).
    for (dm, what) in [(&dia, "diameter"), (&rad, "radius")] {
        let refs = point_refs(dm);
        assert_eq!(int(dm, 90), Some(2), "{what}: associativity flag");
        assert_eq!(refs.len(), 1, "{what}: one reference");
        assert_eq!(int(&refs[0], 72), Some(3), "{what}: a centre snap");
        assert!(string(&refs[0], 331).is_some_and(|h| h.eq_ignore_ascii_case(&c.circle.hex())), "{what}: to the circle");
    }

    // The angular dimension associates its two leg points and their intersection (90 = 7).
    let refs = point_refs(&ang);
    assert_eq!(int(&ang, 90), Some(7), "angular: three references");
    assert_eq!(refs.len(), 3, "angular: three references");
    for (i, (osnap, line)) in [(1, c.l1), (1, c.l2), (6, c.l1)].into_iter().enumerate() {
        assert_eq!(int(&refs[i], 72), Some(osnap), "angular ref {i}");
        assert!(string(&refs[i], 331).is_some_and(|h| h.eq_ignore_ascii_case(&line.hex())), "angular ref {i}: to its line");
    }
    assert!(string(&refs[2], 332).is_some_and(|h| h.eq_ignore_ascii_case(&c.l2.hex())), "angular: the intersection's other line");
}

/// The reader half of #1651, and the one that matters for interchange: with CADCraft's xdata
/// stripped, the standard DIMASSOC objects alone must rebuild the same associations, both from
/// DXF and through the DWG bridge. Guards the dimension-kind slot table and the radial centre
/// reference in `dxf_read::dimassoc`, plus the curve start/end osnap semantics in `infer_snap`.
#[test]
fn standard_dimassoc_associates_in_dxf_and_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let c = case();
    let plain = without_cadcraft_xdata(&write_dxf(&c.d));

    let back = read_dxf(plain.as_bytes()).unwrap();
    assert_standard_assoc(&c, &back, "DXF");

    let dwg = craft_dwg::dxf_to_dwg_as(plain.as_bytes(), Version::R2018.code()).unwrap();
    let back = read(&dwg, "case.dwg").unwrap();
    assert_standard_assoc(&c, &back, "DWG");
}

/// Every source object names each DIMASSOC that follows it once, before its owner group.
#[test]
fn dimension_sources_carry_their_persistent_reactors() {
    let c = case();
    let text = write_dxf(&c.d);
    let all = records(&text);
    for dimension in [c.hd, c.hr, c.ha, c.hl] {
        let assoc = dimassoc(&text, dimension).expect("DIMASSOC");
        let reactor = string(&assoc, 5).expect("DIMASSOC handle");
        for reference in point_refs(&assoc) {
            // Both objects of an intersection need the link back. Repeated snaps to one
            // object must not write the same DIMASSOC reactor twice.
            for source in [string(&reference, 331), string(&reference, 332)].into_iter().flatten() {
                let geometry = all.iter().find(|r| string(r, 5) == Some(source)).expect("referenced geometry");
                let start = geometry.iter().position(|(code, value)| *code == 102 && value == "{ACAD_REACTORS").expect("source reactor group");
                let end =
                    start + 1 + geometry.iter().skip(start + 1).position(|(code, value)| *code == 102 && value == "}").expect("reactor group end");
                assert_eq!(geometry[start + 1..end].iter().filter(|(code, value)| *code == 330 && value == reactor).count(), 1);
                assert_eq!(start, 2, "reactors immediately follow the entity handle");
                assert_eq!(geometry.get(end + 1).map(|(code, _)| *code), Some(330), "entity owner follows reactors");
                assert_eq!(geometry.iter().filter(|(code, value)| *code == 102 && value == "{ACAD_REACTORS").count(), 1);
            }
        }
    }
}

/// Malformed self-links must not duplicate the reactor the dimension already carries.
#[test]
fn a_self_referential_dimension_writes_its_reactor_once() {
    let mut c = case();
    assert!(c.d.model.modify(c.hl, |e| {
        let EntityKind::Dimension(dm) = &mut e.kind else { panic!("dimension") };
        for reference in &mut dm.assoc {
            reference.handle = c.hl;
        }
    }));
    let text = write_dxf(&c.d);
    let assoc = dimassoc(&text, c.hl).expect("DIMASSOC");
    let reactor = string(&assoc, 5).expect("DIMASSOC handle");
    let all = records(&text);
    let handle = c.hl.hex();
    let dimension = all.iter().find(|r| string(r, 5) == Some(&handle)).expect("dimension record");
    let start = dimension.iter().position(|(code, value)| *code == 102 && value == "{ACAD_REACTORS").expect("reactor group");
    let end = start + 1 + dimension.iter().skip(start + 1).position(|(code, value)| *code == 102 && value == "}").expect("reactor group end");
    assert_eq!(dimension[start + 1..end].iter().filter(|(code, value)| *code == 330 && value == reactor).count(), 1);
}

/// A file names an arc's ends as the arc runs in it: one facing down starts there at the end CADCraft
/// holds, so a dimension on its start names the file's end (#4695).
#[test]
fn a_dimension_on_an_arc_facing_down_names_the_ends_as_the_file_has_them() {
    for normal in [Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.1, 0.0, -1.0)] {
        let mut d = Drawing::new_metric();
        let common = Common { extrusion: normal, ..Common::default() };
        let held = Arc { center: Vec3::new(30.0, 20.0, 0.0), radius: 10.0, start: 0.0, end: std::f64::consts::FRAC_PI_2 };
        let arc = d.add(&Space::Model, common, EntityKind::Arc(held)).unwrap();
        let links = vec![
            DimAssoc { point: "p13".into(), handle: arc, snap: AssocSnap::Start },
            DimAssoc { point: "p14".into(), handle: arc, snap: AssocSnap::End },
        ];
        let (start, end) = (Vec3::new(40.0, 20.0, 0.0), Vec3::new(30.0, 30.0, 0.0));
        let dm = dim(DimKind::Aligned, Vec3::new(45.0, 35.0, 0.0), start, end, Vec3::ZERO, Vec3::ZERO, links.clone());
        let h = d.add(&Space::Model, Common::default(), dm).unwrap();

        let text = write_dxf(&d);
        // The ends of the arc as the file draws it.
        let rec = records(&text).into_iter().find(|r| r[0].1 == "ARC").expect("the arc");
        let real = |code: i32| rec.iter().find(|(c, _)| *c == code).and_then(|(_, v)| v.parse::<f64>().ok()).unwrap_or(0.0);
        let plane = Mat4::ocs(Vec3::new(real(210), real(220), if rec.iter().any(|(c, _)| *c == 230) { real(230) } else { 1.0 }));
        let at = |angle: f64| {
            plane.apply(Vec3::new(real(10) + real(40) * angle.to_radians().cos(), real(20) + real(40) * angle.to_radians().sin(), real(30)))
        };
        let refs = point_refs(&dimassoc(&text, h).expect("a DIMASSOC"));
        for ((r, held_at), held_angle) in refs.iter().zip([start, end]).zip([0.0, std::f64::consts::FRAC_PI_2]) {
            let named_angle = if int(r, 72) == Some(13) { real(50) } else { real(51) };
            // Facing down, the file's angles are the held ones seen from below: 180 degrees minus them.
            let expected = cadcraft_geom::norm_angle(std::f64::consts::PI - held_angle).to_degrees();
            assert!((named_angle - expected).abs() < 1e-9, "{normal:?}: {r:?} names the angle {named_angle}, the point is at {expected}");
            // A plane of exactly 0,0,-1 holds the points where the file draws them; a tilted one holds
            // its arc as the reader turned it, so only the angle above says which end it names.
            if normal.x == 0.0 {
                let named = at(named_angle);
                assert!((named - held_at).len() < 1e-9, "{normal:?}: {r:?} is at {named:?}, the dimension at {held_at:?}");
            }
        }
        assert_eq!(refs.len(), 2, "{normal:?}");

        let back = read_dxf(without_cadcraft_xdata(&text).as_bytes()).expect("read");
        assert_eq!(assoc_of(&back, h), links, "{normal:?}");
        let EntityKind::Arc(a) = &back.entity(arc).unwrap().kind else { panic!("the arc") };
        assert!((a.start - 0.0).abs() < 1e-9 && (a.end - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{normal:?}: {a:?}");
    }
}

/// A dimension on the ends of a tilted arc facing down reads back, from DXF and through DWG, naming the
/// same ends as held, and the arc keeps its angles and its plane.
#[test]
fn a_dimension_on_a_tilted_arc_facing_down_reads_back_the_same_in_dxf_and_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    for normal in [Vec3::new(0.1, 0.0, -1.0), Vec3::new(0.0, -0.6, -0.8)] {
        let mut d = Drawing::new_metric();
        let common = Common { extrusion: normal, ..Common::default() };
        let held = Arc { center: Vec3::new(30.0, 20.0, 0.0), radius: 10.0, start: 0.2, end: 1.9 };
        let (centre, radius) = (held.center, held.radius);
        let arc = d.add(&Space::Model, common, EntityKind::Arc(held)).unwrap();
        let links = vec![
            DimAssoc { point: "p13".into(), handle: arc, snap: AssocSnap::Start },
            DimAssoc { point: "p14".into(), handle: arc, snap: AssocSnap::End },
        ];
        let dm = dim(
            DimKind::Aligned,
            Vec3::new(45.0, 35.0, 0.0),
            Vec3::new(40.0, 20.0, 0.0),
            Vec3::new(30.0, 30.0, 0.0),
            Vec3::ZERO,
            Vec3::ZERO,
            links.clone(),
        );
        let h = d.add(&Space::Model, Common::default(), dm).unwrap();

        let plain = without_cadcraft_xdata(&write_dxf(&d));
        let dwg = craft_dwg::dxf_to_dwg_as(plain.as_bytes(), Version::R2018.code()).unwrap();
        for (back, via) in [(read_dxf(plain.as_bytes()).expect("read"), "DXF"), (read(&dwg, "tilted.dwg").expect("read"), "DWG")] {
            assert_eq!(assoc_of(&back, h), links, "{normal:?} {via}");
            let EntityKind::Arc(a) = &back.entity(arc).unwrap().kind else { panic!("the arc") };
            assert!((a.start - 0.2).abs() < 1e-9 && (a.end - 1.9).abs() < 1e-9, "{normal:?} {via}: {a:?}");
            assert!((a.center - centre).len() < 1e-9 && (a.radius - radius).abs() < 1e-9, "{normal:?} {via}: {a:?}");
            // The file holds the direction of the normal, not its length.
            let n = back.entity(arc).unwrap().common.extrusion;
            let unit = |v: Vec3| Vec3::new(v.x / v.len(), v.y / v.len(), v.z / v.len());
            assert!((unit(n) - unit(normal)).len() < 1e-9, "{normal:?} {via}: {n:?}");
        }
    }
}

/// A nearest-point link on an arc gives its angle (group 40) as the arc is written: one facing down
/// is written as seen from below, so the angle held (as seen from above) is turned the same way (#4695).
#[test]
fn a_nearest_point_link_on_an_arc_facing_down_is_written_at_the_angle_the_arc_has() {
    for (normal, held_angle) in [(Vec3::Z, 0.3), (Vec3::new(0.0, 0.0, -1.0), 0.3), (Vec3::new(0.1, 0.0, -1.0), 1.2)] {
        let mut d = Drawing::new_metric();
        let common = Common { extrusion: normal, ..Common::default() };
        let held = Arc { center: Vec3::new(30.0, 20.0, 0.0), radius: 10.0, start: 0.0, end: std::f64::consts::FRAC_PI_2 * 2.0 };
        let arc = d.add(&Space::Model, common, EntityKind::Arc(held)).unwrap();
        let links = vec![DimAssoc { point: "p13".into(), handle: arc, snap: AssocSnap::OnCircle { angle: held_angle } }];
        let on = Vec3::new(30.0 + 10.0 * held_angle.cos(), 20.0 + 10.0 * held_angle.sin(), 0.0);
        let dm = dim(DimKind::Aligned, Vec3::new(45.0, 35.0, 0.0), on, Vec3::new(30.0, 30.0, 0.0), Vec3::ZERO, Vec3::ZERO, links);
        let h = d.add(&Space::Model, Common::default(), dm).unwrap();

        let text = write_dxf(&d);
        let rec = records(&text).into_iter().find(|r| r[0].1 == "ARC").expect("the arc");
        let real = |code: i32| rec.iter().find(|(c, _)| *c == code).and_then(|(_, v)| v.parse::<f64>().ok()).unwrap_or(0.0);
        let plane = Mat4::ocs(Vec3::new(real(210), real(220), if rec.iter().any(|(c, _)| *c == 230) { real(230) } else { 1.0 }));
        let refs = point_refs(&dimassoc(&text, h).expect("a DIMASSOC"));
        assert_eq!(refs.len(), 1, "{normal:?}");
        let angle = string(&refs[0], 40).and_then(|v| v.parse::<f64>().ok()).expect("group 40");
        // Facing down, the angle is the held one seen from below.
        let expected = if normal.z < 0.0 { cadcraft_geom::norm_angle(std::f64::consts::PI - held_angle) } else { held_angle };
        assert!((angle - expected).abs() < 1e-9, "{normal:?}: group 40 is {angle}, it should be {expected}");
        let back = read_dxf(without_cadcraft_xdata(&text).as_bytes()).expect("read");
        let back_links = assoc_of(&back, h);
        let [DimAssoc { snap: AssocSnap::OnCircle { angle: back_angle }, .. }] = back_links.as_slice() else { panic!("{normal:?}: the link") };
        assert!((back_angle - held_angle).abs() < 1e-9, "{normal:?}: the link came back at {back_angle}, it was {held_angle}");
        // A plane of exactly 0,0,1 or 0,0,-1 holds the point where the file draws it.
        if normal.x == 0.0 {
            let named = plane.apply(Vec3::new(real(10) + real(40) * angle.cos(), real(20) + real(40) * angle.sin(), real(30)));
            assert!((named - on).len() < 1e-9, "{normal:?}: group 40 {angle} is at {named:?}, the dimension at {on:?}");
        }
    }
}
