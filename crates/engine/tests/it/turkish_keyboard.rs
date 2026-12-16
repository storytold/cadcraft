//! A command, alias or keyword typed in capitals with a Turkish keyboard layout works as its Latin
//! name: Caps Lock types the i key as the dotted capital İ, so LINE comes out as LİNE.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;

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
