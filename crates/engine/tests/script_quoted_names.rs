//! Names and file names in double quotes at the prompts that ask for them, as a script or a typed
//! line gives a name with spaces. A test binary of its own: it sets the process-wide drawing reader.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::{Drawing, EntityKind, Linetype};
use serde_json::json;

#[path = "support/temp_dir.rs"]
mod temp_dir;
use temp_dir::TempDir;

/// Every file reads as an empty drawing, and every drawing writes as one line of text.
fn session() -> Session {
    set_io(IoHooks { read: |_, _| Ok(Drawing::new_metric()), write: |_, _| Ok(b"written\n".to_vec()), plot: None });
    Session::new()
}

/// A folder with a space in its name, holding `part one.dwg` and `part.dwg`.
fn folder(tag: &str) -> TempDir {
    let dir = TempDir::new(&format!("quoted {tag}"));
    dir.file("part one.dwg", "x");
    dir.file("part.dwg", "x");
    dir
}

/// The block names of the inserts in model space, and the number of lines.
fn drawn(s: &Session) -> (Vec<String>, usize) {
    let d = s.doc().unwrap();
    let mut inserts = Vec::new();
    let mut lines = 0;
    for e in d.model.iter() {
        match &e.kind {
            EntityKind::Insert(i) => inserts.push(i.block.clone()),
            EntityKind::Line(_) => lines += 1,
            _ => {}
        }
    }
    (inserts, lines)
}

/// Run `script`, then a LINE on its own line: it shows that the script stayed in step.
fn run(s: &mut Session, script: &str) -> (Vec<String>, usize) {
    s.script(&format!("{script}\nLINE 0,0 1,1 \n")).unwrap();
    drawn(s)
}

#[test]
fn insert_takes_a_file_path_with_spaces_in_quotes() {
    let dir = folder("insert");
    let mut s = session();
    let path = dir.path_str("part one.dwg");
    let got = run(&mut s, &format!("-INSERT\n\"{path}\"\n0,0 1 1 0"));
    assert_eq!(got, (vec!["part one".to_string()], 1), "{:?}", s.log);
}

#[test]
fn insert_takes_a_quoted_path_followed_by_the_next_answers_on_its_line() {
    let dir = folder("one-line");
    let mut s = session();
    let path = dir.path_str("part.dwg");
    let got = run(&mut s, &format!("-INSERT \"{path}\" 0,0 1 1 0"));
    assert_eq!(got, (vec!["part".to_string()], 1), "{:?}", s.log);
}

#[test]
fn insert_takes_name_equals_quoted_path_and_the_exploded_form() {
    let dir = folder("forms");
    let mut s = session();
    let path = dir.path_str("part one.dwg");
    let got = run(&mut s, &format!("-INSERT bolt=\"{path}\" 0,0 1 1 0"));
    assert_eq!(got, (vec!["bolt".to_string()], 1), "{:?}", s.log);
    // `*` inserts the objects, not the block: the file's block is defined, nothing is referenced.
    let mut s = session();
    let got = run(&mut s, &format!("-INSERT *\"{path}\" 0,0 1 0"));
    assert_eq!(got, (vec![], 1), "{:?}", s.log);
    assert!(s.doc().unwrap().block("part one").is_some(), "{:?}", s.log);
}

#[test]
fn equals_in_a_quoted_path_is_distinct_from_an_explicit_redefinition() {
    let dir = folder("dir=foo");
    let path = dir.path_str("part one.dwg");
    let missing = dir.path_str("missing part.dwg");
    let mut s = session();
    s.script(&format!("-INSERT \"{missing}\"")).unwrap();
    assert!(s.doc().unwrap().block("missing part").is_none());
    assert!(s.prompt_text().contains("Enter block name"), "{}", s.prompt_text());
    s.script(&format!("\"{path}\" 0,0 1 1 0")).unwrap();
    assert_eq!(drawn(&s).0, ["part one"], "{:?}", s.log);

    s.cmdline("-INSERT").unwrap();
    s.cmdline(&format!("\"{path}\"")).unwrap();
    assert!(s.prompt_text().contains("Redefine it?"), "{}", s.prompt_text());
    s.cancel();

    s.script(&format!("-INSERT bolt=\"{path}\" 0,0 1 1 0\n-INSERT bolt=\"{path}\" 0,0 1 1 0")).unwrap();
    assert_eq!(drawn(&s).0, ["part one", "bolt", "bolt"], "{:?}", s.log);
}

#[test]
fn typed_answers_follow_a_quoted_name_at_an_active_prompt() {
    let mut s = session();
    s.script("LINE 0,0 5,5 \n-BLOCK \"two words\" 0,0 ALL ").unwrap();
    s.cmdline("-INSERT").unwrap();
    s.cmdline("  \"two words\" 0,0 1 1 0").unwrap();
    assert_eq!(drawn(&s).0, ["two words"], "{:?}", s.log);

    s.cmdline("-LAYOUT Copy").unwrap();
    s.cmdline("\"Layout1\" \"Copy 2\"").unwrap();
    assert!(s.doc().unwrap().layouts.iter().any(|l| l.name == "Copy 2"), "{:?}", s.log);
}

#[test]
fn quoted_block_names_bypass_selection_controls() {
    let mut s = session();
    for name in ["door wide", "_door wide", "W", "ALL", "Φ"] {
        let line = s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap();
        let handles = line["handles"].clone();
        s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": handles })).unwrap();
    }
    s.set_selection(Vec::new());
    s.cmdline("BEDIT W").unwrap();
    let prompt = s.current_prompt().unwrap().display();
    assert!(prompt.contains("first corner"), "{prompt}");
    s.cancel();
    for (typed, name) in [("W", "W"), ("_door wide", "_door wide"), ("φ", "Φ")] {
        s.cmdline(&format!("BEDIT \"{typed}\"")).unwrap();
        assert_eq!(s.state().unwrap().block_editor(), Some(name), "{:?}", s.log);
        s.execute("bclose", &json!({ "save": false })).unwrap();
        s.set_selection(Vec::new());
    }

    s.script("blocks.description\n\"ALL\"\nAll doors\n").unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.block("ALL").unwrap().description, "All doors");
    assert!(d.block("door wide").unwrap().description.is_empty());
}

#[test]
fn quoted_property_names_keep_their_underscore() {
    let mut s = session();
    let d = s.doc_mut().unwrap();
    for name in ["A B", "_A B", "_Solo", "A"] {
        d.ensure_layer(name);
    }
    for name in ["Dash wide", "_Dash wide"] {
        d.linetypes.push(Linetype::simple(name, "", &[1.0, -1.0]));
    }
    s.cmdline("LINE 0,0 5,5 ").unwrap();
    s.cmdline("CHPROP ALL  LA").unwrap();
    s.cmdline("\"_A B\"").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().next().unwrap().common.layer, "_A B");
    s.cmdline("LA").unwrap();
    s.cmdline("\"_Solo\"").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().next().unwrap().common.layer, "_Solo");
    s.cmdline("LA").unwrap();
    // No layer `_A`: the quoted answer falls back to `A`, as the unquoted one does.
    s.cmdline("\"_A\"").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().next().unwrap().common.layer, "A");
    s.cmdline("LA").unwrap();
    s.cmdline("\"_Solo\"").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().next().unwrap().common.layer, "_Solo");
    s.cmdline("LA").unwrap();
    s.cmdline("_A").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().next().unwrap().common.layer, "A");
    s.cmdline("").unwrap();

    s.cmdline("CHANGE ALL  P LT").unwrap();
    // No linetype `_DASHED`: a quoted name is refused, not loaded as `DASHED`.
    s.cmdline("\"_DASHED\"").unwrap();
    assert!(s.doc().unwrap().linetype("DASHED").is_none());
    assert_ne!(s.doc().unwrap().model.iter().next().unwrap().common.linetype, "DASHED");
    s.cmdline("\"_Dash wide\"").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().next().unwrap().common.linetype, "_Dash wide");
}

#[test]
fn a_block_name_with_spaces_is_defined_and_inserted_in_quotes() {
    let mut s = session();
    let got = run(&mut s, "LINE 0,0 5,5 \n-BLOCK\n\"two words\"\n0,0\nALL\n\n-INSERT \"two words\" 2,2 1 1 0");
    assert_eq!(got, (vec!["two words".to_string()], 1), "{:?}", s.log);
}

#[test]
fn wblock_takes_an_output_path_with_spaces_in_quotes() {
    let dir = folder("wblock");
    let mut s = session();
    let out = dir.path_str("out file.dxf");
    // The number after the name is the DXF precision.
    let got = run(&mut s, &format!("LINE 0,0 5,5 \n-WBLOCK\n\"{out}\" 16\n\n0,0\nALL\n"));
    assert!(std::path::Path::new(&out).exists(), "{got:?} {:?}", s.log);
    assert_eq!(got.1, 1, "-WBLOCK erases what it writes, and the script stays in step: {:?}", s.log);
}

#[test]
fn a_layout_name_in_quotes_loses_the_quotes() {
    let mut s = session();
    s.script("-LAYOUT New \"sheet two\"\n").unwrap();
    let names: Vec<String> = s.doc().unwrap().layouts.iter().map(|l| l.name.clone()).collect();
    assert!(names.iter().any(|n| n == "sheet two"), "{names:?} {:?}", s.log);
}

#[test]
fn a_typed_line_gives_the_script_file_in_quotes() {
    let dir = folder("script");
    let script = dir.file("draw one.scr", "LINE 0,0 1,1 \n");
    let mut s = session();
    s.cmdline("SCRIPT").unwrap();
    s.cmdline(&format!("\"{script}\"")).unwrap();
    assert_eq!(drawn(&s).1, 1, "{:?}", s.log);
}

#[test]
fn space_is_text_after_an_open_quote_at_a_name_prompt_that_also_takes_points() {
    let mut s = session();
    s.start("bedit").unwrap();
    assert!(!s.space_is_text("abc"));
    assert!(s.space_is_text("\"two "));
    assert!(!s.space_is_text("\"two words\""));
}

/// At a prompt that reads the rest of the line, blanks after the closing quote are not an Enter,
/// as after a name without quotes.
#[test]
fn blanks_after_a_quoted_script_file_are_not_another_input() {
    let dir = folder("blanks");
    let script = dir.file("draw one.scr", "LINE 0,0 1,1 \n");
    for line in [format!("\"{script}\""), format!("\"{script}\"  ")] {
        let mut s = session();
        s.cmdline("SCRIPT").unwrap();
        s.cmdline(&line).unwrap();
        assert_eq!(drawn(&s).1, 1, "{line:?} {:?}", s.log);
    }
    let mut s = session();
    let got = run(&mut s, "-LAYOUT New \"sheet two\"  ");
    assert!(s.doc().unwrap().layouts.iter().any(|l| l.name == "sheet two"), "{got:?} {:?}", s.log);
    assert_eq!(got.1, 1, "the script stays in step: {:?}", s.log);
}

/// Text content keeps its quotes, and so does a quote inside a name.
#[test]
fn free_text_and_quotes_inside_a_name_stay_as_typed() {
    let mut s = session();
    s.script("TEXT 0,0 2.5 0 \"hello world\"\n").unwrap();
    let text: Vec<String> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Text(t) => Some(t.value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(text, ["\"hello world\""]);
    s.script("-LAYOUT New 3\"pipe\n").unwrap();
    assert!(!s.doc().unwrap().layouts.iter().any(|l| l.name == "3pipe"));
}

/// A string a LISP routine gives to `(command …)` is that string.
#[test]
fn a_quoted_lisp_string_keeps_its_quotes() {
    let dir = folder("lisp");
    let mut s = session();
    let path = dir.path_str("part.dwg").replace('\\', "/");
    s.cmdline(&format!("(command \"_.-INSERT\" \"\\\"{path}\\\"\" \"0,0\" 1 1 0)")).unwrap();
    assert_eq!(drawn(&s).0, Vec::<String>::new(), "{:?}", s.log);
}
