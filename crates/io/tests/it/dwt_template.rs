//! Drawing templates (#552): a `.dwt` is written as DWG content and read back, and a template
//! named `.dwt` that holds DXF text reads too.

use cadcraft_doc::{Drawing, Layer};
use cadcraft_io::{SaveOptions, Version, read, write, write_with};

fn office() -> Drawing {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer::new("A-WALL"));
    d
}

#[test]
fn dwt_is_written_as_dwg_and_read_back() {
    cadcraft_io::dwg_worker::allow_in_process();
    let bytes = write(&office(), "office.dwt").unwrap();
    assert!(bytes.starts_with(b"AC10"), "a template is DWG content");
    let back = read(&bytes, "office.dwt").unwrap();
    assert!(back.layers.iter().any(|l| l.name == "A-WALL"));
    assert_eq!(back.header.i64("MEASUREMENT", 0), 1);
}

#[test]
fn a_dxf_template_reads_under_either_name() {
    let dxf = write(&office(), "office.dxf").unwrap();
    for name in ["office.dxf", "office.dwt"] {
        assert!(read(&dxf, name).unwrap().layers.iter().any(|l| l.name == "A-WALL"), "{name}");
    }
}

#[test]
fn dwt_write_with_honours_explicit_version_and_keeps_default() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = office();
    let explicit = write_with(&d, "x.dwt", &SaveOptions { version: Some(Version::R2010), binary: false }).unwrap();
    assert_eq!(explicit.get(..6), Some(Version::R2010.code().as_bytes()), "explicit version must reach .dwt output");

    // Without an explicit version, .dwt keeps the drawing's version (at least R2004, matching write()).
    let default_dwt = write_with(&d, "x.dwt", &SaveOptions::default()).unwrap();
    let plain_dwt = write(&d, "x.dwt").unwrap();
    assert_eq!(default_dwt.get(..6), plain_dwt.get(..6));
    assert_eq!(default_dwt.get(..6), Some(Version::R2018.code().as_bytes()));

    let mut r2000 = office();
    r2000.header.set_str("ACADVER", Version::R2000.code());
    let default_r2000 = write_with(&r2000, "x.dwt", &SaveOptions::default()).unwrap();
    assert_eq!(default_r2000.get(..6), Some(Version::R2004.code().as_bytes()));
    let explicit_r2000 = write_with(&r2000, "x.dwt", &SaveOptions { version: Some(Version::R2000), binary: false }).unwrap();
    assert_eq!(explicit_r2000.get(..6), Some(Version::R2000.code().as_bytes()));
}
