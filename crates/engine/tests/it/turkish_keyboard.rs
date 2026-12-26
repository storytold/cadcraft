//! A command, alias or keyword typed in capitals with a Turkish keyboard layout works as its Latin
//! name: Caps Lock types the i key as the dotted capital İ, so LINE comes out as LİNE.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use serde_json::json;

/// LİNE draws a line like LINE, and the alias MI typed as Mİ starts MIRROR.
#[test]
fn turkish_capital_i_commands_start_like_the_latin_ones() {
    let mut s = Session::new();
    s.script("LİNE 0,0 10,0\n\n").unwrap();
    let lines = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
    assert_eq!(lines, 1, "{}", s.prompt_text());

    s.start("Mİ").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("mirror"), "{}", s.prompt_text());
}

/// WİDTH answers RECTANG's first prompt as Width does.
#[test]
fn turkish_capital_i_keywords_match_prompt_options() {
    let mut s = Session::new();
    s.start("RECTANG").unwrap();
    let width = s.current_prompt().and_then(|p| p.match_keyword("WİDTH"));
    assert_eq!(width.as_deref(), Some("Width"), "{}", s.prompt_text());
}

/// PREVİOUS is the keys of Previous at a selection prompt; once a block has that name, typing it
/// at BEDIT's "block name or select" opens the block.
#[test]
fn a_block_named_like_the_turkish_keys_of_a_selection_word_opens_at_a_name_or_select_prompt() {
    let mut s = Session::new();
    let l = s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap()["handles"][0].clone();
    s.execute("block", &json!({ "name": "PREVİOUS", "base": [0, 0], "handles": [l] })).unwrap();
    for typed in ["PREVİOUS", "prevİous"] {
        s.start("BEDIT").unwrap();
        s.cmdline(typed).unwrap();
        let open = s.state().unwrap().block_editor().map(str::to_string);
        assert_eq!(open.as_deref(), Some("PREVİOUS"), "{typed}: {}", s.prompt_text());
        s.execute("bclose", &json!({ "save": false })).unwrap();
    }
}
