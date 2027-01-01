//! The drawing's WIPEOUTVARIABLES object sets WIPEOUTFRAME: AutoCAD files with hidden wipeout
//! frames (group 70 = 0) must not show them.

fn dxf(frame: Option<i32>) -> String {
    let mut s = String::from("  0\nSECTION\n  2\nENTITIES\n  0\nENDSEC\n  0\nSECTION\n  2\nOBJECTS\n");
    if let Some(f) = frame {
        s.push_str(&format!("  0\nWIPEOUTVARIABLES\n  5\nA1\n100\nAcDbWipeoutVariables\n 70\n{f}\n"));
    }
    s.push_str("  0\nENDSEC\n  0\nEOF\n");
    s
}

#[test]
fn wipeoutvariables_sets_the_frame_flag() {
    let frame = |f| cadcraft_io::read_dxf(dxf(f).as_bytes()).unwrap().header.i64("WIPEOUTFRAME", 1);
    assert_eq!(frame(Some(0)), 0, "frames hidden");
    assert_eq!(frame(Some(1)), 1);
    assert_eq!(frame(Some(2)), 2);
    assert_eq!(frame(None), 1, "no object: the default shows frames");
    assert_eq!(frame(Some(7)), 1, "an out-of-range flag is ignored");
}

/// A drawing with `frame` set (or untouched for `None`), saved as `name` and read back.
fn saved(frame: Option<i64>, name: &str) -> cadcraft_doc::Drawing {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = cadcraft_doc::Drawing::new_metric();
    if let Some(f) = frame {
        d.header.set_i64("WIPEOUTFRAME", f);
    }
    let bytes = cadcraft_io::write(&d, name).unwrap();
    cadcraft_io::read(&bytes, name).unwrap()
}

/// How many records of the written DXF have `value` in group `code`.
fn count(dxf: &str, code: &str, value: &str) -> usize {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    lines.chunks(2).filter(|pair| **pair == [code, value]).count()
}

/// The object is of a class a reader does not know by itself, so the file declares it; a drawing
/// that never set the frame gets neither the object nor the class.
#[test]
fn the_written_object_has_its_class_and_one_dictionary_entry() {
    let mut d = cadcraft_doc::Drawing::new_metric();
    let plain = String::from_utf8(cadcraft_io::write(&d, "a.dxf").unwrap()).unwrap();
    d.header.set_i64("WIPEOUTFRAME", 0);
    let set = String::from_utf8(cadcraft_io::write(&d, "a.dxf").unwrap()).unwrap();
    for (code, value) in [("0", "WIPEOUTVARIABLES"), ("1", "WIPEOUTVARIABLES"), ("3", "ACAD_WIPEOUT_VARS")] {
        assert_eq!(count(&set, code, value), 1, "set: group {code} {value}");
        assert_eq!(count(&plain, code, value), 0, "not set: group {code} {value}");
    }
    // A file that already has the object is not given a second one when it is saved again.
    let again = String::from_utf8(cadcraft_io::write(&cadcraft_io::read(set.as_bytes(), "a.dxf").unwrap(), "a.dxf").unwrap()).unwrap();
    assert_eq!(count(&again, "0", "WIPEOUTVARIABLES"), 1, "saved twice");
}

#[test]
fn wipeout_frame_setting_survives_a_save_in_dxf_and_dwg() {
    // The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526); DXF still works.
    let mut names = vec!["a.dxf"];
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        names.push("a.dwg");
    }
    for name in names {
        for frame in [0, 1] {
            let back = saved(Some(frame), name);
            assert_eq!(back.header.i64("WIPEOUTFRAME", 1), frame, "{name}: frame {frame}");
        }
        // "Shown but not plotted" has no documented place in the object: the frames stay shown.
        assert_ne!(saved(Some(2), name).header.i64("WIPEOUTFRAME", 1), 0, "{name}: frame 2 keeps the frames shown");
        let untouched = saved(None, name);
        assert_eq!(untouched.header.i64("WIPEOUTFRAME", 1), 1, "{name}: default");
    }
}

/// Group 70 of the WIPEOUTVARIABLES object in a written DXF.
fn written_flag(dxf: &str) -> Option<i64> {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let mut pairs = lines.chunks(2).skip_while(|pair| **pair != ["0", "WIPEOUTVARIABLES"]).skip(1);
    pairs.by_ref().take_while(|pair| pair.first() != Some(&"0")).find(|pair| pair.first() == Some(&"70")).and_then(|pair| pair.get(1)?.parse().ok())
}

/// The DXF Reference gives the object's group 70 two values, 0 (no frame) and 1 (display frame),
/// so no setting writes another one.
#[test]
fn the_written_flag_is_one_the_format_documents() {
    for frame in [0, 1, 2] {
        let mut d = cadcraft_doc::Drawing::new_metric();
        d.header.set_i64("WIPEOUTFRAME", frame);
        let dxf = String::from_utf8(cadcraft_io::write(&d, "a.dxf").unwrap()).unwrap();
        let flag = written_flag(&dxf);
        assert!(matches!(flag, Some(0 | 1)), "frame {frame} writes {flag:?}");
        assert_eq!(flag == Some(0), frame == 0, "frame {frame}: only hidden frames write 0");
    }
}

/// A file whose named object dictionary lists a WIPEOUTVARIABLES object with `flag` in group 70.
fn file_with(flag: i64) -> String {
    format!(
        "  0\nSECTION\n  2\nENTITIES\n  0\nENDSEC\n  0\nSECTION\n  2\nOBJECTS\n\
  0\nDICTIONARY\n  5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n  3\nACAD_WIPEOUT_VARS\n350\nA1\n\
  0\nWIPEOUTVARIABLES\n  5\nA1\n102\n{{ACAD_REACTORS\n330\nC\n102\n}}\n330\nC\n100\nAcDbWipeoutVariables\n 70\n{flag}\n\
  0\nENDSEC\n  0\nEOF\n"
    )
}

/// A file's own WIPEOUTVARIABLES object is replaced by the drawing's setting when the setting
/// changed: the saved file has one object, and it no longer hides the frames.
#[test]
fn a_changed_setting_replaces_the_objects_of_the_file() {
    for shown in [1, 2] {
        let mut d = cadcraft_io::read_dxf(file_with(0).as_bytes()).unwrap();
        assert_eq!(d.header.i64("WIPEOUTFRAME", 1), 0, "as the file says");
        d.header.set_i64("WIPEOUTFRAME", shown);
        let saved = String::from_utf8(cadcraft_io::write(&d, "a.dxf").unwrap()).unwrap();
        assert_eq!(count(&saved, "0", "WIPEOUTVARIABLES"), 1, "set to {shown}: one object");
        assert_eq!(count(&saved, "3", "ACAD_WIPEOUT_VARS"), 1, "set to {shown}: one dictionary entry");
        assert_ne!(cadcraft_io::read_dxf(saved.as_bytes()).unwrap().header.i64("WIPEOUTFRAME", 0), 0, "set to {shown}: the frames are shown");
    }
}

/// A file's own object is written back as read while the setting is what the file said: what
/// another application hung on it (here an extension dictionary with one record) is still there.
#[test]
fn an_unchanged_setting_keeps_the_objects_of_the_file_as_read() {
    for flag in [0, 1, 2] {
        let extra = "102\n{ACAD_XDICTIONARY\n360\nB1\n102\n}\n102\n{ACAD_REACTORS";
        let file = file_with(flag).replacen("102\n{ACAD_REACTORS", extra, 1).replacen(
            "0\nENDSEC\n  0\nEOF\n",
            "0\nDICTIONARY\n  5\nB1\n330\nA1\n100\nAcDbDictionary\n281\n1\n  3\nSOME_APP_DATA\n360\nB2\n\
  0\nXRECORD\n  5\nB2\n330\nB1\n100\nAcDbXrecord\n280\n1\n  1\nkept\n  0\nENDSEC\n  0\nEOF\n",
            1,
        );
        assert_eq!(count(&file, "3", "SOME_APP_DATA"), 1, "the file has the record");
        let d = cadcraft_io::read_dxf(file.as_bytes()).unwrap();
        let saved = String::from_utf8(cadcraft_io::write(&d, "a.dxf").unwrap()).unwrap();
        assert_eq!(count(&saved, "0", "WIPEOUTVARIABLES"), 1, "flag {flag}: one object");
        assert_eq!(written_flag(&saved), Some(flag), "flag {flag}: as the file said");
        assert_eq!(count(&saved, "3", "SOME_APP_DATA"), 1, "flag {flag}: its extension dictionary is kept");
    }
}

/// A file that came with flag 2 in its object keeps it through a save, as every object CADCraft
/// does not write itself is kept: opening and saving a drawing does not change its setting.
#[test]
fn a_file_that_holds_flag_2_keeps_it() {
    let d = cadcraft_io::read_dxf(file_with(2).as_bytes()).unwrap();
    let saved = String::from_utf8(cadcraft_io::write(&d, "a.dxf").unwrap()).unwrap();
    assert_eq!(count(&saved, "0", "WIPEOUTVARIABLES"), 1, "one object");
    assert_eq!(written_flag(&saved), Some(2), "the file's own flag");
    assert_eq!(cadcraft_io::read_dxf(saved.as_bytes()).unwrap().header.i64("WIPEOUTFRAME", 1), d.header.i64("WIPEOUTFRAME", 1));
}
