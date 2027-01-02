//! A framed multiline text of a DXF file before R2018 has its frame twice: group 90 bit 16, and
//! an LWPOLYLINE that the text's `ACAD` xdata names. With that name, the bit draws no frame.
//! <https://ezdxf.readthedocs.io/en/stable/dxfinternals/entities/mtext.html>

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Handle, MText, entity_bounds};
use cadcraft_engine::render::{DisplayList, Options, build};
use cadcraft_io::{SaveOptions, Version};
use serde_json::json;

const TEXT: Handle = Handle(0x100);
const FRAME: Handle = Handle(0x101);

/// The xdata of the ezdxf example.
const RUN: &str = "1001 ACAD\n1000 ACAD_MTEXT_TEXT_BORDERS_BEGIN\n1070 80\n1070 16\n1070 46\n1040 1.5\n1070 81\n1070 1\n\
                   1070 5\n1005 101\n1000 ACAD_MTEXT_TEXT_BORDERS_END\n";

/// A framed text with `xdata`, and with `polyline` the LWPOLYLINE 101.
fn dxf(xdata: &str, polyline: bool) -> String {
    let mut groups = format!(
        "0 SECTION\n2 HEADER\n9 $ACADVER\n1 AC1015\n0 ENDSEC\n0 SECTION\n2 ENTITIES\n\
         0 MTEXT\n5 100\n100 AcDbEntity\n8 0\n100 AcDbMText\n10 0\n20 0\n30 0\n40 2.5\n41 20\n71 1\n1 Hello\n90 16\n45 1.5\n{xdata}"
    );
    if polyline {
        groups.push_str(
            "0 LWPOLYLINE\n5 101\n100 AcDbEntity\n8 0\n100 AcDbPolyline\n90 4\n70 1\n\
             10 -1.25\n20 1.25\n10 21.25\n20 1.25\n10 21.25\n20 -3.75\n10 -1.25\n20 -3.75\n",
        );
    }
    groups.push_str("0 ENDSEC\n0 EOF");
    groups.lines().map(|l| l.split_once(' ').map_or_else(|| format!("{l}\n"), |(code, value)| format!("{code}\n{value}\n"))).collect()
}

fn read(xdata: &str, polyline: bool) -> Drawing {
    cadcraft_io::read_dxf(dxf(xdata, polyline).as_bytes()).unwrap()
}

fn list(d: &Drawing) -> DisplayList {
    build(d, &Default::default(), &Options::default())
}

fn texts(d: &Drawing) -> Vec<(Handle, MText)> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::MText(t) => Some((e.handle, t.clone())),
            _ => None,
        })
        .collect()
}

/// `d` with the frame bit of text `h` off.
fn unframed(d: &Drawing, h: Handle) -> Drawing {
    let mut plain = d.clone();
    plain
        .modify_entity(h, |e| {
            if let EntityKind::MText(t) = &mut e.kind {
                t.background = None;
            }
        })
        .unwrap();
    plain
}

/// How many primitives text `h` has beyond its letters: the frames drawn round it.
fn frames(d: &Drawing, h: Handle) -> usize {
    let count = |d: &Drawing| list(d).prims.iter().filter(|p| p.handle == h).count();
    count(d) - count(&unframed(d, h))
}

/// The drawing keeps the bit, the run and the polyline the run names.
fn assert_kept(d: &Drawing, route: &str) {
    let (h, t) = texts(d).remove(0);
    assert!(t.framed(), "{route}");
    let x = &d.entity(h).unwrap().common.xdata;
    assert!(x.iter().any(|t| t.value == "ACAD_MTEXT_TEXT_BORDERS_BEGIN") && x.iter().any(|t| t.value == "ACAD_MTEXT_TEXT_BORDERS_END"), "{route}");
    let named = x.iter().find(|t| t.code == 1005).and_then(|t| Handle::parse_hex(&t.value)).expect(route);
    assert!(matches!(d.entity(named).map(|e| &e.kind), Some(EntityKind::LwPolyline(_))), "{route}: {named:?}");
}

#[test]
fn a_text_that_names_a_frame_polyline_draws_no_frame_of_its_own() {
    // With the polyline there or not.
    for polyline in [true, false] {
        let d = read(RUN, polyline);
        assert_eq!(frames(&d, TEXT), 0, "polyline {polyline}");
        let bounds = |d: &Drawing| entity_bounds(d, d.entity(TEXT).unwrap(), 0);
        assert_eq!(bounds(&d), bounds(&unframed(&d, TEXT)), "polyline {polyline}");
    }
}

#[test]
fn a_text_with_the_bit_and_no_full_run_draws_its_frame() {
    for (case, xdata) in [
        ("no xdata", String::new()),
        ("empty run", RUN.replace("1005 101\n", "")),
        ("not a handle", RUN.replace("1005 101\n", "1005 zz\n")),
        ("no end", RUN.replace("1000 ACAD_MTEXT_TEXT_BORDERS_END\n", "")),
        ("another application", RUN.replace("1001 ACAD\n", "1001 OTHER\n")),
    ] {
        assert_eq!(frames(&read(&xdata, false), TEXT), 1, "{case}");
    }
}

#[test]
fn a_window_round_the_letters_takes_a_text_that_names_a_frame_polyline() {
    let mut s = Session::new();
    s.open_drawing(read(RUN, false), "a.dxf", None);
    let plain = unframed(s.doc().unwrap(), TEXT);
    let b = entity_bounds(&plain, plain.entity(TEXT).unwrap(), 0);
    let w = [[b.min.x - 0.1, b.min.y - 0.1], [b.max.x + 0.1, b.max.y + 0.1]];
    let r = s.execute("entities", &json!({"window": w, "crossing": false})).unwrap();
    // The frame of the bit would reach outside this window.
    assert_eq!(r["entities"].as_array().unwrap().len(), 1);
}

#[test]
fn the_frame_bit_xdata_and_polyline_survive_saving() {
    let d = read(RUN, true);
    for version in [Version::R2000, Version::R2018] {
        let saved = cadcraft_io::write_with(&d, "a.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
        let back = cadcraft_io::read(&saved, "a.dxf").unwrap();
        assert_kept(&back, &format!("DXF {version:?}"));
        assert_eq!(frames(&back, texts(&back)[0].0), 0, "DXF {version:?}");
    }
    // The DWG bridge is unavailable on wasm and FreeBSD ARM64.
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        cadcraft_io::dwg_worker::allow_in_process();
        for version in [Version::R2004, Version::R2018] {
            let saved = cadcraft_io::write_with(&d, "a.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
            let back = cadcraft_io::read(&saved, "a.dwg").unwrap();
            assert_kept(&back, &format!("DWG {version:?}"));
            assert_eq!(frames(&back, texts(&back)[0].0), 0, "DWG {version:?}");
        }
    }
}

#[test]
fn a_copied_text_and_polyline_show_one_frame() {
    let mut s = Session::new();
    s.open_drawing(read(RUN, true), "a.dxf", None);
    s.execute("copy", &json!({"handles": [TEXT.hex(), FRAME.hex()], "from": [0, 0], "to": [0, -20]})).unwrap();
    let d = s.doc().unwrap();
    let texts = texts(d);
    assert_eq!(texts.len(), 2);
    for (h, _) in texts {
        assert_eq!(frames(d, h), 0, "{h:?}");
    }
}

/// The copies' xdata still names the original polyline, and the routes that leave the original
/// behind write the null handle.
#[test]
fn copies_taken_without_the_original_polyline_show_one_frame() {
    let copied = || {
        let mut s = Session::new();
        s.open_drawing(read(RUN, true), "a.dxf", None);
        let r = s.execute("copy", &json!({"handles": [TEXT.hex(), FRAME.hex()], "from": [0, 0], "to": [0, -20]})).unwrap();
        let copies: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).filter(|h| *h != TEXT.hex() && *h != FRAME.hex()).collect();
        assert_eq!(copies.len(), 2, "{r}");
        (s, copies)
    };
    let one_frame = |d: &Drawing, route: &str| {
        let texts = texts(d);
        assert_eq!(texts.len(), 1, "{route}");
        assert_eq!(frames(d, texts[0].0), 0, "{route}");
    };

    // The DWG bridge is unavailable on wasm and FreeBSD ARM64.
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        cadcraft_io::dwg_worker::allow_in_process();
        let (mut s, _) = copied();
        s.execute("erase", &json!({"handles": [TEXT.hex(), FRAME.hex()]})).unwrap();
        let saved = cadcraft_io::write_with(s.doc().unwrap(), "a.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
        one_frame(&cadcraft_io::read(&saved, "a.dwg").unwrap(), "DWG without the originals");
    }

    let (mut s, copies) = copied();
    s.execute("copyclip", &json!({"handles": copies})).unwrap();
    s.new_drawing(true);
    s.execute("pasteclip", &json!({"at": [5, 5]})).unwrap();
    one_frame(s.doc().unwrap(), "paste into another drawing");
}
