//! AutoComplete offers a user alias while its beginning is typed
//! (`cmd::file::user_aliases_starting_with`). The aliases are process-wide, so this file keeps to
//! one test at a time (the binary's one lock, `main.rs`).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::user_aliases_starting_with;
use serde_json::json;

use crate::ONE_AT_A_TIME;

fn pair(alias: &str, command: &str) -> (String, String) {
    (alias.to_string(), command.to_string())
}

/// An alias keeps its capitals past ASCII (only ASCII is lower-cased), and a lower-case prefix
/// still offers it, as Enter runs the whole name typed in lower case.
#[test]
fn a_lower_case_prefix_offers_an_alias_with_capitals_past_ascii() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
    s.execute("aliasedit", &json!({ "set": { "LÄNGE": "lengthen", "ÉX": "explode" } })).unwrap();
    let umlaut = user_aliases_starting_with("lä");
    let accent = user_aliases_starting_with("é");
    let ascii = user_aliases_starting_with("l");
    let other = user_aliases_starting_with("lö");
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
    assert_eq!(umlaut, vec![pair("lÄnge", "lengthen")]);
    assert_eq!(accent, vec![pair("Éx", "explode")]);
    // An ASCII prefix finds it once, not again in the case-blind pass.
    assert_eq!(ascii, vec![pair("lÄnge", "lengthen")]);
    assert!(other.is_empty(), "{other:?}");
}
