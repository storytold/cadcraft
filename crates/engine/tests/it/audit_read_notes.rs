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

#[test]
fn truncated_dxf_clipboard_does_not_replace_a_complete_copy() {
    use cadcraft_engine::cmd::clipboard;

    crate::refedit_xref::hooks();
    // Original, synthetic fixture: two lines. A transport cut after the first complete
    // entity leaves parseable drawing data, but no ENDSEC or EOF.
    let first = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n";
    let second = "0\nLINE\n8\n0\n10\n0\n20\n1\n11\n10\n21\n1\n0\nENDSEC\n0\nEOF\n";
    let full = format!("{first}{second}");
    let recovered = cadcraft_io::read(first.as_bytes(), "partial.dxf").unwrap();
    assert_eq!(recovered.model.len(), 1);
    assert!(!recovered.read_notes.is_empty());

    let mut s = Session::new();
    assert!(clipboard::load_system_text(&mut s, &full));
    assert_eq!(s.clipboard.len(), 2);
    assert!(!clipboard::load_system_text(&mut s, first));
    assert_eq!(s.clipboard.len(), 2, "a partial DXF must not replace the complete copy");

    let mut empty = Session::new();
    assert!(!clipboard::load_system_text(&mut empty, first));
    assert!(empty.clipboard.is_empty());
    // A copy marker in the DXF comment must not prevent a complete inter-window paste.
    let marked = full.replacen("2\nENTITIES\n", "2\nENTITIES\n999\nCADCraft clipboard synthetic marker\n", 1);
    assert!(clipboard::load_system_text(&mut empty, &marked.replace('\n', "\r\n")));
    assert_eq!(empty.clipboard.len(), 2);
}

#[test]
fn interactive_paste_cancels_if_the_clipboard_changes_before_placement() {
    use cadcraft_engine::Input;
    use cadcraft_engine::geom::Vec2;

    for command in ["pasteclip", "pasteblock"] {
        let mut s = Session::new();
        let first = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let second = s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
        s.execute("copyclip", &json!({"handles": [first["handles"][0]]})).unwrap();
        s.start(command).unwrap();
        let point = Vec2::new(100.0, 100.0);
        assert!(s.drag(point).is_some());
        // A programmatic copy can replace the clipboard without ending the active prompt.
        s.execute("copybase", &json!({"handles": [second["handles"][0]], "base": [5, 5]})).unwrap();
        assert!(s.running.is_some());
        assert!(s.drag(point).is_none());
        assert!(s.preview(point).is_empty());
        s.input(Input::Point(point)).unwrap();
        assert!(s.running.is_none());
        assert_eq!(s.doc().unwrap().model.len(), 2, "{command} must not insert the newer copy");
        assert!(s.log.iter().any(|line| line.contains("Paste cancelled")));
    }
}

#[test]
fn recovered_paste_cancels_if_another_copy_appears_before_the_prompt_starts() {
    for command in ["pasteclip", "pasteblock"] {
        let mut s = Session::new();
        let first = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let second = s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
        s.execute("copyclip", &json!({"handles": [first["handles"][0]]})).unwrap();
        let confirmed = s.clipboard_source.as_ref().unwrap().serial;
        // A copy made while the command starts (a paused routine's error handler) replaces the confirmed one.
        s.execute("copybase", &json!({"handles": [second["handles"][0]], "base": [5, 5]})).unwrap();
        s.paste_expects = Some(confirmed);
        s.start(command).unwrap();
        assert!(s.running.is_none());
        assert_eq!(s.doc().unwrap().model.len(), 2, "{command} must not use the newer copy");
        assert!(s.log.iter().any(|line| line.contains("Paste cancelled")));
        assert!(s.paste_expects.is_none());

        // The confirmed copy still pastes.
        let current = s.clipboard_source.as_ref().unwrap().serial;
        s.paste_expects = Some(current);
        s.start(command).unwrap();
        assert!(s.running.is_some(), "{command} starts on the confirmed copy");
    }
}

#[test]
fn a_paste_started_by_an_error_handler_does_not_use_up_the_recovered_paste_expectation() {
    let mut s = Session::new();
    let first = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    s.execute("copyclip", &json!({"handles": [first["handles"][0]]})).unwrap();
    let confirmed = s.clipboard_source.as_ref().unwrap().serial;
    s.cmdline(r#"(defun *error* (msg) (command "COPYCLIP" "L" "") (command "PASTECLIP" "0,0"))"#).unwrap();
    s.cmdline(r#"(command "LINE" "0,5" pause)"#).unwrap();
    assert!(s.running.is_some(), "the routine's LINE waits");
    let before = s.doc().unwrap().model.len();
    // The recovered paste replaces the waiting routine; its handler copies other objects and pastes them.
    s.paste_expects = Some(confirmed);
    s.start("pasteclip").unwrap();
    assert!(s.clipboard_source.as_ref().unwrap().serial != confirmed, "the handler copied");
    assert!(s.running.is_none(), "the recovered paste does not start on the handler's copy");
    assert!(s.log.iter().any(|line| line.contains("Paste cancelled")));
    assert_eq!(s.doc().unwrap().model.len(), before + 1, "only the handler's own paste added an object");
}
