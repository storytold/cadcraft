//! XCLIP boundaries (gap F2) through DXF and DWG: SPATIAL_FILTER objects in the references'
//! ACAD_FILTER extension dictionaries.

use std::sync::Arc;

use cadcraft_doc::{Block, ClipBoundary, Common, Drawing, Entity, EntityKind, Handle, Insert, Line, Space};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::{SaveOptions, read, write_with};
use craft_dxf::Version;

fn drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    let mut block = Block::new("Plan");
    block.entities.push(Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::new(-10.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) })));
    block.entities.push(Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::new(0.0, -10.0, 0.0), b: Vec3::new(0.0, 10.0, 0.0) })));
    d.blocks.insert(block.name.clone(), Arc::new(block));
    let clips = [
        // A rectangle on a moved, scaled, rotated reference.
        (Vec3::new(10.0, 20.0, 0.0), 2.0, 0.3, ClipBoundary::new(vec![Vec2::new(-2.0, -1.0), Vec2::new(2.0, 1.0)])),
        // A triangle, inverted.
        (
            Vec3::new(100.0, 0.0, 0.0),
            1.0,
            0.0,
            ClipBoundary { inverted: true, ..ClipBoundary::new(vec![Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(0.0, 5.0)]) },
        ),
        // Turned off.
        (
            Vec3::new(200.0, 0.0, 0.0),
            0.5,
            1.0,
            ClipBoundary { enabled: false, ..ClipBoundary::new(vec![Vec2::new(-3.0, -3.0), Vec2::new(3.0, 3.0)]) },
        ),
    ];
    for (at, scale, rotation, clip) in clips {
        let ins = Insert { block: "Plan".into(), insert: at, scale: Vec3::new(scale, scale, 1.0), rotation, clip: Some(clip), ..Insert::default() };
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    }
    // An unclipped reference stays unclipped.
    d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "Plan".into(), ..Insert::default() })).unwrap();
    d
}

fn clips(d: &Drawing) -> Vec<Option<ClipBoundary>> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i.clip.clone()),
            _ => None,
        })
        .collect()
}

fn same(a: &[Option<ClipBoundary>], b: &[Option<ClipBoundary>]) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        match (x, y) {
            (None, None) => {}
            (Some(x), Some(y)) => {
                assert_eq!((x.enabled, x.inverted, x.points.len()), (y.enabled, y.inverted, y.points.len()));
                for (p, q) in x.points.iter().zip(&y.points) {
                    assert!(p.near(*q, 1e-9), "{p:?} {q:?}");
                }
            }
            _ => panic!("{x:?} != {y:?}"),
        }
    }
}

fn save(d: &Drawing, name: &str, version: Version) -> Vec<u8> {
    cadcraft_io::dwg_worker::allow_in_process();
    write_with(d, name, &SaveOptions { version: Some(version), ..Default::default() }).unwrap()
}

#[test]
fn clips_round_trip_through_dxf() {
    let d = drawing();
    let bytes = save(&d, "a.dxf", Version::R2018);
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert_eq!(text.matches("SPATIAL_FILTER").count(), 3, "one filter per clipped reference");
    assert!(text.contains("ACAD_FILTER"));
    // No filter has group 290: the reference app discards a DXF whose filter has one. The
    // inverted triangle's filter has its record instead, in the filter's extension dictionary.
    let filters: Vec<&str> = text.split("\r\nSPATIAL_FILTER\r\n").skip(1).map(|f| f.split("\r\n  0\r\n").next().unwrap_or("")).collect();
    assert_eq!(filters.len(), 3);
    assert!(!filters.iter().any(|f| f.contains("\r\n290\r\n")), "{filters:?}");
    assert_eq!(filters.iter().filter(|f| f.contains("{ACAD_XDICTIONARY")).count(), 1, "{filters:?}");
    assert_eq!(text.matches("ACAD_XREC_ROUNDTRIP").count(), 1);
    assert!(text.contains("ACAD_INVERTEDCLIP_ROUNDTRIP\r\n") && text.contains("ACAD_INVERTEDCLIP_ROUNDTRIP_COMPARE\r\n"));
    let first = read(&bytes, "a.dxf").unwrap();
    same(&clips(&first), &clips(&d));
    // The model owns the filters now: nothing of them is left as foreign data.
    assert!(!first.foreign.objects.iter().any(|o| o.kind == "SPATIAL_FILTER"));
    for v in [Version::R2000, Version::R2004, Version::R2010, Version::R2018] {
        let back = read(&save(&first, "a.dxf", v), "a.dxf").unwrap();
        same(&clips(&back), &clips(&d));
        assert_eq!(back.model.len(), first.model.len(), "{}", v.year());
        assert!(!back.foreign.objects.iter().any(|o| o.kind == "SPATIAL_FILTER"), "{}", v.year());
        let again = String::from_utf8(save(&back, "a.dxf", v)).unwrap();
        assert_eq!(again.matches("SPATIAL_FILTER").count(), 3, "no duplicate filters on resave");
        assert_eq!(again.matches("ACAD_XREC_ROUNDTRIP").count(), 1, "no duplicate records on resave");
    }
}

#[test]
fn clips_round_trip_through_dwg() {
    let d = drawing();
    let first = read(&save(&d, "a.dxf", Version::R2018), "a.dxf").unwrap();
    for v in [Version::R2004, Version::R2010, Version::R2018] {
        let back = read(&save(&first, "a.dwg", v), "a.dwg").unwrap();
        same(&clips(&back), &clips(&d));
        assert_eq!(back.model.len(), first.model.len(), "{}", v.year());
        let blk = |d: &Drawing| d.block("Plan").map(|b| b.entities.len());
        assert_eq!(blk(&back), blk(&first), "{}", v.year());
    }
}

#[test]
fn deleting_a_clip_read_from_a_file_removes_its_filter() {
    let mut d = read(&save(&drawing(), "a.dxf", Version::R2018), "a.dxf").unwrap();
    let hs: Vec<Handle> = d.model.iter().filter(|e| matches!(&e.kind, EntityKind::Insert(i) if i.clip.is_some())).map(|e| e.handle).collect();
    for h in &hs {
        d.modify_entity(*h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.clip = None;
            }
        })
        .unwrap();
    }
    let text = String::from_utf8(save(&d, "a.dxf", Version::R2018)).unwrap();
    assert!(!text.contains("SPATIAL_FILTER") && !text.contains("ACAD_XREC_ROUNDTRIP"));
    assert!(clips(&read(text.as_bytes(), "a.dxf").unwrap()).iter().all(Option::is_none));
}

#[test]
fn filter_matrices_are_the_inverse_reference_transform() {
    // A reference at (150, 0), unrotated: the inverse moves by -150; vertices in drawing units.
    let mut d = Drawing::new_metric();
    let mut block = Block::new("P");
    block.entities.push(Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0) })));
    d.blocks.insert("P".into(), Arc::new(block));
    let clip = ClipBoundary::new(vec![Vec2::new(20.0, 20.0), Vec2::new(80.0, 20.0), Vec2::new(80.0, 80.0), Vec2::new(20.0, 80.0)]);
    let h = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert { block: "P".into(), insert: Vec3::new(150.0, 0.0, 0.0), clip: Some(clip), ..Insert::default() }),
        )
        .unwrap();
    // Read back without CADCraft taking the filter: look at the DXF groups.
    let text = String::from_utf8(save(&d, "a.dxf", Version::R2018)).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.windows(2).position(|w| w[0] == "0" && w[1] == "SPATIAL_FILTER").unwrap();
    let end = (at + 2..lines.len()).step_by(2).find(|i| lines[*i] == "0").unwrap();
    let rec = &lines[at..end];
    let values = |code: &str| -> Vec<f64> { rec.chunks(2).filter(|w| w[0] == code).map(|w| w[1].parse().unwrap()).collect() };
    assert_eq!(values("70"), vec![4.0]);
    assert_eq!(values("10"), vec![170.0, 230.0, 230.0, 170.0]);
    assert_eq!(
        values("40"),
        vec![1.0, 0.0, 0.0, -150.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
    );
    let _ = h;
}

#[test]
fn hostile_spatial_filters_do_not_panic() {
    let text = String::from_utf8(save(&drawing(), "a.dxf", Version::R2018)).unwrap();
    // Vertex counts, coordinates and matrices replaced by nonsense.
    for (from, to) in [(" 70\n3\n", " 70\n999999999\n"), ("\n 40\n1.0\n", "\n 40\nnan\n"), ("\n 10\n", "\n 10\n1e999\n 10\n")] {
        let bad = text.replacen(from, to, 1);
        let _ = read(bad.as_bytes(), "a.dxf");
    }
}

/// Verifies that a `SPATIAL_FILTER` with a non-identity boundary transform matrix is preserved
/// across DXF and DWG round-trips (R2004, R2010, R2018), while a sheared filter stays foreign.
#[test]
fn spatial_filter_with_non_identity_boundary_transform_round_trips() {
    let mut d = Drawing::new_metric();
    let mut block = Block::new("P");
    block.entities.push(Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 100.0, 0.0) })));
    d.blocks.insert("P".into(), Arc::new(block));
    let clip = ClipBoundary::new(vec![Vec2::new(20.0, 20.0), Vec2::new(80.0, 80.0)]);
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(Insert { block: "P".into(), insert: Vec3::new(150.0, 0.0, 0.0), clip: Some(clip), ..Insert::default() }),
    )
    .unwrap();
    let text = String::from_utf8(save(&d, "a.dxf", Version::R2018)).unwrap();

    let mut lines: Vec<String> = text.lines().map(|l| l.trim().to_string()).collect();
    let at = lines.windows(2).position(|w| w[0] == "0" && w[1] == "SPATIAL_FILTER").unwrap();
    let end = (at + 2..lines.len()).step_by(2).find(|i| lines[*i] == "0").unwrap();

    let mut g40_indices = Vec::new();
    for i in (at..end).step_by(2) {
        if lines[i] == "40" {
            g40_indices.push(i + 1);
        }
    }
    let g11 = (at..end).step_by(2).find(|i| lines[*i] == "11").unwrap() + 1;
    let g21 = (at..end).step_by(2).find(|i| lines[*i] == "21").unwrap() + 1;
    assert_eq!(g40_indices.len(), 24);
    // Group 40 stores two 3x4 matrices row by row:
    // Matrix 1 (elements 0..11): inverse insert transform
    // Matrix 2 (elements 12..23): boundary transform
    // Index 15 = Matrix 2 row 0, col 3 (Tx translation)
    // Index 19 = Matrix 2 row 1, col 3 (Ty translation)
    lines[g40_indices[15]] = "10.0".to_string();
    lines[g40_indices[19]] = "5.0".to_string();
    // The clip boundary frame's origin (groups 11/21/31) is where the boundary transform maps
    // (0, 0) in boundary space back to WCS: the inverse of that translation.
    lines[g11] = "-10.0".to_string();
    lines[g21] = "-5.0".to_string();

    let mutated = lines.join("\r\n") + "\r\n";
    let loaded = read(mutated.as_bytes(), "a.dxf").unwrap();
    let loaded_clips = clips(&loaded);
    let ins_clip = loaded_clips[0].as_ref().expect("clip must be preserved");
    assert!(ins_clip.points[0].near(Vec2::new(10.0, 15.0), 1e-9));
    assert!(ins_clip.points[1].near(Vec2::new(70.0, 75.0), 1e-9));

    // The diagonal line (0,0)-(100,100) moved by (150,0) is clipped to block-space
    // (10,15)-(70,75): its visible bounds are (160,15)-(220,75) in the drawing.
    let visible = |d: &Drawing| cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default()).bounds;
    let shown = visible(&loaded);
    assert!(
        shown.min.near(Vec2::new(160.0, 15.0), 1e-6) && shown.max.near(Vec2::new(220.0, 75.0), 1e-6),
        "visible region with the nonzero clip origin: {shown:?}"
    );

    // An origin that disagrees with the boundary transform must leave the filter foreign
    // instead of clipping at another place.
    let mut wrong_origin = lines.clone();
    wrong_origin[g11] = "0.0".to_string();
    wrong_origin[g21] = "0.0".to_string();
    let wrong = read((wrong_origin.join("\r\n") + "\r\n").as_bytes(), "a.dxf").unwrap();
    assert!(clips(&wrong)[0].is_none(), "a conflicting clip origin must not be applied");
    assert!(
        wrong.foreign.objects.iter().any(|o| o.kind.eq_ignore_ascii_case("SPATIAL_FILTER")),
        "a conflicting SPATIAL_FILTER must be preserved in foreign objects"
    );

    for v in [Version::R2004, Version::R2010, Version::R2018] {
        let dxf_back = read(&save(&loaded, "resaved.dxf", v), "resaved.dxf").unwrap();
        same(&clips(&dxf_back), &clips(&loaded));
        let shown_dxf = visible(&dxf_back);
        assert!(shown_dxf.min.near(shown.min, 1e-6) && shown_dxf.max.near(shown.max, 1e-6), "DXF {}: {shown_dxf:?}", v.year());

        let dwg_back = read(&save(&loaded, "resaved.dwg", v), "resaved.dwg").unwrap();
        same(&clips(&dwg_back), &clips(&loaded));
        let shown_dwg = visible(&dwg_back);
        assert!(shown_dwg.min.near(shown.min, 1e-6) && shown_dwg.max.near(shown.max, 1e-6), "DWG {}: {shown_dwg:?}", v.year());
    }
    // Saving writes the canonical origin (the boundary transform is a rotation or identity, so
    // its frame origin is (0, 0)) while keeping the same clipped outline.
    let resaved = String::from_utf8(save(&loaded, "resaved.dxf", Version::R2018)).unwrap();
    assert_eq!(raw_filter_origins(&resaved), vec![(0.0, 0.0, 0.0)]);

    // Index 13 = Matrix 2 row 0, col 1 (shear term c). A sheared filter cannot be represented
    // losslessly as a planar 2D clip and must remain in `foreign.objects` untouched.
    lines[g40_indices[13]] = "0.5".to_string();
    let sheared_dxf = lines.join("\r\n") + "\r\n";
    let sheared_loaded = read(sheared_dxf.as_bytes(), "a.dxf").unwrap();
    assert!(clips(&sheared_loaded)[0].is_none(), "sheared filter must not be converted into a lossy clip");
    assert!(
        sheared_loaded.foreign.objects.iter().any(|o| o.kind.eq_ignore_ascii_case("SPATIAL_FILTER")),
        "sheared SPATIAL_FILTER must be preserved in foreign objects"
    );
}

/// Verifies that rotated `INSERT` references with uniform, non-uniform, and mirrored scales
/// and normal or inverted 2-point block-space `ClipBoundary` rectangles round-trip losslessly
/// across DXF and DWG (`R2004`, `R2010`, `R2018`) without producing sheared `boundary_xf` matrices.
#[test]
fn inverted_rotated_2point_clip_round_trips() {
    let mut d = Drawing::new_metric();
    let mut block = Block::new("Plan");
    block.entities.push(Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::new(-10.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) })));
    d.blocks.insert(block.name.clone(), Arc::new(block));

    for scale in [Vec3::new(2.0, 2.0, 1.0), Vec3::new(2.0, 3.0, 1.0), Vec3::new(-2.0, 3.0, 1.0)] {
        for inverted in [false, true] {
            let clip = ClipBoundary { inverted, ..ClipBoundary::new(vec![Vec2::new(-2.0, -1.0), Vec2::new(2.0, 1.0)]) };
            let ins =
                Insert { block: "Plan".into(), insert: Vec3::new(10.0, 20.0, 0.0), scale, rotation: 0.3, clip: Some(clip), ..Insert::default() };
            d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        }
    }

    for v in [Version::R2004, Version::R2010, Version::R2018] {
        let dxf_back = read(&save(&d, "inv_rot.dxf", v), "inv_rot.dxf").unwrap();
        same(&clips(&dxf_back), &clips(&d));

        let dwg_back = read(&save(&d, "inv_rot.dwg", v), "inv_rot.dwg").unwrap();
        same(&clips(&dwg_back), &clips(&d));
    }
}

/// Extracts `(group_70_count, vertices)` from every `SPATIAL_FILTER` in raw DXF text.
fn raw_spatial_filters(dxf_text: &str) -> Vec<(i32, Vec<Vec2>)> {
    let lines: Vec<&str> = dxf_text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == "SPATIAL_FILTER" {
            let mut count = None;
            let mut verts = Vec::new();
            let mut pending_x: Option<f64> = None;
            i += 2;
            while i + 1 < lines.len() && lines[i] != "0" {
                match lines[i] {
                    "70" => count = lines[i + 1].parse::<i32>().ok(),
                    "10" => pending_x = lines[i + 1].parse::<f64>().ok(),
                    "20" => {
                        if let (Some(x), Ok(y)) = (pending_x.take(), lines[i + 1].parse::<f64>()) {
                            verts.push(Vec2::new(x, y));
                        }
                    }
                    _ => {}
                }
                i += 2;
            }
            out.push((count.unwrap_or(-1), verts));
        } else {
            i += 2;
        }
    }
    out
}

/// Extracts the `(11, 21, 31)` clip-origin groups from every `SPATIAL_FILTER` in raw DXF text.
fn raw_filter_origins(dxf_text: &str) -> Vec<(f64, f64, f64)> {
    let lines: Vec<&str> = dxf_text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == "SPATIAL_FILTER" {
            let (mut x, mut y, mut z) = (None, None, None);
            i += 2;
            while i + 1 < lines.len() && lines[i] != "0" {
                match lines[i] {
                    "11" => x = lines[i + 1].parse::<f64>().ok(),
                    "21" => y = lines[i + 1].parse::<f64>().ok(),
                    "31" => z = lines[i + 1].parse::<f64>().ok(),
                    _ => {}
                }
                i += 2;
            }
            if let (Some(x), Some(y), Some(z)) = (x, y, z) {
                out.push((x, y, z));
            }
        } else {
            i += 2;
        }
    }
    out
}

/// Extracts `(ACAD_INVERTEDCLIP_ROUNDTRIP, ACAD_INVERTEDCLIP_ROUNDTRIP_COMPARE)` vertex pairs
/// from every `XRECORD` carrying inverted-clip data in raw DXF text.
fn raw_inverted_xrecords(dxf_text: &str) -> Vec<(Vec<Vec2>, Vec<Vec2>)> {
    let lines: Vec<&str> = dxf_text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == "XRECORD" {
            let mut section = "";
            let mut rt = Vec::new();
            let mut cmp = Vec::new();
            let mut pending_x: Option<f64> = None;
            i += 2;
            while i + 1 < lines.len() && lines[i] != "0" {
                match lines[i] {
                    "102" => section = lines[i + 1],
                    "10" => pending_x = lines[i + 1].parse::<f64>().ok(),
                    "20" => {
                        if let (Some(x), Ok(y)) = (pending_x.take(), lines[i + 1].parse::<f64>()) {
                            match section {
                                "ACAD_INVERTEDCLIP_ROUNDTRIP" => rt.push(Vec2::new(x, y)),
                                "ACAD_INVERTEDCLIP_ROUNDTRIP_COMPARE" => cmp.push(Vec2::new(x, y)),
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                i += 2;
            }
            if !rt.is_empty() || !cmp.is_empty() {
                out.push((rt, cmp));
            }
        } else {
            i += 2;
        }
    }
    out
}

fn assert_canonical_raw_two_point_clips(dxf_text: &str, expected_filters: usize, expected_inverted: usize) {
    let filters = raw_spatial_filters(dxf_text);
    assert_eq!(filters.len(), expected_filters);
    for (count, verts) in &filters {
        assert_eq!(*count, 2, "expected 2-point rectangular SPATIAL_FILTER");
        assert_eq!(verts.len(), 2);
        assert!(verts[0].x < verts[1].x && verts[0].y < verts[1].y, "SPATIAL_FILTER corners must be ordered lower-left then upper-right: {verts:?}");
    }

    let xrecords = raw_inverted_xrecords(dxf_text);
    assert_eq!(xrecords.len(), expected_inverted);
    for (rt, cmp) in &xrecords {
        assert_eq!((rt.len(), cmp.len()), (2, 2));
        assert!(rt[0].x < rt[1].x && rt[0].y < rt[1].y, "ROUNDTRIP corners must be lower-left..upper-right: {rt:?}");
        assert!(cmp[0].x < cmp[1].x && cmp[0].y < cmp[1].y, "COMPARE corners must be lower-left..upper-right: {cmp:?}");
        assert!(filters.iter().any(|(_, fv)| fv[0].near(rt[0], 1e-6) && fv[1].near(rt[1], 1e-6)));
        assert!(rt[0].near(cmp[0], 1e-6) && rt[1].near(cmp[1], 1e-6));
    }
}

/// Verifies that mirrored rectangular clips (both ordinary and inverted, unrotated and rotated)
/// write canonical `(lower-left, upper-right)` vertices in raw DXF/DWG `SPATIAL_FILTER` and
/// `ACAD_XREC_ROUNDTRIP` records, and preserve the exact clipped visible region after round-trip.
#[test]
fn mirrored_rectangular_clip_writes_canonical_corners_and_preserves_visible_region() {
    let mut base = Drawing::new_metric();
    let mut block = Block::new("Plan");
    // Crossing lines inside the asymmetric clip [-1, 3] x [0.5, 2.5], plus an outside-only line.
    block.entities.push(Entity::new(base.new_handle(), EntityKind::Line(Line { a: Vec3::new(-10.0, 1.5, 0.0), b: Vec3::new(10.0, 1.5, 0.0) })));
    block.entities.push(Entity::new(base.new_handle(), EntityKind::Line(Line { a: Vec3::new(1.0, -10.0, 0.0), b: Vec3::new(1.0, 10.0, 0.0) })));
    block.entities.push(Entity::new(base.new_handle(), EntityKind::Line(Line { a: Vec3::new(-8.0, -8.0, 0.0), b: Vec3::new(-5.0, -5.0, 0.0) })));
    base.blocks.insert(block.name.clone(), Arc::new(block));

    // Ordinary unrotated mirrored insert: verify exact clipped visible bounds after DXF & DWG round-trip.
    let mut ordinary = base.clone();
    let asym_clip = ClipBoundary::new(vec![Vec2::new(-1.0, 0.5), Vec2::new(3.0, 2.5)]);
    ordinary
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert {
                block: "Plan".into(),
                insert: Vec3::new(10.0, 20.0, 0.0),
                scale: Vec3::new(-2.0, 3.0, 1.0),
                rotation: 0.0,
                clip: Some(asym_clip.clone()),
                ..Insert::default()
            }),
        )
        .unwrap();

    let expected_bounds = cadcraft_render::build(&ordinary, &Space::Model, &cadcraft_render::Options::default()).bounds;
    assert!((expected_bounds.min.x - 4.0).abs() < 1e-6 && (expected_bounds.max.x - 12.0).abs() < 1e-6);
    assert!((expected_bounds.min.y - 21.5).abs() < 1e-6 && (expected_bounds.max.y - 27.5).abs() < 1e-6);

    // Combined ordinary + inverted mirrored inserts across scales and rotations.
    let mut combined = base;
    let mut filter_count = 0;
    let mut inverted_count = 0;
    for (idx, (scale, rotation)) in
        [(Vec3::new(-2.0, 3.0, 1.0), 0.0), (Vec3::new(2.0, -3.0, 1.0), 0.0), (Vec3::new(-2.0, -3.0, 1.0), 0.0), (Vec3::new(-2.0, 3.0, 1.0), 0.3)]
            .into_iter()
            .enumerate()
    {
        for inverted in [false, true] {
            let clip = ClipBoundary { inverted, ..asym_clip.clone() };
            let ins = Insert {
                block: "Plan".into(),
                insert: Vec3::new(10.0 + (idx as f64) * 50.0, 20.0, 0.0),
                scale,
                rotation,
                clip: Some(clip),
                ..Insert::default()
            };
            combined.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
            filter_count += 1;
            if inverted {
                inverted_count += 1;
            }
        }
    }

    for v in [Version::R2004, Version::R2010, Version::R2018] {
        // 1. Ordinary mirrored clip: raw DXF/DWG order + visible rendered region.
        let ord_dxf = save(&ordinary, "ord_mirror.dxf", v);
        assert_canonical_raw_two_point_clips(&String::from_utf8(ord_dxf.clone()).unwrap(), 1, 0);
        let ord_dxf_back = read(&ord_dxf, "ord_mirror.dxf").unwrap();
        let dxf_bounds = cadcraft_render::build(&ord_dxf_back, &Space::Model, &cadcraft_render::Options::default()).bounds;
        assert!(dxf_bounds.min.near(expected_bounds.min, 1e-4) && dxf_bounds.max.near(expected_bounds.max, 1e-4));

        let ord_dwg = save(&ordinary, "ord_mirror.dwg", v);
        let ord_dwg_dxf = craft_dwg::dwg_to_dxf(&ord_dwg).unwrap();
        assert_canonical_raw_two_point_clips(&String::from_utf8(ord_dwg_dxf).unwrap(), 1, 0);
        let ord_dwg_back = read(&ord_dwg, "ord_mirror.dwg").unwrap();
        let dwg_bounds = cadcraft_render::build(&ord_dwg_back, &Space::Model, &cadcraft_render::Options::default()).bounds;
        assert!(dwg_bounds.min.near(expected_bounds.min, 1e-4) && dwg_bounds.max.near(expected_bounds.max, 1e-4));

        // 2. Combined ordinary + inverted mirrored clips across scales and rotations.
        let comb_dxf = save(&combined, "comb_mirror.dxf", v);
        assert_canonical_raw_two_point_clips(&String::from_utf8(comb_dxf.clone()).unwrap(), filter_count, inverted_count);
        let comb_dxf_back = read(&comb_dxf, "comb_mirror.dxf").unwrap();
        same(&clips(&comb_dxf_back), &clips(&combined));

        let comb_dwg = save(&combined, "comb_mirror.dwg", v);
        let comb_dwg_dxf = craft_dwg::dwg_to_dxf(&comb_dwg).unwrap();
        assert_canonical_raw_two_point_clips(&String::from_utf8(comb_dwg_dxf).unwrap(), filter_count, inverted_count);
        let comb_dwg_back = read(&comb_dwg, "comb_mirror.dwg").unwrap();
        same(&clips(&comb_dwg_back), &clips(&combined));
    }
}

/// `text` with the normal (groups 210/220/230) of every SPATIAL_FILTER set to `n`; returns the
/// new text and how many filters it changed.
fn with_filter_normal(text: &str, n: [&str; 3]) -> (String, usize) {
    let mut lines: Vec<String> = text.lines().map(|l| l.trim().to_string()).collect();
    let mut changed = 0;
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == "SPATIAL_FILTER" {
            let mut j = i + 2;
            while j + 1 < lines.len() && lines[j] != "0" {
                if let Some(k) = ["210", "220", "230"].iter().position(|c| lines[j] == *c) {
                    lines[j + 1] = n[k].to_string();
                }
                j += 2;
            }
            changed += 1;
            i = j;
        } else {
            i += 2;
        }
    }
    (lines.join("\r\n") + "\r\n", changed)
}

/// The normal (groups 210/220/230, as written) of every SPATIAL_FILTER record in `text`.
fn filter_normals(text: &str) -> Vec<[String; 3]> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == "SPATIAL_FILTER" {
            let mut normal = [String::new(), String::new(), String::new()];
            let mut j = i + 2;
            while j + 1 < lines.len() && lines[j] != "0" {
                if let Some(k) = ["210", "220", "230"].iter().position(|c| lines[j] == *c) {
                    normal[k] = lines[j + 1].to_string();
                }
                j += 2;
            }
            out.push(normal);
            i = j;
        } else {
            i += 2;
        }
    }
    out
}

/// Whether the written normal `w` is `n`, as text or as the same number.
fn normal_is(w: &[String; 3], n: [&str; 3]) -> bool {
    w.iter().zip(n).all(|(a, b)| a.eq_ignore_ascii_case(b) || a.parse::<f64>().ok().is_some_and(|a| Some(a) == b.parse::<f64>().ok()))
}

/// A filter whose normal is (0,0,k) is the same clip as one with (0,0,1), and a save writes
/// the unit normal, so the clip survives saving and reopening.
#[test]
fn scaled_up_filter_normal_is_the_same_clip() {
    let d = drawing();
    let text = String::from_utf8(save(&d, "a.dxf", Version::R2018)).unwrap();
    for z in ["250", "0.001"] {
        let (scaled, n) = with_filter_normal(&text, ["0", "0", z]);
        assert_eq!(n, 3);
        assert!(scaled.contains(&format!("\r\n230\r\n{z}\r\n")), "{z}");
        let first = read(scaled.as_bytes(), "a.dxf").unwrap();
        same(&clips(&first), &clips(&d));
        assert!(!first.foreign.objects.iter().any(|o| o.kind == "SPATIAL_FILTER"), "{z}: the clips are the model's now");
        let resaved = String::from_utf8(save(&first, "a.dxf", Version::R2018)).unwrap();
        let written = filter_normals(&resaved);
        assert_eq!(written.len(), 3, "{z}");
        assert!(written.iter().all(|w| normal_is(w, ["0", "0", "1"])), "{z}: written as a unit normal, found {written:?}");
        same(&clips(&read(resaved.as_bytes(), "a.dxf").unwrap()), &clips(&d));
    }
}

/// Filters that are not planar along +Z are not shown clipped by the model: they stay foreign and
/// are written back as they were.
#[test]
fn tilted_zero_and_down_filter_normals_stay_foreign() {
    let text = String::from_utf8(save(&drawing(), "a.dxf", Version::R2018)).unwrap();
    for n in [["0.5", "0", "1"], ["0", "0", "0"], ["0", "0", "NaN"], ["0", "0", "-1"], ["0", "0", "-250"]] {
        let (bad, count) = with_filter_normal(&text, n);
        assert_eq!(count, 3);
        let d = read(bad.as_bytes(), "a.dxf").unwrap();
        assert!(clips(&d).iter().all(Option::is_none), "{n:?}");
        assert_eq!(d.foreign.objects.iter().filter(|o| o.kind == "SPATIAL_FILTER").count(), 3, "{n:?}");
        let back = String::from_utf8(save(&d, "a.dxf", Version::R2018)).unwrap();
        assert_eq!(back.matches("SPATIAL_FILTER").count(), 3, "{n:?}");
        let written = filter_normals(&back);
        assert_eq!(written.len(), 3, "{n:?}");
        assert!(written.iter().all(|w| normal_is(w, n)), "{n:?}: the file's normal is written back, found {written:?}");
    }
}
