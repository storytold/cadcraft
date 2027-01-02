//! VPSYNC: layout viewports that show one continuous picture with a master viewport (#5402).

use cadcraft_engine::doc::{EntityKind, Handle, Space, Viewport};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::Vec2;
use serde_json::json;

fn viewport(s: &Session, h: Handle) -> Viewport {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Viewport(v) => v.clone(),
        k => panic!("not a viewport: {k:?}"),
    }
}

/// Changes viewport `h` in place.
fn change(s: &mut Session, h: Handle, f: impl Fn(&mut Viewport)) {
    let changed = |e: &mut cadcraft_engine::doc::Entity| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            f(v);
        }
    };
    s.doc_mut().unwrap().modify_entity(h, changed).unwrap();
}

/// Layout1 with three viewports of different sizes, each with a view of its own.
fn session() -> (Session, [Handle; 3]) {
    let mut s = Session::new();
    s.new_drawing(true);
    s.execute("line", &json!({ "points": [[0, 0], [1000, 500]] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let old: Vec<String> = s
        .doc()
        .unwrap()
        .layout("Layout1")
        .unwrap()
        .entities
        .iter()
        .filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1))
        .map(|e| e.handle.hex())
        .collect();
    if !old.is_empty() {
        s.execute("erase", &json!({ "handles": old })).unwrap();
    }
    let mut add = |x: f64, w: f64, h: f64, scale: &str| {
        let r = s.execute("mview", &json!({ "p1": [x, 20], "p2": [x + w, 20.0 + h] })).unwrap();
        let v = Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
        s.execute("viewport.set", &json!({ "handle": v.hex(), "scale": scale, "center": [x, 7] })).unwrap();
        v
    };
    let all = [add(10.0, 60.0, 60.0, "1:10"), add(80.0, 90.0, 40.0, "1:3"), add(180.0, 40.0, 100.0, "2:1")];
    (s, all)
}

fn click(s: &mut Session, x: f64) {
    s.input(Input::Point(Vec2::new(x, 40.0))).unwrap();
}

/// Whether two viewports show the model as one picture: a point of it is at one place on the sheet.
fn one_picture(a: &Viewport, b: &Viewport) -> bool {
    [(0.0, 0.0), (1000.0, 0.0), (-300.0, 450.0)].iter().all(|(x, y)| {
        let m = Vec2::new(*x, *y);
        a.model_to_paper(m).near(b.model_to_paper(m), 1e-6)
    })
}

#[test]
fn the_others_take_the_masters_picture_and_keep_their_frames() {
    let (mut s, [a, b, c]) = session();
    // A plain master, a turned one, and one that shows the model from below.
    for (twist, from_below) in [(0.0, false), (0.7, false), (-2.0, true)] {
        change(&mut s, a, |v| (v.twist, v.from_below) = (twist, from_below));
        let was = [viewport(&s, a), viewport(&s, b), viewport(&s, c)];
        let r = s.execute("vpsync", &json!({ "master": a.hex(), "handles": [b.hex(), a.hex()] })).unwrap();
        assert_eq!(r["viewports"].as_array().unwrap().len(), 1, "the master isn't one of the others: {r}");
        let now = [viewport(&s, a), viewport(&s, b), viewport(&s, c)];
        assert_eq!((&now[0], &now[2]), (&was[0], &was[2]), "the master and the one not given stay");
        assert!(one_picture(&now[0], &now[1]) && !one_picture(&now[0], &now[2]), "{now:?}");
        assert_eq!((now[1].center, now[1].width, now[1].height), (was[1].center, was[1].width, was[1].height));
    }
    // A second time there is nothing to change, and no undo step for it.
    let revision = s.state().unwrap().revision;
    let r = s.execute("vpsync", &json!({ "master": a.hex(), "handles": [b.hex()] })).unwrap();
    assert_eq!((r["changed"].as_u64(), s.state().unwrap().revision), (Some(0), revision));
}

#[test]
fn a_locked_viewport_keeps_its_view_and_is_told() {
    let (mut s, [a, b, c]) = session();
    s.execute("viewport.set", &json!({ "handle": b.hex(), "locked": true })).unwrap();
    let was = viewport(&s, b);
    let r = s.execute("vpsync", &json!({ "master": a.hex(), "handles": "all" })).unwrap();
    assert_eq!(r["locked"], json!([b.hex()]));
    assert_eq!(viewport(&s, b), was);
    assert!(one_picture(&viewport(&s, a), &viewport(&s, c)));
    let e = s.execute("vpsync", &json!({ "master": a.hex(), "handles": [b.hex()] })).unwrap_err();
    assert!(e.to_string().contains("locked"), "{e}");
    // A locked one can be the master: its own view doesn't change.
    s.execute("vpsync", &json!({ "master": b.hex(), "handles": [a.hex()] })).unwrap();
    assert_eq!(viewport(&s, b), was);
    assert!(one_picture(&viewport(&s, a), &was));
}

/// A viewport that is turned off can be picked, and so is one of all.
#[test]
fn a_viewport_turned_off_is_lined_up_too() {
    let (mut s, [a, b, c]) = session();
    s.execute("erase", &json!({ "handles": [c.hex()] })).unwrap();
    change(&mut s, b, |v| v.on = false);
    let was = viewport(&s, b);
    s.execute("vpsync", &json!({ "master": a.hex(), "handles": "all" })).unwrap();
    assert!(one_picture(&viewport(&s, a), &viewport(&s, b)) && !viewport(&s, b).on);
    change(&mut s, b, |v| *v = was.clone());
    s.start("vpsync").unwrap();
    click(&mut s, 30.0);
    s.input(Input::Keyword("All".into())).unwrap();
    assert!(s.running.is_none() && one_picture(&viewport(&s, a), &viewport(&s, b)));
}

/// A locked viewport keeps its view, so one that is of no use there is no reason to stop.
#[test]
fn a_locked_viewport_without_a_usable_view_is_passed_over() {
    for all in [false, true] {
        let (mut s, [a, b, c]) = session();
        change(&mut s, b, |v| (v.view_height, v.locked) = (1e-13, true));
        let handles = if all { json!("all") } else { json!([b.hex(), c.hex()]) };
        let r = s.execute("vpsync", &json!({ "master": a.hex(), "handles": handles })).unwrap();
        assert_eq!(r["locked"], json!([b.hex()]));
        assert!(one_picture(&viewport(&s, a), &viewport(&s, c)));
    }
}

/// A viewport with no usable view is not picked at the prompt, so Enter still finishes with the rest.
#[test]
fn a_viewport_without_a_usable_view_is_not_picked_at_the_prompt() {
    let (mut s, [a, b, c]) = session();
    change(&mut s, a, |v| v.view_height = 1e-13);
    let was = viewport(&s, a);
    s.start("vpsync").unwrap();
    click(&mut s, 100.0);
    click(&mut s, 30.0);
    click(&mut s, 200.0);
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none());
    assert_eq!(viewport(&s, a), was);
    assert!(one_picture(&viewport(&s, b), &viewport(&s, c)));
}

#[test]
fn the_prompts_take_the_master_first_and_one_undo_takes_all_back() {
    let (mut s, all) = session();
    let was = all.map(|h| viewport(&s, h));
    s.start("vpsync").unwrap();
    assert!(s.input(Input::Point(Vec2::new(75.0, 40.0))).is_err() || s.running.is_some(), "a click between them is asked again");
    click(&mut s, 100.0);
    click(&mut s, 30.0);
    click(&mut s, 200.0);
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none());
    let now = all.map(|h| viewport(&s, h));
    assert_eq!(now[1], was[1], "the first one picked is the master");
    assert!(one_picture(&now[1], &now[0]) && one_picture(&now[1], &now[2]));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(all.map(|h| viewport(&s, h)), was);

    // Enter with none picked, and Esc, change nothing.
    let revision = s.state().unwrap().revision;
    s.start("vpsync").unwrap();
    click(&mut s, 100.0);
    s.input(Input::Enter).unwrap();
    s.start("vpsync").unwrap();
    click(&mut s, 100.0);
    click(&mut s, 30.0);
    s.cancel();
    assert_eq!((all.map(|h| viewport(&s, h)), s.state().unwrap().revision), (was, revision));
}

#[test]
fn viewports_selected_first_only_need_a_master_and_all_takes_every_other() {
    let (mut s, [a, b, c]) = session();
    s.state_mut().unwrap().selection = [b].into_iter().collect();
    s.start("vpsync").unwrap();
    click(&mut s, 30.0);
    assert!(s.running.is_none());
    assert!(one_picture(&viewport(&s, a), &viewport(&s, b)) && !one_picture(&viewport(&s, a), &viewport(&s, c)));

    // Started inside a viewport, the command works on the sheet and goes back in.
    s.execute("mspace", &json!({ "handle": b.hex() })).unwrap();
    s.start("vpsync").unwrap();
    assert_ne!(s.space(), Space::Model);
    click(&mut s, 200.0);
    s.cmdline("all").unwrap();
    assert!(s.running.is_none());
    assert!([a, b].iter().all(|h| one_picture(&viewport(&s, c), &viewport(&s, *h))));
    assert_eq!(s.state().unwrap().active_viewport().map(|(h, _)| h), Some(b));
}

#[test]
fn what_it_cannot_work_on_is_refused_and_nothing_changes() {
    let (mut s, all) = session();
    let line = s.execute("line", &json!({ "points": [[0, 0], [5, 5]] })).unwrap()["handles"][0].clone();
    // A master so far out that no other viewport can take its scale.
    change(&mut s, all[2], |v| v.view_height = 1e308);
    let was = all.map(|h| viewport(&s, h));
    let revision = s.state().unwrap().revision;
    let [a, b, far] = all.map(|h| h.hex());
    for p in [
        json!({}),
        json!({ "handles": [a, b] }),
        json!({ "master": line, "handles": [a] }),
        json!({ "master": a }),
        json!({ "master": a, "handles": [a] }),
        json!({ "master": a, "handles": [line] }),
        json!({ "master": a, "handles": [b], "layout": "Layout2" }),
    ] {
        assert!(s.execute("vpsync", &p).is_err(), "{p}");
    }
    assert_eq!((all.map(|h| viewport(&s, h)), s.state().unwrap().revision), (was, revision));
    // Whatever it says to a view like this, what is left has to be usable.
    let _ = s.execute("vpsync", &json!({ "master": far, "handles": [a, b] }));
    assert!(all.iter().all(|h| viewport(&s, *h).view_height.is_finite() && viewport(&s, *h).view_center.is_finite()));
}
