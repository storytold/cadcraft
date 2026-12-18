//! Each LAYOUT object's own flags (group 70 after the AcDbLayout marker; DXF Reference, LAYOUT:
//! 1 is the layout's PSLTSCALE and 2 its LIMCHECK, each the value in effect while that layout is
//! current) are saved as the file had them. Saving wrote 1 for every layout, which turned
//! PSLTSCALE on in each paper-space layout whatever the source said.

use cadcraft_doc::Drawing;
use cadcraft_io::{read, read_dxf, write, write_dxf};

/// Each LAYOUT object's name and its own flags (the AcDbLayout groups 1 and 70) in DXF text.
fn layout_flags(text: &str) -> Vec<(String, i64)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let (mut inside, mut subclass, mut name, mut flags) = (false, "", None, None);
    for pair in lines.chunks(2) {
        let [code, value] = pair else { break };
        match *code {
            "0" => {
                if let (true, Some(n), Some(f)) = (inside, name.take(), flags.take()) {
                    out.push((n, f));
                }
                (inside, subclass, name, flags) = (*value == "LAYOUT", "", None, None);
            }
            "100" if inside => subclass = value,
            "1" if inside && subclass == "AcDbLayout" => name = Some(value.to_string()),
            "70" if inside && subclass == "AcDbLayout" => flags = value.parse().ok(),
            _ => {}
        }
    }
    out
}

/// `text` with the AcDbLayout group 70 of each layout named in `set` replaced by its value.
fn with_layout_flags(text: &str, set: &[(&str, i64)]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut i = 0;
    while i + 5 < lines.len() {
        let at = |k: usize| lines[i + k].trim();
        if at(0) == "100"
            && at(1) == "AcDbLayout"
            && at(2) == "1"
            && at(4) == "70"
            && let Some((_, f)) = set.iter().find(|(n, _)| *n == at(3))
        {
            lines[i + 5] = f.to_string();
        }
        i += 2;
    }
    lines.join("\n")
}

/// The flags each layout of `text` has, sorted by name.
fn sorted(text: &str) -> Vec<(String, i64)> {
    let mut v = layout_flags(text);
    v.sort();
    v
}

/// A DXF whose layouts have their own flags: PSLTSCALE off (0), off with LIMCHECK on (2), both on
/// (3), and the Model layout with LIMCHECK on.
fn source() -> String {
    let mut d = Drawing::new_imperial();
    d.layouts = vec![cadcraft_doc::Layout::new("A", 1), cadcraft_doc::Layout::new("B", 2), cadcraft_doc::Layout::new("C", 3)].into();
    let text = with_layout_flags(&write_dxf(&d), &[("Model", 2), ("A", 0), ("B", 2), ("C", 3)]);
    assert_eq!(sorted(&text), [("A", 0), ("B", 2), ("C", 3), ("Model", 2)].map(|(n, f)| (n.to_string(), f)), "the source as made");
    text
}

/// The flags each layout of [`source`] has after it is read, saved as `name` and read back, and
/// the flags it was made with.
fn after_save(name: &str) -> (Vec<(String, i64)>, Vec<(String, i64)>) {
    let text = source();
    let d = read_dxf(text.as_bytes()).expect("read");
    let back = read(&write(&d, name).expect("save"), name).expect("reopen");
    (sorted(&write_dxf(&back)), sorted(&text))
}

#[test]
fn layout_flags_are_saved_as_read() {
    let (saved, made) = after_save("sheet.dxf");
    assert_eq!(saved, made);
}

// The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526); DWG saving fails there.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn layout_flags_survive_a_dwg_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let (saved, made) = after_save("sheet.dwg");
    assert_eq!(saved, made);
}

#[test]
fn only_the_bits_the_reference_defines_are_written() {
    // 4 and above have no meaning in the DXF Reference: a damaged file's other bits are dropped,
    // the two defined ones kept.
    let text = with_layout_flags(&source(), &[("A", 4 | 2), ("B", -1)]);
    let back = sorted(&write_dxf(&read_dxf(text.as_bytes()).expect("read")));
    let flags = |name: &str| back.iter().find(|(n, _)| n == name).map(|&(_, f)| f);
    assert_eq!((flags("A"), flags("B")), (Some(2), Some(3)), "{back:?}");
}

#[test]
fn a_layout_record_without_its_marker_takes_no_plot_flags_as_its_own() {
    // Before the AcDbLayout marker group 70 is the plot layout flags: a LAYOUT record without the
    // marker is read with no flags of its own, not with those.
    let text = source();
    let lines: Vec<&str> = text.lines().collect();
    let marker = lines.windows(4).position(|w| w[0].trim() == "100" && w[1].trim() == "AcDbLayout" && w[3].trim() == "A").expect("A's marker");
    let cut = [&lines[..marker], &lines[marker + 2..]].concat().join("\n");
    let d = read_dxf(cut.as_bytes()).expect("read");
    let flags: Vec<(&str, Option<i64>)> = d.layouts.iter().map(|l| (l.name.as_str(), l.flags)).collect();
    assert_eq!(flags.len(), 3, "{flags:?}");
    for (name, f) in &flags {
        let want = match *name {
            "B" => Some(2),
            "C" => Some(3),
            _ => None,
        };
        assert_eq!(*f, want, "{flags:?}");
    }
}

/// The DWG bridge carries a DWG's layout flags into the DXF CADCraft reads: a DWG another program
/// wrote with PSLTSCALE off and LIMCHECK on in its layout converts to a DXF that says so.
// The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526).
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_dwg_layouts_flags_reach_the_converted_dxf() {
    let mut doc = acadrust::CadDocument::new();
    let mut set = 0;
    for o in doc.objects.values_mut() {
        if let acadrust::objects::ObjectType::Layout(l) = o
            && l.name == "Layout1"
        {
            l.flags = 2;
            set += 1;
        }
    }
    assert_eq!(set, 1, "the DWG has a paper-space layout");
    let dwg = acadrust::DwgWriter::write_to_vec(&doc).expect("DWG");
    cadcraft_io::dwg_worker::allow_in_process();
    let d = read(&dwg, "sheet.dwg").expect("read the DWG");
    let flags = layout_flags(&write_dxf(&d));
    assert!(flags.contains(&("Layout1".to_string(), 2)), "{flags:?}");
}

#[test]
fn a_layout_without_its_own_flags_takes_psltscale() {
    // A layout made in CADCraft has no flags of its own: it gets the drawing's PSLTSCALE, the
    // value CADCraft draws every layout with, and LIMCHECK off, as CADCraft has no limits check.
    for psltscale in [0, 1] {
        let mut d = Drawing::new_imperial();
        d.header.set_i64("PSLTSCALE", psltscale);
        let flags = layout_flags(&write_dxf(&d));
        assert!(flags.len() > 1, "Model and the paper-space layouts: {flags:?}");
        assert!(flags.iter().all(|(_, f)| *f == psltscale), "PSLTSCALE {psltscale}: {flags:?}");
    }
}
