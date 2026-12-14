use cadcraft_doc::{Drawing, EntityKind, HatchLoop, Region};
use cadcraft_io::{read_dxf, write_dxf};

fn boundary(points: &[(f64, f64)], flags: i64) -> String {
    let mut text = format!("92\n{flags}\n");
    if flags & 2 != 0 {
        text.push_str(&format!("72\n0\n73\n1\n93\n{}\n", points.len()));
        for (point_x, point_y) in points {
            text.push_str(&format!("10\n{point_x}\n20\n{point_y}\n"));
        }
    } else {
        text.push_str(&format!("93\n{}\n", points.len()));
        for (start, end) in points.iter().zip(points.iter().cycle().skip(1)) {
            text.push_str(&format!("72\n1\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", start.0, start.1, end.0, end.1));
        }
    }
    text.push_str("97\n0\n");
    text
}

fn logo(flags: [i64; 4]) -> String {
    let hexagon = [(-10.0, 0.0), (-5.0, -8.0), (5.0, -8.0), (10.0, 0.0), (5.0, 8.0), (-5.0, 8.0)];
    let letter = [(-3.0, -4.0), (3.0, -4.0), (3.0, -2.0), (-1.0, -2.0), (-1.0, 4.0), (-3.0, 4.0)];
    let right: Vec<_> = hexagon.iter().map(|(point_x, point_y)| (point_x + 28.0, *point_y)).collect();
    let hole: Vec<_> = hexagon.iter().map(|(point_x, point_y)| (point_x * 0.6 + 28.0, point_y * 0.6)).collect();
    let mut text = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    for (index, loops) in
        [[(&hexagon[..], flags[0]), (&letter[..], flags[1])], [(&right[..], flags[2]), (&hole[..], flags[3])]].into_iter().enumerate()
    {
        text.push_str(&format!(
            "0\nHATCH\n5\n{:X}\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n91\n2\n",
            0x100 + index
        ));
        for (points, flags) in loops {
            text.push_str(&boundary(points, flags));
        }
        text.push_str("75\n1\n76\n1\n98\n0\n");
    }
    text.push_str("0\nENDSEC\n0\nEOF\n");
    text
}

fn flags_written(drawing: &Drawing) -> Vec<i64> {
    let text = write_dxf(drawing);
    let lines: Vec<_> = text.lines().collect();
    let mut hatch = false;
    lines
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|pair| {
            let code: i32 = pair[0].trim().parse().unwrap();
            if code == 0 {
                hatch = pair[1].trim() == "HATCH";
            }
            if hatch && code == 92 { Some(pair[1].trim().parse().unwrap()) } else { None }
        })
        .collect()
}

/// The group 92 of a path read with `flags`, as saved when the hatch has no pixel size: Polyline
/// set, and Derived cleared (#3664).
fn saved(flags: i64) -> i64 {
    (flags | 2) & !4
}

/// The same path when the hatch's pixel size is kept: Derived stays (#3972).
fn saved_with_size(flags: i64) -> i64 {
    flags | 2
}

#[test]
fn boundary_flags_survive_dxf_open_and_save() {
    for flags in [[7, 22, 7, 6], [7, 22, 6, 20], [0, 9, 16, 31]] {
        let drawing = read_dxf(logo(flags).as_bytes()).unwrap();
        let expected = flags.map(saved);
        assert_eq!(flags_written(&drawing), expected);
        let back = read_dxf(write_dxf(&drawing).as_bytes()).unwrap();
        assert_eq!(flags_written(&back), expected);
        for entity in back.model.iter() {
            if let EntityKind::Hatch(hatch) = &entity.kind {
                let json = serde_json::to_vec(&hatch.loops).unwrap();
                let restored: Vec<HatchLoop> = serde_json::from_slice(&json).unwrap();
                assert_eq!(restored, hatch.loops);
            }
        }
    }
}

/// The flags a loop is read with are the flags the writer writes for it (given no pixel
/// size): Polyline set (the model holds polyline vertices whether the file used an edge
/// path or not) and Derived cleared (AutoCAD refuses the bit without a pixel size, #3664).
/// Keeping the file's raw bits in the model made every save report them changed
/// (0 → 2, 7 → 3, 22 → 18 in the round-trip report) although the written path never varied.
#[test]
fn loops_are_read_with_the_flags_the_writer_writes() {
    for (flags, want) in [(7, 3), (22, 18), (0, 2), (1, 3), (20, 18), (31, 27)] {
        let drawing = read_dxf(logo([flags, flags, flags, flags]).as_bytes()).unwrap();
        for entity in drawing.model.iter() {
            if let EntityKind::Hatch(hatch) = &entity.kind {
                for boundary in &hatch.loops {
                    assert_eq!(boundary.boundary_flags, Some(want), "flags {flags}");
                }
            }
        }
        let back = read_dxf(write_dxf(&drawing).as_bytes()).unwrap();
        assert_eq!(flags_written(&back), [want; 4].map(i64::from).to_vec()[..], "flags {flags} after a save");
    }
}

/// A solid hatch's pattern angle and scale are not written (AutoCAD refuses them on a
/// solid fill), so a solid hatch read from a file that carries them (52/41) holds the
/// defaults instead of flipping to them on the first save.
#[test]
fn solid_hatch_angle_and_scale_are_the_defaults_as_read() {
    let mut text = logo([3, 3, 3, 3]);
    text = text.replace("2\nSOLID\n70\n1\n", "2\nSOLID\n70\n1\n52\n180\n41\n3\n");
    let drawing = read_dxf(text.as_bytes()).unwrap();
    for entity in drawing.model.iter() {
        if let EntityKind::Hatch(hatch) = &entity.kind {
            assert!(hatch.solid);
            assert_eq!((hatch.angle, hatch.scale), (0.0, 1.0));
        }
    }
    let back = read_dxf(write_dxf(&drawing).as_bytes()).unwrap();
    assert_eq!(flags_written(&back), flags_written(&drawing));
}

#[test]
fn reclassified_loops_write_current_external_bit() {
    for imported in [7, 23] {
        let mut drawing = read_dxf(logo([7, imported, 7, 6]).as_bytes()).unwrap();
        let handle = drawing.model.iter().next().unwrap().handle;
        drawing.model.modify(handle, |entity| {
            let EntityKind::Hatch(hatch) = &mut entity.kind else { panic!("expected hatch") };
            assert!(hatch.loops[1].outer);
            let mut region = Region { loops: hatch.loops.clone() };
            assert!(region.renest());
            hatch.loops = region.loops;
            assert!(!hatch.loops[1].outer);
            // As read, a loop's stored flags are canonical (see
            // `loops_are_read_with_the_flags_the_writer_writes`); renesting
            // re-syncs the External bit to the loop's new classification.
            assert_eq!(hatch.loops[1].boundary_flags, Some(2 | (imported & (8 | 16))));
        });
        let written = flags_written(&drawing)[1];
        assert_eq!(written & 1, 0);
        assert_eq!(written & (4 | 16), imported & 16);
        assert_ne!(written & 2, 0);
        let back = read_dxf(write_dxf(&drawing).as_bytes()).unwrap();
        assert_eq!(flags_written(&back), flags_written(&drawing));
    }
}

#[test]
fn undocumented_boundary_bits_are_not_written_back() {
    let flags = [i64::MAX, -1, 32 | 7, i64::MIN | 22];
    let drawing = read_dxf(logo(flags).as_bytes()).unwrap();
    let expected = flags.map(|flag| saved(flag & 31));
    assert_eq!(flags_written(&drawing), expected);
    let back = read_dxf(write_dxf(&drawing).as_bytes()).unwrap();
    assert_eq!(flags_written(&back), expected);
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn boundary_flags_survive_dwg_open_and_both_save_formats() {
    cadcraft_io::dwg_worker::allow_in_process();
    for flags in [[7, 22, 7, 6], [7, 22, 6, 20]] {
        let drawing = read_dxf(logo(flags).as_bytes()).unwrap();
        let bytes = cadcraft_io::write(&drawing, "logo.dwg").unwrap();
        let back = cadcraft_io::read(&bytes, "logo.dwg").unwrap();
        let expected = flags.map(saved);
        assert_eq!(flags_written(&back), expected);
        let again = cadcraft_io::write(&back, "logo.dwg").unwrap();
        assert_eq!(flags_written(&cadcraft_io::read(&again, "logo.dwg").unwrap()), expected);
    }
}

#[test]
fn old_serialized_loops_keep_locally_created_flags() {
    let mut drawing = read_dxf(logo([7, 22, 6, 20]).as_bytes()).unwrap();
    let mut expected = Vec::new();
    let handles: Vec<_> = drawing.model.iter().map(|entity| entity.handle).collect();
    for handle in handles {
        drawing.model.modify(handle, |entity| {
            if let EntityKind::Hatch(hatch) = &mut entity.kind {
                for boundary in &mut hatch.loops {
                    let mut json = serde_json::to_value(&*boundary).unwrap();
                    json.as_object_mut().unwrap().remove("boundary_flags");
                    *boundary = serde_json::from_value::<HatchLoop>(json).unwrap();
                    expected.push(2 | i64::from(boundary.outer));
                }
            }
        });
    }
    assert_eq!(flags_written(&drawing), expected);
}

/// The first of the four LINEs in [`derived_hatches`].
const LINES: u64 = 0x1A0;

/// Invented geometry: a 30 by 20 rectangle drawn as four LINEs and two hatches on it. The first
/// is a NET pattern linked to the lines (71 = 1, 97 = 4), with a derived outer path (92 = 7), a
/// derived edge-path island (92 = 20) and its pixel size (47) after the pattern lines. The second
/// is solid and not linked, with one derived edge path (92 = 5) and a pixel size.
fn derived_hatches() -> String {
    let corners = [(0.0, 0.0), (30.0, 0.0), (30.0, 20.0), (0.0, 20.0)];
    let island = [(10.0, 5.0), (20.0, 5.0), (20.0, 15.0), (10.0, 15.0)];
    let mut text = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    for (index, (start, end)) in (0..).zip(corners.iter().zip(corners.iter().cycle().skip(1))) {
        text.push_str(&format!(
            "0\nLINE\n5\n{:X}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n{}\n20\n{}\n30\n0\n11\n{}\n21\n{}\n31\n0\n",
            LINES + index,
            start.0,
            start.1,
            end.0,
            end.1
        ));
    }
    let head = |handle: &str, pattern: &str, solid: i64, linked: i64, paths: usize| {
        format!(
            "0\nHATCH\n5\n{handle}\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\n{pattern}\n70\n{solid}\n71\n{linked}\n91\n{paths}\n"
        )
    };
    text.push_str(&head("1A4", "NET", 0, 1, 2));
    text.push_str(boundary(&corners, 7).strip_suffix("97\n0\n").unwrap());
    text.push_str("97\n4\n");
    for index in 0..4 {
        text.push_str(&format!("330\n{:X}\n", LINES + index));
    }
    text.push_str(&boundary(&island, 20));
    text.push_str("75\n0\n76\n1\n52\n0\n41\n2\n77\n0\n78\n2\n");
    text.push_str("53\n0\n43\n0\n44\n0\n45\n0\n46\n2.5\n79\n0\n53\n90\n43\n0\n44\n0\n45\n-2.5\n46\n0\n79\n0\n47\n1.5\n98\n0\n");
    text.push_str(&head("1A5", "SOLID", 1, 0, 1));
    text.push_str(&boundary(&corners, 5));
    text.push_str("75\n0\n76\n1\n47\n1.5\n98\n0\n0\nENDSEC\n0\nEOF\n");
    text
}

/// The (code, value) pairs of each HATCH record in a DXF text.
fn hatch_records(text: &str) -> Vec<Vec<(i32, String)>> {
    let lines: Vec<_> = text.lines().collect();
    let mut records: Vec<Vec<(i32, String)>> = Vec::new();
    let mut hatch = false;
    for pair in lines.as_chunks::<2>().0 {
        let code: i32 = pair[0].trim().parse().unwrap();
        let value = pair[1].trim().to_string();
        if code == 0 {
            hatch = value == "HATCH";
            if hatch {
                records.push(Vec::new());
            }
        } else if hatch && let Some(record) = records.last_mut() {
            record.push((code, value));
        }
    }
    records
}

/// The values of `code` in a HATCH record, from its boundary paths (group 91) on.
fn path_values(record: &[(i32, String)], code: i32) -> Vec<String> {
    record.iter().skip_while(|(group, _)| *group != 91).filter(|(group, _)| *group == code).map(|(_, value)| value.clone()).collect()
}

/// A derived path (92 bit 4) is saved with the pixel size the file gave it (group 47), and the
/// bit stays, through a second save (#3972). The hatch keeps its pattern and its link to the lines.
#[test]
fn derived_paths_keep_the_pixel_size_they_were_read_with() {
    let drawing = read_dxf(derived_hatches().as_bytes()).unwrap();
    let first = write_dxf(&drawing);
    let again = write_dxf(&read_dxf(first.as_bytes()).unwrap());
    for text in [first, again] {
        let hatches = hatch_records(&text);
        assert_eq!(hatches.len(), 2);
        assert_eq!(path_values(&hatches[0], 92), [saved_with_size(7), saved_with_size(20)].map(|flags| flags.to_string()));
        assert_eq!(path_values(&hatches[1], 92), [saved_with_size(5).to_string()]);
        for hatch in &hatches {
            let size = hatch.iter().position(|(code, _)| *code == 47).expect("group 47");
            let seeds = hatch.iter().position(|(code, _)| *code == 98).expect("group 98");
            assert_eq!(size + 1, seeds, "47 immediately before 98: {hatch:?}");
            assert!((hatch[size].1.parse::<f64>().unwrap() - 1.5).abs() < 1e-9, "{hatch:?}");
        }
        // Still a NET pattern fill with its two lines, and still linked to the lines it was made from.
        assert!(hatches[0].contains(&(2, "NET".to_string())) && hatches[0].contains(&(70, "0".to_string())), "{:?}", hatches[0]);
        assert_eq!(path_values(&hatches[0], 78), ["2"]);
        assert!(hatches[0].contains(&(71, "1".to_string())), "{:?}", hatches[0]);
        assert_eq!(path_values(&hatches[0], 97), ["4", "0"]);
        let lines: Vec<String> = (0..4).map(|index| format!("{:X}", LINES + index)).collect();
        assert_eq!(path_values(&hatches[0], 330), lines);
    }
}

/// The same derived paths with no pixel size are saved without the bit, and no stand-in size is
/// invented (#3664).
#[test]
fn derived_paths_without_a_pixel_size_drop_the_bit() {
    let drawing = read_dxf(derived_hatches().replace("47\n1.5\n", "").as_bytes()).unwrap();
    let text = write_dxf(&drawing);
    let hatches = hatch_records(&text);
    assert_eq!(hatches.len(), 2);
    for hatch in &hatches {
        assert!(!hatch.iter().any(|(code, _)| *code == 47), "{hatch:?}");
    }
    assert_eq!(path_values(&hatches[0], 92), [saved(7), saved(20)].map(|flags| flags.to_string()));
    assert_eq!(path_values(&hatches[1], 92), [saved(5).to_string()]);
}
