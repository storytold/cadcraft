use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::base64_encode;
use serde_json::json;

#[test]
fn open_audit_and_recover_warn_about_a_partial_read_without_counting_it_as_a_repair() {
    crate::refedit_xref::hooks();
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[1, 2], [3, 4]]})).unwrap();
    let full = cadcraft_io::write_dxf(s.doc().unwrap());
    // Cut just before the final code/value pair. The drawing itself needs no repairs.
    let cut = full.lines().take(full.lines().count() - 2).collect::<Vec<_>>().join("\n");
    let file = json!({"name": "cut.dxf", "data": base64_encode(cut.as_bytes())});
    for (cmd, params) in [("open", &file), ("audit", &json!({})), ("audit", &json!({"fix": true})), ("recover", &file)] {
        s.log.clear();
        let r = s.execute(cmd, params).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.model.len(), 1);
        assert!(matches!(d.read_notes.as_slice(), [note] if note.contains("EOF")));
        assert_eq!(r["warnings"], json!(d.read_notes), "{cmd}");
        assert_eq!(s.log.iter().filter(|l| **l == d.read_notes[0]).count(), 1, "{cmd}");
        if cmd != "open" {
            assert_eq!(r["errors"], 0, "{cmd}");
            assert_eq!(r["fixed"], 0, "{cmd}");
        }
        assert!(!s.state().unwrap().is_dirty(), "{cmd}");
    }
}
