//! OSOPTIONS applies to running snaps, overrides and cycling, and survives profile restores.

use cadcraft_doc::{Block, Common, Entity, EntityKind, Handle, Insert, Line, LwPolyline, Space};
use cadcraft_engine::snap::tracking::CursorQuery;
use cadcraft_engine::snap::{self, mode};
use cadcraft_engine::{Session, cmd::options};
use cadcraft_geom::{PolyVertex, Vec2, Vec3};
use serde_json::{Value, json};

/// Sets a variable through the same command path as an automation client.
fn set(s: &mut Session, name: &str, value: Value) {
    s.execute("setvar", &json!({"name": name, "value": value})).unwrap();
}

/// Reads the public variable value, including any compatibility alias.
fn get(s: &mut Session, name: &str) -> Value {
    s.execute("getvar", &json!({"name": name})).unwrap()["value"].clone()
}

/// Creates a linear dimension with extension-line tips outside the text padding.
fn fixture() -> (Session, Handle, Vec<Vec2>) {
    let mut s = Session::new();
    for (name, value) in [("DIMEXO", 0.4), ("DIMEXE", 0.6), ("DIMASZ", 0.2), ("DIMTXT", 0.2)] {
        set(&mut s, name, json!(value));
    }
    let r = s.execute("dimlinear", &json!({"p1": [0,0], "p2": [10,0], "at": [5,3]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Dimension(dm) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("dimension fixture") };
    let g = cadcraft_render::dimension_in(s.doc().unwrap(), dm);
    let points = g.extension_lines.iter().flat_map(|i| [*g.lines[*i].first().unwrap(), *g.lines[*i].last().unwrap()]).collect();
    (s, h, points)
}

/// Queries running snaps from slightly off the target, inside a small aperture.
fn pick(s: &mut Session, p: Vec2, modes: u32) -> Option<snap::SnapHit> {
    s.settings.osmode = modes;
    let q = CursorQuery { base: None, deferred: false, corner: false, aperture: 0.05, tol: 0.01, now: 0.0, shift: false };
    s.snap_cursor(p + Vec2::new(0.01, 0.01), &q).snap
}

/// Each bitcode round-trips, and changing the hatch alias only changes bit 1.
#[test]
fn bitcode_and_legacy_hatch_alias_are_synchronized() {
    let mut s = Session::new();
    assert_eq!(get(&mut s, "OSOPTIONS"), json!(7));
    for bits in 0..=7 {
        set(&mut s, "OSOPTIONS", json!(bits));
        assert_eq!(get(&mut s, "OSOPTIONS"), json!(bits));
        assert_eq!(get(&mut s, "OSNAPHATCH"), json!(i32::from(bits & 1 == 0)));
        set(&mut s, "OSNAPHATCH", json!(0));
        assert_eq!(get(&mut s, "OSOPTIONS"), json!(bits | 1));
        set(&mut s, "OSNAPHATCH", json!(1));
        assert_eq!(get(&mut s, "OSOPTIONS"), json!(bits & !1));
    }
    s.cmdline("osoptions 7").unwrap();
    assert!(s.running.is_none());
    assert_eq!(get(&mut s, "OSOPTIONS"), json!(7));
    assert_eq!(s.execute("sysvars", &json!({})).unwrap()["OSOPTIONS"], json!(7));
}

/// A malformed bitcode leaves the profile intact, even in a batch with a valid alias update.
#[test]
fn invalid_bitcodes_do_not_change_preferences() {
    let mut s = Session::new();
    set(&mut s, "OSOPTIONS", json!(6));
    let before = options::profile(&s);
    for value in [json!(-1), json!(8), json!(u64::MAX), json!(1.5), json!("NaN"), json!("9999999999999999999999999"), json!(null), json!([])] {
        assert!(s.execute("setvar", &json!({"name": "OSOPTIONS", "value": value})).is_err());
        assert_eq!(options::profile(&s), before);
        assert!(s.execute("options", &json!({"OSNAPHATCH": 0, "OSOPTIONS": value})).is_err());
        assert_eq!(options::profile(&s), before);
    }
}

/// Restoring a legacy profile honors its hatch choice. A valid OSOPTIONS value takes precedence.
#[test]
fn profiles_migrate_restore_reset_and_resolve_alias_conflicts() {
    let mut s = Session::new();
    options::restore(&mut s, &json!({"OSNAPHATCH": 1}));
    assert_eq!(get(&mut s, "OSOPTIONS"), json!(6), "old profiles keep their hatch choice and new default dimension filter");
    options::apply(&mut s, &json!({" osoptions ": 3, "osnaphatch": 1})).unwrap();
    assert_eq!(get(&mut s, "OSOPTIONS"), json!(3), "canonical setting wins regardless of case/order");
    let saved = options::profile(&s);
    let mut restored = Session::new();
    options::restore(&mut restored, &saved);
    assert_eq!(options::profile(&restored), saved);
    options::restore(&mut restored, &json!({"OSOPTIONS": 5, "osnaphatch": 1}));
    assert_eq!(get(&mut restored, "OSOPTIONS"), json!(5));
    options::restore(&mut restored, &json!({"OSOPTIONS": 9, "OSNAPHATCH": 1}));
    assert_eq!(get(&mut restored, "OSOPTIONS"), json!(4), "invalid new setting falls back to the valid alias");
    restored.execute("options", &json!({"reset": true})).unwrap();
    assert_eq!(get(&mut restored, "OSOPTIONS"), json!(7));
}

/// Cycling applies the same endpoint filter as running snaps, including beside other geometry.
#[test]
fn only_extension_endpoints_are_filtered_and_cycling_obeys_the_filter() {
    let (mut s, _, points) = fixture();
    for p in points {
        assert!(pick(&mut s, p, mode::END).is_none(), "default filters {p:?}");
        let modes = s.settings.object_snap_modes(mode::END | mode::MID);
        assert!(cadcraft_engine::pointmod::snap_candidates(s.doc().unwrap(), &Space::Model, p, 0.05, modes, None, false).is_empty());
        set(&mut s, "OSOPTIONS", json!(3));
        assert_eq!(pick(&mut s, p, mode::END).unwrap_or_else(|| panic!("enabled endpoint missing at {p:?}")).point, p);
        set(&mut s, "OSOPTIONS", json!(7));
    }
    assert_eq!(pick(&mut s, Vec2::new(10.0, 3.0), mode::END).unwrap().point, Vec2::new(10.0, 3.0));
    assert_eq!(pick(&mut s, Vec2::ZERO, mode::NOD).unwrap().point, Vec2::ZERO);
    assert_eq!(pick(&mut s, Vec2::new(0.0, 2.0), mode::MID).unwrap().point, Vec2::new(0.0, 2.0));
    assert!(pick(&mut s, Vec2::new(0.0, 1.0), mode::NEA).is_some());
    // Coincident real geometry remains a valid endpoint; the filter applies to the dimension only.
    let p = Vec2::new(0.0, 3.6);
    s.execute("line", &json!({"points": [[p.x,p.y], [-2,4]]})).unwrap();
    assert!(pick(&mut s, p, mode::END).unwrap().point.near(p, 1e-9));
}

#[test]
fn extension_tracking_respects_dimension_endpoint_filter() {
    // Toggle the hatch bit as well to exercise both the reused and separately gathered geometry.
    for bits in [7, 6, 3, 2] {
        let (mut s, _, points) = fixture();
        set(&mut s, "OSOPTIONS", json!(bits));
        s.settings.osmode = mode::END | mode::EXT;
        let tip = points[1];
        let ordinary = Vec2::new(20.0, 3.0);
        s.execute("line", &json!({"points": [[ordinary.x,ordinary.y], [25,3]]})).unwrap();
        let mut q = CursorQuery { base: None, deferred: false, corner: false, aperture: 0.05, tol: 0.01, now: 0.0, shift: false };
        for (point, eligible) in [(tip, bits & 4 == 0), (ordinary, true)] {
            s.tracking.clear();
            s.snap_cursor(point, &q);
            q.now += snap::tracking::DWELL + 0.1;
            s.snap_cursor(point, &q);
            let acquired =
                s.tracking.acquired.iter().any(|a| matches!(a, snap::tracking::Acquired::Point { at, ext: Some(_), .. } if at.near(point, 1e-9)));
            assert_eq!(acquired, eligible, "extension path at {point:?} with OSOPTIONS={bits}");
        }
    }
}

/// An excluded override keeps the point prompt open until a valid snap can be picked.
#[test]
fn typed_endpoint_override_uses_the_same_filter() {
    let (mut s, _, points) = fixture();
    let p = points[0];
    s.cmdline("line").unwrap();
    s.cmdline("end").unwrap();
    for rejected in [p, Vec2::new(50.0, 50.0)] {
        s.cmdline(&format!("{},{}", rejected.x, rejected.y)).unwrap();
        assert!(s.prompt_text().ends_with("Endpoint of:"));
        assert!(s.log.last().unwrap().contains("No Endpoint"));
    }
    set(&mut s, "OSOPTIONS", json!(3));
    s.cmdline(&format!("{},{}", p.x + 0.01, p.y)).unwrap();
    assert_eq!(s.current_prompt().unwrap().base, Some(p));
    assert_eq!(s.snap_override(), None);
    s.cancel();
}

/// Compares imported block lines with the geometry derived from the dimension definition.
#[test]
fn imported_dimension_blocks_filter_extension_lines_but_keep_dimension_lines() {
    let (mut s, h, _) = fixture();
    let d = s.doc_mut().unwrap();
    let EntityKind::Dimension(dm) = &d.entity(h).unwrap().kind else { panic!("dimension fixture") };
    let mut g = cadcraft_render::dimension_in(d, dm);
    let extension = &mut g.lines[g.extension_lines[0]];
    let direction = (extension[1] - extension[0]).normalized();
    extension[1] += direction;
    let end = extension[1];
    let points: Vec<_> = g.extension_lines.iter().flat_map(|&i| [g.lines[i][0], g.lines[i][1]]).collect();
    let mut block = Block::new("DIMGEOM");
    for line in &g.lines {
        for pair in line.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            block.entities.push(Entity {
                handle: d.new_handle(),
                common: Common::default(),
                kind: EntityKind::Line(Line { a: Vec3::new(a.x, a.y, 0.0), b: Vec3::new(b.x, b.y, 0.0) }),
            });
        }
    }
    // A separate segment in the same dimension block lies on the extension's infinite axis,
    // but beyond its actual endpoints; it remains a normal Endpoint target.
    let separate = end + direction * 2.0;
    let other = end + direction * 3.0;
    block.entities.push(Entity {
        handle: d.new_handle(),
        common: Common::default(),
        kind: EntityKind::Line(Line { a: Vec3::new(separate.x, separate.y, 0.0), b: Vec3::new(other.x, other.y, 0.0) }),
    });
    d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
    d.model.modify(h, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some("DIMGEOM".into());
        }
    });
    for p in points {
        assert!(pick(&mut s, p, mode::END).is_none());
        set(&mut s, "OSOPTIONS", json!(3));
        assert_eq!(pick(&mut s, p, mode::END).unwrap().point, p);
        set(&mut s, "OSOPTIONS", json!(7));
    }
    assert_eq!(pick(&mut s, Vec2::new(10.0, 3.0), mode::END).unwrap().point, Vec2::new(10.0, 3.0));
    assert!(pick(&mut s, separate, mode::END).is_some_and(|hit| hit.point.near(separate, 1e-9)), "a disjoint collinear segment stays snappable");
    let modes = s.settings.object_snap_modes(mode::END);
    assert!(snap::osnap_all(s.doc().unwrap(), &Space::Model, end, 0.05, modes, None, false).is_empty());
    s.cmdline("line").unwrap();
    s.cmdline("end").unwrap();
    s.cmdline(&format!("{},{}", end.x, end.y)).unwrap();
    assert!(s.prompt_text().ends_with("Endpoint of:"));
    set(&mut s, "OSOPTIONS", json!(3));
    s.cmdline(&format!("{},{}", end.x, end.y)).unwrap();
    assert_eq!(s.current_prompt().unwrap().base, Some(end));
}

#[test]
fn imported_dimension_inside_a_transformed_insert_filters_only_its_extension_endpoints() {
    let (mut s, h, points) = fixture();
    let d = s.doc_mut().unwrap();
    let mut entity = std::sync::Arc::unwrap_or_clone(d.model.remove(h).unwrap());
    let EntityKind::Dimension(dm) = &mut entity.kind else { panic!("dimension fixture") };
    let geometry = cadcraft_render::dimension_in(d, dm);
    let offset = Vec3::new(4.0, 2.0, 0.0);
    let mut dim_block = Block::new("DIMGEOM");
    for line in &geometry.lines {
        for pair in line.windows(2) {
            let [a, b] = [pair[0], pair[1]].map(|p| Vec3::new(p.x, p.y, 0.0) - offset);
            dim_block.entities.push(Entity { handle: d.new_handle(), common: Common::default(), kind: EntityKind::Line(Line { a, b }) });
        }
    }
    dm.block = Some(dim_block.name.clone());
    dm.insertion_point = offset;
    d.blocks.insert(dim_block.name.clone(), std::sync::Arc::new(dim_block));

    let mut part = Block::new("PART");
    part.base = Vec3::new(2.0, 1.0, 0.0);
    part.entities.push(entity);
    // This ordinary line lies on the same axis as one of the extension lines.
    let ordinary_end = Vec3::new(0.0, 5.0, 0.0);
    part.entities.push(Entity {
        handle: d.new_handle(),
        common: Common::default(),
        kind: EntityKind::Line(Line { a: ordinary_end, b: Vec3::new(0.0, 6.0, 0.0) }),
    });
    let insert =
        Insert { block: part.name.clone(), insert: Vec3::new(80.0, 30.0, 0.0), scale: Vec3::new(2.0, 0.5, 1.0), rotation: 0.7, ..Insert::default() };
    let transform = insert.transform(part.base.xy());
    d.blocks.insert(part.name.clone(), std::sync::Arc::new(part));
    let reference = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();

    for bits in [3, 7] {
        set(&mut s, "OSOPTIONS", json!(bits));
        for &p in &points {
            let p = transform.apply(p);
            let hit = pick(&mut s, p, mode::END);
            if bits == 7 {
                assert!(hit.is_none(), "nested extension endpoint at {p:?}: {hit:?}");
            } else {
                assert!(hit.is_some_and(|h| h.point.near(p, 1e-9)), "missing nested extension endpoint at {p:?}");
            }
        }
        for p in [Vec2::new(10.0, 3.0), ordinary_end.xy()] {
            let p = transform.apply(p);
            let hit = pick(&mut s, p, mode::END).expect("visible endpoint");
            assert!(hit.point.near(p, 1e-9), "wrong endpoint at {p:?}");
            assert_eq!(hit.source.map(|source| source.handle), Some(reference), "the snap retains its containing reference");
        }
    }
    let p = transform.apply(ordinary_end.xy());
    let modes = s.settings.object_snap_modes(mode::END);
    let frozen = ["0".to_string()];
    assert!(snap::osnap_all_with_frozen(s.doc().unwrap(), &Space::Model, p, 0.05, modes, None, false, &frozen).is_empty());
}

/// Covers imported blocks containing a mix of extension and dimension segments in one entity.
#[test]
fn imported_dimension_polylines_filter_each_transformed_segment() {
    for (nested, insertion) in [(false, Vec2::ZERO), (true, Vec2::ZERO), (true, Vec2::new(4.0, 2.0))] {
        let (mut s, h, points) = fixture();
        let d = s.doc_mut().unwrap();
        // One polyline contains both extension lines, their overshoots, and the main line.
        let vertices = [(0.0, 0.4), (0.0, 3.6), (0.0, 3.0), (10.0, 3.0), (10.0, 3.6), (10.0, 0.4)]
            .into_iter()
            .map(|(x, y)| {
                let p = Vec2::new(x, y) - insertion;
                PolyVertex::new(if nested { Vec2::new(p.y, 10.0 - p.x) } else { p })
            })
            .collect();
        let entity = Entity {
            handle: d.new_handle(),
            common: Common::default(),
            kind: EntityKind::LwPolyline(LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false }),
        };
        let mut block = Block::new("DIMGEOM");
        if nested {
            let mut inner = Block::new("DIM_POLYLINE");
            inner.entities.push(entity);
            d.blocks.insert(inner.name.clone(), std::sync::Arc::new(inner));
            block.entities.push(Entity {
                handle: d.new_handle(),
                common: Common::default(),
                kind: EntityKind::Insert(Insert {
                    block: "DIM_POLYLINE".into(),
                    insert: Vec3::new(10.0, 0.0, 0.0),
                    scale: Vec3::new(1.0, 1.0, 1.0),
                    rotation: std::f64::consts::FRAC_PI_2,
                    attribs: Vec::new(),
                    cols: 1,
                    rows: 1,
                    col_spacing: 0.0,
                    row_spacing: 0.0,
                    clip: None,
                }),
            });
        } else {
            block.entities.push(entity);
        }
        d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
        d.model.modify(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = Some("DIMGEOM".into());
                dm.insertion_point = Vec3::new(insertion.x, insertion.y, 0.0);
            }
        });
        for bits in [3, 7] {
            set(&mut s, "OSOPTIONS", json!(bits));
            for &p in &points {
                let hit = pick(&mut s, p, mode::END);
                let modes = s.settings.object_snap_modes(mode::END);
                let cycling = cadcraft_engine::pointmod::snap_candidates(s.doc().unwrap(), &Space::Model, p, 0.05, modes, None, false);
                if bits == 7 {
                    assert!(hit.is_none(), "filtered endpoint {p:?}, nested={nested}: {hit:?}");
                    assert!(cycling.is_empty(), "filtered endpoint offered by cycling at {p:?}, nested={nested}");
                } else {
                    assert!(hit.unwrap().point.near(p, 1e-9));
                    assert!(cycling.iter().any(|hit| hit.point.near(p, 1e-9)));
                }
            }
            for p in [Vec2::new(0.0, 3.0), Vec2::new(10.0, 3.0)] {
                assert!(pick(&mut s, p, mode::END).unwrap().point.near(p, 1e-9), "main-line endpoint, nested={nested}");
            }
            assert_eq!(pick(&mut s, Vec2::ZERO, mode::NOD).unwrap().point, Vec2::ZERO);
            assert!(pick(&mut s, Vec2::new(0.0, 2.0), mode::MID).unwrap().point.near(Vec2::new(0.0, 2.0), 1e-9));
            assert!(pick(&mut s, Vec2::new(0.0, 1.0), mode::NEA).is_some());
        }
    }
}

/// The spatial index includes extension tips even when DIMEXE exceeds the usual text padding.
#[test]
fn indexed_dimensions_include_extension_tips_outside_text_padding() {
    let (mut s, _, points) = fixture();
    for i in 0..300 {
        let x = 100.0 + f64::from(i);
        s.doc_mut()
            .unwrap()
            .add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 10.0, 0.0) }))
            .unwrap();
    }
    for p in points {
        assert!(pick(&mut s, p, mode::END).is_none());
        set(&mut s, "OSOPTIONS", json!(3));
        assert_eq!(pick(&mut s, p, mode::END).unwrap().point, p);
        set(&mut s, "OSOPTIONS", json!(7));
    }
}

/// Extension fragments keep their filter after a DIMBREAK, while radial center marks stay snappable.
#[test]
fn broken_extension_lines_keep_the_filter_and_radial_centre_marks_are_unaffected() {
    let (mut s, h, _) = fixture();
    s.doc_mut().unwrap().model.modify(h, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.marks.breaks.push(cadcraft_doc::DimBreak { at: Vec3::new(0.0, 2.0, 0.0), size: 0.4, auto: false });
        }
    });
    for p in [Vec2::new(0.0, 1.8), Vec2::new(0.0, 2.2)] {
        assert!(pick(&mut s, p, mode::END).is_none());
        set(&mut s, "OSOPTIONS", json!(3));
        assert!(pick(&mut s, p, mode::END).unwrap().point.near(p, 1e-9));
        set(&mut s, "OSOPTIONS", json!(7));
    }
    let mut s = Session::new();
    s.execute("dimradius", &json!({"center": [0,0], "point": [3,0], "at": [6,0]})).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Dimension(dm) = &d.model.iter().last().unwrap().kind else { panic!("radius fixture") };
    let g = cadcraft_render::dimension_in(d, dm);
    let ends: Vec<Vec2> = g.lines_of(cadcraft_render::LineRole::Ext).flat_map(|l| [*l.first().unwrap(), *l.last().unwrap()]).collect();
    assert!(!ends.is_empty());
    for p in ends {
        assert!(pick(&mut s, p, mode::END).unwrap().point.near(p, 1e-9));
    }
}

#[test]
fn hatch_bit_controls_running_snaps_and_legacy_alias() {
    let mut s = Session::new();
    let r = s.execute("rectang", &json!({"p1": [0,0], "p2": [10,5]})).unwrap();
    s.execute("hatch", &json!({"handles": [r["handle"]]})).unwrap();
    s.execute("erase", &json!({"handles": [r["handle"]]})).unwrap();
    let p = Vec2::new(10.0, 5.0);
    assert!(pick(&mut s, p, mode::END).is_none());
    set(&mut s, "OSOPTIONS", json!(6));
    assert_eq!(pick(&mut s, p, mode::END).unwrap().point, p);
    set(&mut s, "OSNAPHATCH", json!(0));
    assert!(pick(&mut s, p, mode::END).is_none());
}

#[test]
fn negative_z_bit_is_preserved_without_filtering_ordinary_2d_snaps() {
    let mut s = Session::new();
    s.doc_mut()
        .unwrap()
        .add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, -2.0), b: Vec3::new(10.0, 0.0, -2.0) }))
        .unwrap();
    for bits in [0, 2] {
        set(&mut s, "OSOPTIONS", json!(bits));
        assert_eq!(pick(&mut s, Vec2::ZERO, mode::END).unwrap().point, Vec2::ZERO);
    }
}
