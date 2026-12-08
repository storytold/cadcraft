//! The clipboard travels as DXF text through the system clipboard even from a drawing read from
//! a DXF before 2007, whose text the writer would put in the header's code page: one accented
//! letter made the bytes invalid UTF-8 and nothing reached the system clipboard (#3592). In its
//! own test binary because it installs the real io hooks for the whole process.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::clipboard;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::EntityKind;
use serde_json::json;

/// The real DXF reader and writer.
fn install() {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
}

/// An R12 DXF (AC1009, ANSI_1252) with one TEXT "ÁRVORE", the `Á` as its code page byte.
fn r12_with_accented_text() -> Vec<u8> {
    let mut b = b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n9\n$DWGCODEPAGE\n3\nANSI_1252\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n0\n20\n0\n40\n1\n1\n"
        .to_vec();
    b.extend_from_slice(b"\xc1RVORE");
    b.extend_from_slice(b"\n0\nENDSEC\n0\nEOF\n");
    b
}

fn texts(s: &Session) -> Vec<String> {
    s.clipboard.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.value.clone()) } else { None }).collect()
}

#[test]
fn accented_text_from_an_r12_drawing_reaches_another_window() {
    install();
    let d = cadcraft_io::read(&r12_with_accented_text(), "old.dxf").expect("R12 DXF reads");
    let mut s = Session::empty();
    s.open_drawing(d, "old", None);
    let handles: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    assert_eq!(handles.len(), 1);
    s.execute("copybase", &json!({ "handles": handles, "base": [0, 0] })).unwrap();
    assert_eq!(texts(&s), ["ÁRVORE"]);

    let text = clipboard::system_text(&s).expect("the clipboard as DXF text");

    // Another CADCraft (here: a fresh session) pastes it.
    let mut t = Session::empty();
    t.open_drawing(cadcraft_engine::doc::Drawing::new_metric(), "new", None);
    assert!(clipboard::load_system_text(&mut t, &text));
    assert_eq!(texts(&t), ["ÁRVORE"]);
}
