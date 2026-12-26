//! PLAN: the view turns so that the chosen UCS's X axis lies along the screen's X. The current
//! UCS, a saved one or World; on the Model tab or in an active layout viewport; the UCS itself
//! stays as it is.

use cadcraft_doc::{EntityKind, Handle, Ucs, Viewport};
use cadcraft_engine::geom::Vec3;
use cadcraft_engine::{Session, View};
use serde_json::{Value, json};

const OPTION: &str = "Enter an option [Current/Ucs/World] <Current>:";
const NAME: &str = "Enter name of UCS or [?]:";

fn session() -> Session {
    let mut s = Session::new();
    s.viewport_px = (1200.0, 800.0);
    s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
    s.execute("view.set", &json!({ "center": [10, 10], "height": 20 })).unwrap();
    s
}

/// Turn the current UCS `deg` degrees about Z.
fn turn_ucs(s: &mut Session, deg: f64) {
    s.execute("ucs", &json!({ "option": "z", "angle": deg })).unwrap();
}

fn view(s: &Session) -> View {
    s.state().unwrap().view()
}

fn prompt(s: &Session) -> String {
    s.current_prompt().map(|p| p.display()).unwrap_or_default()
}

/// Whether a view twisted by `twist` shows a UCS turned `deg` degrees with its X axis level.
fn level(twist: f64, deg: f64) -> bool {
    let off = (twist + deg.to_radians()).rem_euclid(std::f64::consts::TAU);
    off < 1e-9 || std::f64::consts::TAU - off < 1e-9
}

fn ucs_json(s: &mut Session) -> Value {
    s.execute("ucs", &json!({ "option": "named", "action": "list" })).unwrap()["ucs"].clone()
}

#[test]
fn plan_of_the_current_ucs_a_saved_one_and_world() {
    let mut s = session();
    turn_ucs(&mut s, 30.0);
    s.execute("ucs", &json!({ "option": "named", "action": "save", "name": "Wall" })).unwrap();
    let before = view(&s);
    let ucs = ucs_json(&mut s);
    let undo = s.state().unwrap().undo.len();

    // The current UCS is the default: its X axis lies level, the centre and height stay.
    s.execute("plan", &json!({})).unwrap();
    let v = view(&s);
    assert!(level(v.twist, 30.0), "twist {}", v.twist.to_degrees());
    assert!(v.center.dist(before.center) < 1e-9 && (v.height - before.height).abs() < 1e-9);
    // The UCS does not change, and a Model tab view change is no undo step.
    assert_eq!(ucs_json(&mut s), ucs);
    assert_eq!(s.state().unwrap().undo.len(), undo);
    // It is in the view history, as a DVIEW twist is.
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    assert!(level(view(&s).twist, 0.0));

    // A saved UCS, whatever the current one is.
    s.execute("ucs", &json!({ "option": "world" })).unwrap();
    s.execute("plan", &json!({ "option": "ucs", "name": "wall" })).unwrap();
    assert!(level(view(&s).twist, 30.0));
    assert_eq!(ucs_json(&mut s)["world"], json!(true));

    // World, whatever the current UCS is.
    turn_ucs(&mut s, 75.0);
    s.execute("plan", &json!({ "option": "world" })).unwrap();
    assert!(level(view(&s).twist, 0.0));
    s.execute("plan.current", &json!({})).unwrap();
    assert!(level(view(&s).twist, 75.0));
    s.execute("plan.world", &json!({})).unwrap();
    assert!(level(view(&s).twist, 0.0));
    s.execute("plan.named", &json!({ "name": "Wall" })).unwrap();
    assert!(level(view(&s).twist, 30.0));

    // Refusals leave the view alone.
    let v = view(&s);
    assert!(s.execute("plan", &json!({ "option": "ucs", "name": "nowhere" })).is_err());
    assert!(s.execute("plan", &json!({ "option": "ucs" })).is_err());
    assert!(s.execute("plan", &json!({ "option": "sideways" })).is_err());
    assert_eq!(view(&s), v);
}

#[test]
fn a_tilted_or_turned_over_ucs_has_no_plan_view_yet() {
    let mut s = session();
    let tilted = Ucs { name: "Side".into(), origin: Vec3::ZERO, x_axis: Vec3::new(1.0, 0.0, 0.0), y_axis: Vec3::new(0.0, 0.0, 1.0) };
    s.doc_mut().unwrap().ucss.push(tilted);
    let v = view(&s);
    let e = s.execute("plan", &json!({ "option": "ucs", "name": "Side" })).unwrap_err().to_string();
    assert!(e.contains("tilted"), "{e}");
    let down = Ucs { name: "Down".into(), origin: Vec3::ZERO, x_axis: Vec3::new(1.0, 0.0, 0.0), y_axis: Vec3::new(0.0, -1.0, 0.0) };
    s.doc_mut().unwrap().ucss.push(down);
    let e = s.execute("plan", &json!({ "option": "ucs", "name": "Down" })).unwrap_err().to_string();
    assert!(e.contains("turned over"), "{e}");
    s.doc_mut().unwrap().header.set("UCSXDIR", cadcraft_doc::HVal::Point(Vec3::new(1.0, 0.0, 0.0)));
    s.doc_mut().unwrap().header.set("UCSYDIR", cadcraft_doc::HVal::Point(Vec3::new(0.0, 0.0, 1.0)));
    s.doc_mut().unwrap().header.set("UCSORG", cadcraft_doc::HVal::Point(Vec3::ZERO));
    let e = s.execute("plan", &json!({})).unwrap_err().to_string();
    assert!(e.contains("tilted"), "{e}");
    assert_eq!(view(&s), v);
}

#[test]
fn every_prompt_step() {
    let mut s = session();
    turn_ucs(&mut s, 30.0);
    s.execute("ucs", &json!({ "option": "named", "action": "save", "name": "Wall" })).unwrap();

    s.cmdline("plan").unwrap();
    assert_eq!(prompt(&s), OPTION);
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    assert!(level(view(&s).twist, 30.0));

    s.cmdline("plan").unwrap();
    s.cmdline("w").unwrap();
    assert!(s.current_prompt().is_none());
    assert!(level(view(&s).twist, 0.0));

    s.cmdline("plan").unwrap();
    s.cmdline("u").unwrap();
    assert_eq!(prompt(&s), NAME);
    s.cmdline("?").unwrap();
    assert_eq!(prompt(&s), NAME);
    assert!(s.log.iter().any(|l| l.contains("Saved coordinate systems") && l.contains("Wall")), "{:?}", s.log);
    s.cmdline("Wall").unwrap();
    assert!(s.current_prompt().is_none());
    assert!(level(view(&s).twist, 30.0));

    // Named UCS from the menu asks for the name at once. An unknown one is refused and asked
    // again, Escape and Enter leave the view as it is.
    s.execute("plan", &json!({ "option": "world" })).unwrap();
    s.start("plan.named").unwrap();
    assert_eq!(prompt(&s), NAME);
    let _ = s.cmdline("nowhere");
    assert_eq!(prompt(&s), NAME);
    s.cancel();
    s.cmdline("plan").unwrap();
    let _ = s.cmdline("sideways");
    assert_eq!(prompt(&s), OPTION);
    s.cmdline("u").unwrap();
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    assert!(level(view(&s).twist, 0.0));
    s.start("plan.named").unwrap();
    s.cmdline("Wall").unwrap();
    assert!(level(view(&s).twist, 30.0));
}

/// A session on Layout1 with one viewport, and that viewport.
fn layout_session() -> (Session, Handle) {
    let mut s = session();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let h = Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
    (s, h)
}

fn vp(s: &Session, h: Handle) -> Viewport {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Viewport(v) => v.clone(),
        _ => panic!("not a viewport"),
    }
}

#[test]
fn in_an_active_viewport_it_turns_that_viewport_only() {
    let (mut s, h) = layout_session();
    // The sheet itself has no plan view.
    assert!(s.execute("plan", &json!({})).is_err());
    assert!(s.cmdline("plan").is_err());
    assert!(s.current_prompt().is_none());

    s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    turn_ucs(&mut s, 30.0);
    let undo = s.state().unwrap().undo.len();
    let sheet = s.state().unwrap().paper_view();
    s.cmdline("plan").unwrap();
    s.cmdline("").unwrap();
    assert!(level(vp(&s, h).twist, 30.0), "viewport twist {}", vp(&s, h).twist.to_degrees());
    assert_eq!(s.state().unwrap().paper_view(), sheet);
    // One undo step, which turns the viewport back and keeps the UCS.
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    assert_eq!(s.state().unwrap().undo.last().unwrap().label, "Plan");
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(vp(&s, h).twist, 0.0);
    assert_eq!(ucs_json(&mut s)["world"], json!(false));

    // A locked viewport keeps its view.
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Viewport(v) = &mut e.kind {
                v.locked = true;
            }
        })
        .unwrap();
    let undo = s.state().unwrap().undo.len();
    let e = s.execute("plan", &json!({})).unwrap_err().to_string();
    assert!(e.contains("locked"), "{e}");
    assert_eq!(vp(&s, h).twist, 0.0);
    assert_eq!(s.state().unwrap().undo.len(), undo);

    // The Model tab's view was never turned.
    s.execute("pspace", &json!({})).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    assert!(level(view(&s).twist, 0.0));
}

#[test]
fn in_a_routine_u_takes_back_one_view_turn_at_a_time() {
    // PLAN run at once, PLAN answering its prompt, and DVIEW's twist.
    for turn in [r#"(command "PLAN.CURRENT")"#, r#"(command "PLAN" "C")"#, r#"(command "DVIEW" "" "TW" "-30" "")"#] {
        for us in [1, 2] {
            let (mut s, h) = layout_session();
            s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
            turn_ucs(&mut s, 30.0);
            let lines = s.doc().unwrap().model.len();
            let undo = r#"(command "U")"#.repeat(us);
            s.cmdline(&format!(r#"(progn (command "LINE" "0,0" "5,5" "") {turn} {undo})"#)).unwrap();
            assert_eq!(vp(&s, h).twist, 0.0, "{turn}, {us} U");
            // The first U takes back the turned view only, the second the line.
            assert_eq!(s.doc().unwrap().model.len() > lines, us == 1, "{turn}, {us} U");
        }
        // On the Model tab the turn is a view change, no step of its own: U takes back the line.
        let mut s = session();
        turn_ucs(&mut s, 30.0);
        let lines = s.doc().unwrap().model.len();
        s.cmdline(&format!(r#"(progn (command "LINE" "0,0" "5,5" "") {turn} (command "U"))"#)).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), lines, "{turn}, Model tab");
        assert!(level(view(&s).twist, 30.0), "{turn}, Model tab: the view stays turned");
    }
}
