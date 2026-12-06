//! `layerstate-*` and `vl-layerstates-*` (#3001).

#![allow(clippy::unwrap_used)]

use super::tests::session;
use super::value::{Value, to_text};
use crate::Session;

fn eval(s: &mut Session, code: &str) -> String {
    match s.lisp_eval(code, false, true, Vec::<Value>::new()) {
        Ok(Some(Ok(v))) => to_text(&v, true),
        other => panic!("{code}: {:?}", other.map(|o| o.map(|r| r.map(|v| to_text(&v, true))))),
    }
}

/// A drawing with layers WALLS and DOORS (the defaults: on, thawed, unlocked, plotting).
fn drawing() -> Session {
    let mut s = session();
    let d = s.doc_mut().unwrap();
    d.ensure_layer("WALLS");
    d.ensure_layer("DOORS");
    s
}

fn layer(s: &Session, name: &str) -> cadcraft_doc::Layer {
    s.doc().unwrap().layer(name).unwrap().clone()
}

fn change(s: &mut Session, name: &str, f: impl FnOnce(&mut cadcraft_doc::Layer)) {
    f(s.doc_mut().unwrap().layer_mut(name).unwrap());
}

/// The drawing's layer names as a LISP list.
fn names(s: &Session) -> String {
    let n: Vec<String> = s.doc().unwrap().layers.iter().map(|l| format!("{:?}", l.name)).collect();
    format!("({})", n.join(" "))
}

#[test]
fn restore_puts_back_every_property_and_returns_the_layer_names() {
    let mut s = drawing();
    let all = names(&s);
    assert_eq!(eval(&mut s, "(layerstate-save \"base\" nil nil)"), "T");
    change(&mut s, "WALLS", |l| {
        l.on = false;
        l.locked = true;
        l.color = cadcraft_color::Color::Index(1);
        l.transparency = 40;
    });
    assert_eq!(eval(&mut s, "(layerstate-restore \"BASE\" nil)"), all);
    let w = layer(&s, "WALLS");
    assert!(w.on && !w.locked);
    assert_eq!(w.color, cadcraft_color::Color::Index(7));
    assert_eq!(w.transparency, 0);
}

#[test]
fn restore_flags_turn_off_or_freeze_the_layers_the_state_does_not_hold() {
    let mut s = drawing();
    eval(&mut s, "(layerstate-save \"a\" 255 nil)");
    s.doc_mut().unwrap().ensure_layer("NEW");
    eval(&mut s, "(layerstate-restore \"a\" nil 0)");
    let n = layer(&s, "NEW");
    assert!(n.on && !n.frozen, "flag 0 leaves the other layers alone");
    eval(&mut s, "(layerstate-restore \"a\" nil 1)");
    assert!(!layer(&s, "NEW").on);
    assert!(!layer(&s, "NEW").frozen);
    eval(&mut s, "(layerstate-restore \"a\" nil 2)");
    assert!(layer(&s, "NEW").frozen);
    assert!(layer(&s, "WALLS").on && !layer(&s, "WALLS").frozen, "the state's own layers are put back");
    // The current layer is not frozen, held by the state or not (a state that names no layer to
    // make current leaves it).
    s.doc_mut().unwrap().layer_states[0].current = String::new();
    change(&mut s, "NEW", |l| l.frozen = false);
    s.doc_mut().unwrap().header.set_str("CLAYER", "NEW");
    eval(&mut s, "(layerstate-restore \"a\" nil 3)");
    assert!(!layer(&s, "NEW").frozen);
}

#[test]
fn a_state_with_the_current_layer_frozen_leaves_it_thawed() {
    let mut s = drawing();
    s.doc_mut().unwrap().header.set_str("CLAYER", "WALLS");
    change(&mut s, "WALLS", |l| l.frozen = true);
    eval(&mut s, "(layerstate-save \"frz\" 2 nil)");
    change(&mut s, "WALLS", |l| l.frozen = false);
    eval(&mut s, "(layerstate-restore \"frz\" nil)");
    assert!(!layer(&s, "WALLS").frozen);
}

#[test]
fn viewport_overrides_are_refused() {
    let mut s = drawing();
    eval(&mut s, "(layerstate-save \"a\" 255 nil)");
    assert_eq!(eval(&mut s, "(layerstate-restore \"a\" T 4)"), "nil", "flag 4 with a viewport");
    assert_ne!(eval(&mut s, "(layerstate-restore \"a\" nil 4)"), "nil", "flag 4 without one is a plain restore");
}

/// A restore sets only the properties the save's mask names.
#[test]
fn a_state_keeps_the_mask_it_was_saved_with() {
    for save in ["(layerstate-save \"vis\" 1 nil)", "(vl-layerstates-save \"vis\" 1)"] {
        let mut s = drawing();
        assert_eq!(eval(&mut s, save), "T");
        change(&mut s, "WALLS", |l| {
            l.on = false;
            l.color = cadcraft_color::Color::Index(1);
            l.linetype = "HIDDEN".into();
            l.transparency = 40;
        });
        for restore in ["(layerstate-restore \"vis\" nil)", "(vl-layerstates-restore \"vis\")", "(vl-layerstates-restore \"vis\" 33)"] {
            change(&mut s, "WALLS", |l| l.on = false);
            assert_ne!(eval(&mut s, restore), "nil");
            let w = layer(&s, "WALLS");
            assert!(w.on, "{save} {restore}: on/off was saved");
            assert_eq!((w.color, w.linetype.as_str(), w.transparency), (cadcraft_color::Color::Index(1), "HIDDEN", 40), "{save} {restore}");
        }
    }
    // Bits that name no property are refused, and the state saved before stays.
    let mut s = drawing();
    eval(&mut s, "(layerstate-save \"a\" 1 nil)");
    let before = s.doc().unwrap().layer_states.clone();
    assert_eq!(eval(&mut s, "(layerstate-save \"a\" 65536 nil)"), "nil");
    assert_eq!(s.doc().unwrap().layer_states, before);
}

/// BricsCAD's masks for every property all restore the same.
#[test]
fn bricscad_masks_for_every_property_are_equivalent() {
    for mask in ["nil", "-1", "1023", "65535"] {
        let mut s = drawing();
        eval(&mut s, &format!("(vl-layerstates-save \"base\" {mask})"));
        change(&mut s, "WALLS", |l| l.transparency = 40);
        assert_eq!(eval(&mut s, &format!("(vl-layerstates-restore \"base\" {mask})")), "T");
        assert_eq!(layer(&s, "WALLS").transparency, 0, "{mask}");
    }
}

/// A state LAYERSTATE saved with blanks around its name is reached by the name that is listed.
#[test]
fn a_name_with_blanks_around_it_is_found_as_listed() {
    let mut s = drawing();
    s.execute("layerstate.save", &serde_json::json!({ "name": " base " })).unwrap();
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), "(\" base \")");
    assert_eq!(eval(&mut s, "(layerstate-has \" base \")"), "T");
    assert_ne!(eval(&mut s, "(layerstate-restore \" base \" nil)"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-delete \" base \")"), "T");
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), "nil");
}

/// With `" base "` and `"base"` both saved, saving or renaming either never leaves two states of
/// one name.
#[test]
fn a_blank_padded_name_and_its_trimmed_twin_stay_two_states() {
    let mut s = drawing();
    for name in [" base ", "base"] {
        s.execute("layerstate.save", &serde_json::json!({ "name": name })).unwrap();
    }
    let both = "(\" base \" \"base\")";
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), both);
    assert_eq!(eval(&mut s, "(layerstate-save \" base \" 1 nil)"), "T");
    assert_eq!(eval(&mut s, "(vl-layerstates-save \"base\")"), "T");
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), both);
    // Renaming `" base "` would store `"base"`, which the other state has.
    assert_eq!(eval(&mut s, "(layerstate-rename \" base \" \" base \")"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), both);
}

/// A call that changes nothing records no undo step, so redo stays.
#[test]
fn a_call_that_fails_keeps_redo() {
    for call in [
        "(layerstate-restore \"missing\" nil)",
        "(vl-layerstates-restore \"missing\")",
        "(layerstate-delete \"missing\")",
        "(layerstate-rename \"missing\" \"x\")",
        "(layerstate-rename \"a\" \"b\")",
        "(layerstate-save \"a/b\" 1 nil)",
        "(layerstate-save \"c\" 65536 nil)",
    ] {
        let mut s = drawing();
        eval(&mut s, "(layerstate-save \"a\" 1 nil)");
        eval(&mut s, "(layerstate-save \"b\" 1 nil)");
        s.execute("circle", &serde_json::json!({ "center": [0, 0], "radius": 1 })).unwrap();
        s.undo().unwrap();
        assert!(!s.state().unwrap().redo.is_empty());
        assert_eq!(eval(&mut s, call), "nil", "{call}");
        assert!(!s.state().unwrap().redo.is_empty(), "{call}");
    }
}

#[test]
fn has_getnames_rename_delete() {
    let mut s = drawing();
    assert_eq!(eval(&mut s, "(layerstate-has \"one\")"), "nil");
    eval(&mut s, "(layerstate-save \"one\" 1 nil)");
    eval(&mut s, "(layerstate-save \"two\" 1 nil)");
    assert_eq!(eval(&mut s, "(layerstate-has \"ONE\")"), "T");
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), "(\"one\" \"two\")");
    assert_eq!(eval(&mut s, "(layerstate-getnames T nil)"), "(\"one\" \"two\")");
    // Saving over a name replaces the state, it doesn't add one.
    eval(&mut s, "(layerstate-save \"One\" 1 nil)");
    assert_eq!(eval(&mut s, "(length (layerstate-getnames))"), "2");
    assert_eq!(eval(&mut s, "(layerstate-rename \"one\" \"first\")"), "T");
    assert_eq!(eval(&mut s, "(layerstate-has \"one\")"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-rename \"first\" \"two\")"), "nil", "the new name is taken");
    assert_eq!(eval(&mut s, "(layerstate-rename \"nope\" \"x\")"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-delete \"first\")"), "T");
    assert_eq!(eval(&mut s, "(layerstate-delete \"first\")"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-restore \"first\" nil)"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), "(\"two\")");
}

#[test]
fn unusable_names_and_hidden_view_snapshots_are_refused() {
    let mut s = drawing();
    assert_eq!(eval(&mut s, "(layerstate-save \"\" 1 nil)"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-save \"*VIEW x\" 1 nil)"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-save \"a/b\" 1 nil)"), "nil");
    s.doc_mut().unwrap().layer_states.push(cadcraft_doc::LayerState::new("*VIEW v", Vec::new(), ""));
    assert_eq!(eval(&mut s, "(layerstate-has \"*VIEW v\")"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-delete \"*VIEW v\")"), "nil");
    assert_eq!(eval(&mut s, "(layerstate-getnames)"), "nil");
    // A mask that is not an integer is an error, not a panic.
    assert!(matches!(s.lisp_eval("(layerstate-save \"x\" \"1\" nil)", false, true, Vec::<Value>::new()), Ok(Some(Err(_)))));
}

#[test]
fn bricscad_restore_takes_a_property_mask_and_an_action_for_other_layers() {
    let mut s = drawing();
    assert_eq!(eval(&mut s, "(vl-layerstates-save \"base\")"), "T");
    change(&mut s, "WALLS", |l| {
        l.on = false;
        l.locked = true;
        l.color = cadcraft_color::Color::Index(1);
    });
    // Only on/off (1) and color (32): the lock stays as changed.
    assert_eq!(eval(&mut s, "(vl-layerstates-restore \"base\" 33)"), "T");
    let w = layer(&s, "WALLS");
    assert!(w.on, "on/off is in the mask");
    assert_eq!(w.color, cadcraft_color::Color::Index(7), "color is in the mask");
    assert!(w.locked, "lock is outside the mask and keeps its change");
    // -1 is every property; undefaction 1 turns off a layer the state doesn't hold.
    s.doc_mut().unwrap().ensure_layer("NEW");
    assert_eq!(eval(&mut s, "(vl-layerstates-restore \"base\" -1 nil 1)"), "T");
    assert!(!layer(&s, "WALLS").locked);
    assert!(!layer(&s, "NEW").on);
    assert_eq!(eval(&mut s, "(vl-layerstates-restore \"nope\")"), "nil");
}

#[test]
fn the_other_bricscad_names_and_symbol_names() {
    let mut s = drawing();
    assert_eq!(eval(&mut s, "(vl-layerstates-save 'b nil nil)"), "T");
    assert_eq!(eval(&mut s, "(layerstate-has \"b\")"), "T");
    assert_eq!(eval(&mut s, "(vl-layerstates-has 'B)"), "T");
    assert_eq!(eval(&mut s, "(vl-layerstates-rename \"b\" \"c\")"), "T");
    assert_eq!(eval(&mut s, "(vl-layerstates-list)"), "(\"c\")");
    assert_eq!(eval(&mut s, "(vl-layerstates-delete \"c\")"), "T");
    assert_eq!(eval(&mut s, "(vl-layerstates-has \"c\")"), "nil");
}
