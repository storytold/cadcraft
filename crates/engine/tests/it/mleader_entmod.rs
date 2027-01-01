//! `entmod` of a multileader's own `entget` list keeps what the list can't say: the multileader
//! style, the text style, the content block, its attribute values and an arrow size of 0.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::{EntityKind, MLeader};
use serde_json::json;

/// A session with `entget` / `entmod` and a current multileader style "Callout" that writes in
/// the text style "Notes".
fn session() -> Session {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::new();
    s.execute("style", &json!({"name": "Notes"})).unwrap();
    s.execute("mleaderstyle", &json!({"name": "Callout", "textStyle": "Notes", "current": true})).unwrap();
    s
}

fn last_mleader(s: &Session) -> MLeader {
    match &s.doc().unwrap().model.iter().last().unwrap().kind {
        EntityKind::MLeader(m) => m.clone(),
        other => panic!("not a multileader: {other:?}"),
    }
}

/// `entmod` of the last object's list as `entget` gave it, which must be accepted.
fn put_back(s: &mut Session) {
    let r = s.execute("lisp", &json!({"code": "(if (entmod (entget (entlast))) 1 0)"})).unwrap();
    assert_eq!(r["value"], json!("1"), "{r}");
}

#[test]
fn entmod_keeps_a_multileaders_style_and_text_style() {
    let mut s = session();
    s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    put_back(&mut s);
    let m = last_mleader(&s);
    let t = m.text.expect("text content");
    assert_eq!((m.style.as_str(), t.style.as_str(), t.contents.as_str()), ("Callout", "Notes", "note"));
}

fn lisp(s: &mut Session, code: &str) -> serde_json::Value {
    s.execute("lisp", &json!({ "code": code })).unwrap()["value"].clone()
}

#[test]
fn entmod_takes_new_text_and_keeps_the_rest() {
    let mut s = session();
    s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    let mut expected = last_mleader(&s);
    expected.text.as_mut().unwrap().contents = "changed".into();
    let code = "(setq e (entget (entlast))) (if (entmod (subst (cons 304 \"changed\") (assoc 304 e) e)) 1 0)";
    assert_eq!(lisp(&mut s, code), json!("1"));
    assert_eq!(last_mleader(&s), expected);
}

#[test]
fn entmod_keeps_an_arrow_size_of_zero_until_the_list_changes_it() {
    let mut s = session();
    s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind {
                m.arrow_size = 0.0;
            }
        })
        .unwrap();
    put_back(&mut s);
    assert_eq!(last_mleader(&s).arrow_size, 0.0);
    let code = "(setq e (entget (entlast))) (if (entmod (subst (cons 140 0.18) (assoc 140 e) e)) 1 0)";
    assert_eq!(lisp(&mut s, code), json!("1"));
    assert_eq!(last_mleader(&s).arrow_size, 0.18);
}

#[test]
fn entmod_of_the_text_rotation_leaves_an_arrow_size_of_zero() {
    let mut s = session();
    s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind {
                m.arrow_size = 0.0;
            }
        })
        .unwrap();
    // In the context, 42 and 13 turn the text; the entity's own 42 is the arrow size.
    let code = "(setq e (entget (entlast)) out nil ctx nil done nil)
        (foreach g e
          (if (= (car g) 300) (setq ctx T))
          (if (and ctx (not done) (= (car g) 42)) (setq g (cons 42 45.0) done T))
          (if (and ctx (= (car g) 13)) (setq g (list 13 0.0 1.0 0.0)))
          (setq out (cons g out)))
        (if (entmod (reverse out)) 1 0)";
    assert_eq!(lisp(&mut s, code), json!("1"));
    let m = last_mleader(&s);
    assert_ne!(m.text.unwrap().rotation, 0.0);
    assert_eq!(m.arrow_size, 0.0);
}

#[test]
fn entmod_refuses_block_content_without_a_block() {
    let mut s = session();
    s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    let before = last_mleader(&s);
    let code = "(setq e (entget (entlast))) (if (entmod (subst (cons 296 1) (assoc 296 e) e)) 1 0)";
    assert_eq!(lisp(&mut s, code), json!("0"));
    assert_eq!(last_mleader(&s), before);
}

#[test]
fn entmod_refuses_a_handle_that_entget_did_not_give() {
    let mut s = session();
    s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    let before = last_mleader(&s);
    let code = "(setq e (entget (entlast))) (if (entmod (subst (cons 340 \"1F\") (assoc 340 e) e)) 1 0)";
    assert_eq!(lisp(&mut s, code), json!("0"));
    assert_eq!(last_mleader(&s), before);
}

#[test]
fn entmod_keeps_a_multileaders_block_and_attribute_values() {
    let mut s = session();
    s.execute("attdef", &json!({"tag": "NO", "default": "1", "at": [0, 0], "height": 1})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "TAG", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    // A reference of the block gives the attribute as the content holds it; it is then removed.
    s.execute("insert", &json!({"name": "TAG", "at": [10, 5], "attribs": {"NO": "42"}})).unwrap();
    let (reference, attribs) = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some((e.handle, i.attribs.clone())) } else { None })
        .unwrap();
    s.execute("erase", &json!({"handles": [reference.hex()]})).unwrap();
    s.execute("mleader", &json!({"points": [[0, 0], [10, 5]], "block": "TAG", "blockAttach": "insertion"})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind
                && let Some(b) = &mut m.block
            {
                b.attribs = attribs;
            }
        })
        .unwrap();
    let values = |m: &MLeader| {
        m.block.as_ref().map(|b| (b.block.clone(), b.attribs.iter().map(|a| (a.tag.clone(), a.text.value.clone())).collect::<Vec<_>>()))
    };
    let expected = Some(("TAG".to_string(), vec![("NO".to_string(), "42".to_string())]));
    let before = last_mleader(&s);
    assert_eq!(values(&before), expected, "before entmod");
    put_back(&mut s);
    assert_eq!(values(&last_mleader(&s)), expected);
    assert_eq!(last_mleader(&s), before);
    // The list reads as having no block, so turning block content on can't be followed.
    let on = "(subst (cons 296 1) (assoc 296 e) e)";
    // It has no attribute values either: the only 302 opens the leader, and a value added is no
    // value of the list's.
    let opener = "(subst (cons 302 \"7\") (assoc 302 e) e)";
    let added = "(append e (list (cons 302 \"7\")))";
    for edit in [on, opener, added] {
        assert_eq!(lisp(&mut s, &format!("(setq e (entget (entlast))) (if (entmod {edit}) 1 0)")), json!("0"), "{edit}");
        assert_eq!(last_mleader(&s), before, "{edit}");
    }
}

/// `entmod` of the list after `edit` has run on it, as 1 (accepted) or 0.
fn entmod_of_edited(edit: &str) -> (serde_json::Value, bool) {
    let mut s = session();
    s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    let before = last_mleader(&s);
    let code = format!("(setq e (entget (entlast))) {edit} (if (entmod e) 1 0)");
    let value = lisp(&mut s, &code);
    (value, last_mleader(&s) == before)
}

/// Drops the first group `closer`, and gives every handle 340 after the context data another value.
fn without_closer(closer: i32) -> String {
    format!(
        "(setq out nil gone nil after nil)
        (foreach g e
          (if (= (car g) 301) (setq after T))
          (if (and after (= (car g) 340)) (setq g (cons 340 \"1F\")))
          (if (and (not gone) (= (car g) {closer})) (setq gone T) (setq out (cons g out))))
        (setq e (reverse out))"
    )
}

#[test]
fn entmod_refuses_a_leader_that_is_not_closed() {
    assert_eq!(entmod_of_edited(&without_closer(303)), (json!("0"), true));
}

#[test]
fn entmod_refuses_a_leader_line_that_is_not_closed() {
    assert_eq!(entmod_of_edited(&without_closer(305)), (json!("0"), true));
}

#[test]
fn entmod_refuses_a_leader_line_closed_without_being_opened() {
    let edit = "(setq e (vl-remove-if (function (lambda (g) (equal g (cons 304 \"LEADER_LINE{\")))) e))";
    assert_eq!(entmod_of_edited(edit), (json!("0"), true));
}

#[test]
fn entmod_refuses_a_leader_opened_inside_another() {
    let edit = "(setq out nil)
        (foreach g e
          (setq out (cons g out))
          (if (= (car g) 302) (setq out (cons g out))))
        (setq e (reverse out))";
    assert_eq!(entmod_of_edited(edit), (json!("0"), true));
}

#[test]
fn entmod_refuses_a_context_that_is_not_closed() {
    assert_eq!(entmod_of_edited(&without_closer(301)), (json!("0"), true));
}

#[test]
fn entmod_refuses_a_missing_context_opener_after_removing_the_last_leader() {
    let mut s = session();
    let m = s.execute("mleader", &json!({"points": [[0, 0], [20, 20]], "text": "note"})).unwrap();
    s.execute("mleaderedit.remove", &json!({"handle": m["handle"], "index": 0})).unwrap();
    let before = last_mleader(&s);
    assert!(before.leaders.is_empty());
    put_back(&mut s);
    assert_eq!(last_mleader(&s), before);
    let code = "(setq e (entget (entlast))) (if (entmod (vl-remove (assoc 300 e) e)) 1 0)";
    assert_eq!((lisp(&mut s, code), last_mleader(&s) == before), (json!("0"), true));
}

#[test]
fn entmod_refuses_closing_groups_after_the_context() {
    for code in [301, 303, 305] {
        let edit = format!("(setq e (append e (list (cons {code} \"}}\"))))");
        assert_eq!(entmod_of_edited(&edit), (json!("0"), true), "{code}");
    }
}

#[test]
fn entmod_refuses_a_closing_group_of_an_enclosing_section() {
    // The group is added after the opener, so every section still has its own closing group.
    for (opener, closer) in [("LEADER{", 301), ("LEADER_LINE{", 301), ("LEADER_LINE{", 303)] {
        let edit = format!(
            "(setq out nil added 0)
            (foreach g e
              (setq out (cons g out))
              (if (equal (cdr g) \"{opener}\") (setq out (cons (cons {closer} \"}}\") out) added (1+ added))))
            (setq e (if (= added 1) (reverse out)))"
        );
        assert_eq!(entmod_of_edited(&edit), (json!("0"), true), "{closer} after {opener}");
    }
}
