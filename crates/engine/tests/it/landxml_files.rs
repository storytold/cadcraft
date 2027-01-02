//! A LandXML file is imported, not opened as the drawing's own file, and what it leaves out is told.

use cadcraft_engine::Session;
use serde_json::json;

use crate::temp_dir::TempDir;

const SITE: &str = r#"<LandXML><Units><Metric linearUnit="meter"/></Units><Surfaces><Surface name="Pit"><Definition surfType="TIN">
<Pnts><P id="1">0 0 10</P><P id="2">0 10 20</P><P id="3">10 0 30</P></Pnts><Faces><F>1 2 3</F></Faces>
</Definition></Surface></Surfaces><Alignments/></LandXML>"#;

fn session() -> Session {
    crate::refedit_xref::hooks();
    Session::new()
}

/// QSAVE must not write a DXF over the surface export, whatever the export is called.
#[test]
fn an_opened_landxml_file_is_not_the_drawings_own_file() {
    let dir = TempDir::new("landxml-open");
    for name in ["surface", "surface.dxf", "surface.xml"] {
        let path = dir.join(name);
        std::fs::write(&path, SITE).unwrap();
        let mut s = session();
        s.execute("open", &json!({ "path": path })).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), 1, "{name}: the surface is read");
        assert!(s.state().unwrap().path.is_none(), "{name}: QSAVE asks where to save");
    }
}

#[test]
fn import_tells_what_the_file_holds_and_was_not_read() {
    let dir = TempDir::new("landxml-import");
    let path = dir.join("surface.xml");
    std::fs::write(&path, SITE).unwrap();
    let mut s = session();
    let r = s.execute("import", &json!({ "path": path })).unwrap();
    assert!(r["warnings"].to_string().contains("Alignments"), "{r}");
    assert!(s.log.iter().any(|l| l.contains("Alignments")), "{:?}", s.log);
}
