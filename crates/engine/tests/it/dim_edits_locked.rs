//! The commands that edit dimensions leave one on a locked layer as it is and say how many they
//! left, as DIMOVERRIDE and `properties.set` do.
use cadcraft_engine::doc::{Dimension, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn dim(s: &Session, h: &str) -> Dimension {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Dimension(d) => d.clone(),
        other => panic!("not a dimension: {other:?}"),
    }
}

/// Three linear dimensions one above the other, each over the line it measures, and one upright
/// line that crosses all three dimension lines.
fn drawing() -> (Session, [String; 3]) {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[3, -10], [3, 60]] })).unwrap();
    let dims = [0, 20, 40].map(|y| {
        s.execute("line", &json!({ "points": [[0, y], [10, y]] })).unwrap();
        s.execute("dimlinear", &json!({ "p1": [0, y], "p2": [10, y], "at": [5, y + 3] })).unwrap();
        s.doc().unwrap().model.last().unwrap().handle.hex()
    });
    (s, dims)
}

fn with_handles(p: &Value, hs: &[&String]) -> Value {
    let mut p = p.clone();
    p["handles"] = json!(hs);
    p
}

fn lock(s: &mut Session, h: &String) {
    s.execute("properties.set", &json!({ "handles": [h], "layer": "HELD" })).unwrap();
    s.execute("layer.set", &json!({ "name": "HELD", "locked": true })).unwrap();
}

/// How many dimensions a command's answer says it changed, under the name that command gives
/// the count.
fn count(r: &Value) -> u64 {
    let names = ["changed", "updated", "spaced", "associated", "disassociated"];
    names.iter().find_map(|k| r[*k].as_u64()).unwrap_or_else(|| panic!("no count in {r}"))
}

fn steps(s: &Session) -> (usize, usize) {
    (s.state().unwrap().undo.len(), s.state().unwrap().redo.len())
}

/// Each command that edits the dimensions given to it: what is run on the dimensions first, so
/// that the command has something to change, then the command.
fn commands() -> Vec<(&'static str, Vec<(&'static str, Value)>, Value)> {
    let turned = ("dimtedit", json!({ "mode": "angle", "angle": 30 }));
    let new_style = ("-dimstyle", json!({ "option": "save", "name": "NEW" }));
    vec![
        ("dimedit", vec![], json!({ "mode": "new", "text": "about <>" })),
        ("dimedit", vec![], json!({ "mode": "rotate", "angle": 45 })),
        ("dimedit", vec![], json!({ "mode": "oblique", "angle": 60 })),
        ("dimedit", vec![turned.clone()], json!({ "mode": "home" })),
        ("dimedit.oblique", vec![], json!({ "angle": 60 })),
        ("dimtedit", vec![], json!({ "at": [2, 100] })),
        ("dimtedit", vec![], json!({ "mode": "angle", "angle": 45 })),
        ("dimtedit.home", vec![turned.clone()], json!({})),
        ("dimtedit.angle", vec![], json!({ "angle": 45 })),
        ("dimtedit.left", vec![], json!({})),
        ("dimtedit.center", vec![("dimtedit.left", json!({}))], json!({})),
        ("dimtedit.right", vec![], json!({})),
        ("dimspace", vec![], json!({ "spacing": 7 })),
        ("dimdisassociate", vec![], json!({})),
        ("dimreassociate", vec![("dimdisassociate", json!({}))], json!({})),
        ("dimbreak", vec![], json!({ "mode": "auto" })),
        ("dimbreak", vec![("dimbreak", json!({ "mode": "auto" }))], json!({ "mode": "remove" })),
        ("diminspect", vec![], json!({ "label": "A" })),
        ("diminspect", vec![("diminspect", json!({}))], json!({ "remove": true })),
        ("dimstyle.update", vec![new_style.clone()], json!({})),
        ("-dimstyle", vec![new_style], json!({ "option": "apply" })),
    ]
}

#[test]
fn dimension_edits_leave_a_dimension_on_a_locked_layer_as_it_is() {
    for (id, first, params) in commands() {
        let what = format!("{id} {params}");
        let (mut s, [base, free, held]) = drawing();
        for (id, p) in &first {
            s.execute(id, &with_handles(p, &[&free, &held])).unwrap();
        }
        lock(&mut s, &held);
        let before = [dim(&s, &free), dim(&s, &held)];
        // DIMSPACE spaces the others from a base dimension, which it does not change.
        let mut p = params.clone();
        p["base"] = json!(base);

        let r = s.execute(id, &with_handles(&p, &[&free, &held])).unwrap();
        assert_eq!((count(&r), &r["locked"]), (1, &json!(1)), "{what}: {r}");
        assert!(r["message"].as_str().is_some_and(|m| m.contains("locked layer")), "{what}: {r}");
        assert_ne!(dim(&s, &free), before[0], "{what}: the free dimension");
        assert_eq!(dim(&s, &held), before[1], "{what}: the dimension on the locked layer");
        // The step it made holds the free dimension alone.
        let after = dim(&s, &free);
        s.undo().unwrap();
        assert_eq!([dim(&s, &free), dim(&s, &held)], before, "{what}: undone");
        s.redo().unwrap();
        assert_eq!([dim(&s, &free), dim(&s, &held)], [after, before[1].clone()], "{what}: redone");

        // With nothing it may change, it changes nothing and makes no undo step: one would drop
        // what can be redone.
        s.execute("circle", &json!({ "center": [50, 50], "radius": 1 })).unwrap();
        s.undo().unwrap();
        let history = steps(&s);
        assert!(history.1 > 0, "the undone circle can be redone");
        let r = s.execute(id, &with_handles(&p, &[&held])).unwrap();
        assert_eq!((count(&r), &r["locked"]), (0, &json!(1)), "{what}: {r}");
        assert_eq!(dim(&s, &held), before[1], "{what}");
        assert_eq!(steps(&s), history, "{what}: undo and redo steps after changing nothing");

        // Unlocked, it takes the change.
        s.execute("layer.set", &json!({ "name": "HELD", "locked": false })).unwrap();
        let r = s.execute(id, &with_handles(&p, &[&held])).unwrap();
        assert_eq!((count(&r), &r["locked"]), (1, &json!(0)), "{what}: {r}");
        assert!(r.get("message").is_none_or(|m| !m.as_str().unwrap_or("").contains("locked layer")), "{what}: {r}");
        assert_ne!(dim(&s, &held), before[1], "{what}");
    }
}

/// The commands that take one dimension refuse one on a locked layer, as the other commands for
/// one object do, and change nothing: no style is made either.
#[test]
fn edits_of_one_dimension_refuse_one_on_a_locked_layer() {
    for (id, params) in [
        ("dimjogline", json!({})),
        ("dimbreak", json!({ "mode": "manual", "first": [4, 43], "second": [6, 43] })),
        ("dimstyle.saveas", json!({ "name": "FROM-DIM" })),
    ] {
        let what = format!("{id} {params}");
        let (mut s, [_, _, held]) = drawing();
        lock(&mut s, &held);
        let before = dim(&s, &held);
        let (styles, history) = (s.doc().unwrap().dim_styles.len(), steps(&s));
        let p = with_handles(&params, &[&held]);

        let e = s.execute(id, &p).unwrap_err().to_string();
        assert!(e.contains("locked layer"), "{what}: {e}");
        assert_eq!(dim(&s, &held), before, "{what}");
        assert_eq!(s.doc().unwrap().dim_styles.len(), styles, "{what}: dimension styles");
        assert_eq!(steps(&s), history, "{what}: undo and redo steps");

        s.execute("layer.set", &json!({ "name": "HELD", "locked": false })).unwrap();
        let r = s.execute(id, &p).unwrap();
        assert_ne!(dim(&s, &held), before, "{what}");
        // A break by two points answers in the shape of the other DIMBREAK modes.
        assert!(id != "dimbreak" || (count(&r), &r["locked"]) == (1, &json!(0)), "{what}: {r}");
    }
}

/// While a reference is edited in place, a dimension outside its working set is refused for that
/// reason: the layer is not locked, so "locked layer" would send the user the wrong way.
#[test]
fn edits_of_one_dimension_outside_the_working_set_say_so() {
    for (id, params) in [
        ("dimjogline", json!({})),
        ("dimbreak", json!({ "mode": "manual", "first": [4, 43], "second": [6, 43] })),
        ("dimstyle.saveas", json!({ "name": "FROM-DIM" })),
    ] {
        let what = format!("{id} {params}");
        let (mut s, [_, _, outside]) = drawing();
        s.execute("line", &json!({ "points": [[200, 0], [210, 0]] })).unwrap();
        let line = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("block", &json!({ "name": "B", "base": [200, 0], "handles": [line], "keep": "delete" })).unwrap();
        s.execute("insert", &json!({ "name": "B", "at": [300, 0] })).unwrap();
        let reference = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("refedit", &json!({ "handle": reference })).unwrap();
        let before = dim(&s, &outside);
        let styles = s.doc().unwrap().dim_styles.len();

        let e = s.execute(id, &with_handles(&params, &[&outside])).unwrap_err().to_string();
        assert!(e.contains("working set") && !e.contains("locked layer"), "{what}: {e}");
        assert_eq!(dim(&s, &outside), before, "{what}");
        assert_eq!(s.doc().unwrap().dim_styles.len(), styles, "{what}: dimension styles");
    }
}

/// DIMJOGLINE, a DIMBREAK by two points and DIMTEDIT at the prompts refuse such a dimension before
/// they ask for points, and another dimension can be selected in the same command. Kept, every
/// point given after it was refused, or (DIMTEDIT) changed nothing.
#[test]
fn the_prompts_for_one_dimension_ask_for_another_after_a_refusal() {
    let pick = |s: &mut Session, h: &String| s.input(Input::Pick(vec![Handle::parse_hex(h).unwrap()])).unwrap();
    let said = |s: &Session, from: usize| s.log[from..].iter().any(|l| l.contains("locked layer"));
    for id in ["dimjogline", "dimbreak", "dimtedit"] {
        let (mut s, [_, free, held]) = drawing();
        lock(&mut s, &held);
        let before = [dim(&s, &free), dim(&s, &held)];
        s.start(id).unwrap();
        let from = s.log.len();
        pick(&mut s, &held);
        if id == "dimbreak" {
            s.input(Input::Keyword("Manual".into())).unwrap();
        }
        assert!(said(&s, from), "{id}: {:?}", s.log);
        pick(&mut s, &free);
        if id == "dimbreak" {
            s.input(Input::Keyword("Manual".into())).unwrap();
        }
        s.input(Input::Point(Vec2::new(4.0, 23.0))).unwrap();
        if id == "dimbreak" {
            s.input(Input::Point(Vec2::new(6.0, 23.0))).unwrap();
        }
        assert!(s.running.is_none(), "{id}: {}", s.prompt_text());
        assert_ne!(dim(&s, &free), before[0], "{id}");
        assert_eq!(dim(&s, &held), before[1], "{id}");
    }
}

/// Save as New Style at the prompts refuses such a dimension when it is given. Refused only at
/// the name, every name typed after it was refused too and the command had to be cancelled.
#[test]
fn save_as_new_style_refuses_a_locked_dimension_before_it_asks_for_a_name() {
    let (mut s, [_, free, held]) = drawing();
    lock(&mut s, &held);
    let before = dim(&s, &held);

    // Selected beforehand: the command says why and asks for another dimension.
    s.set_selection(vec![Handle::parse_hex(&held).unwrap()]);
    s.start("dimstyle.saveas").unwrap();
    assert!(s.log.iter().any(|l| l.contains("locked layer")), "{:?}", s.log);
    // Picked: it is refused again, and another dimension can be picked in the same command.
    let said = s.log.len();
    s.input(Input::Point(Vec2::new(2.0, 43.0))).unwrap();
    assert!(s.log[said..].iter().any(|l| l.contains("locked layer")), "{:?}", s.log);
    s.input(Input::Point(Vec2::new(2.0, 23.0))).unwrap();
    s.input(Input::Text("PICKED".into())).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(dim(&s, &free).style, "PICKED");
    assert_eq!(dim(&s, &held), before);
}

/// At the prompts the count alone would hide it, so the command line says what was left.
#[test]
fn the_command_line_says_that_a_dimension_was_on_a_locked_layer() {
    let (mut s, [_, free, held]) = drawing();
    lock(&mut s, &held);
    let before = [dim(&s, &free), dim(&s, &held)];
    s.script("dimedit r 15\n").unwrap();
    s.input(Input::Pick([&free, &held].map(|h| Handle::parse_hex(h).unwrap()).to_vec())).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.log.iter().any(|l| l.contains("locked layer")), "{:?}", s.log);
    assert_ne!(dim(&s, &free), before[0]);
    assert_eq!(dim(&s, &held), before[1]);
}

/// DIMTEDIT started with such a dimension selected says why it does not take it and asks for one.
#[test]
fn dimtedit_refuses_a_selected_dimension_on_a_locked_layer() {
    let (mut s, [_, free, held]) = drawing();
    lock(&mut s, &held);
    let before = [dim(&s, &free), dim(&s, &held)];
    s.set_selection(vec![Handle::parse_hex(&held).unwrap()]);
    s.start("dimtedit").unwrap();
    assert!(s.log.iter().any(|l| l.contains("locked layer")), "{:?}", s.log);
    s.input(Input::Pick(vec![Handle::parse_hex(&free).unwrap()])).unwrap();
    s.input(Input::Point(Vec2::new(4.0, 30.0))).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_ne!(dim(&s, &free), before[0]);
    assert_eq!(dim(&s, &held), before[1]);
}

/// Dimensions over one line with their dimension lines at these heights, the base first.
fn stack(heights: &[f64]) -> (Session, Vec<String>) {
    let mut s = Session::new();
    let dims = heights.iter().map(|y| {
        s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, y] })).unwrap();
        s.doc().unwrap().model.last().unwrap().handle.hex()
    });
    let dims = dims.collect();
    (s, dims)
}

/// DIMSPACE keeps a dimension on a locked layer in the stack, where it is: the ones beyond it, and
/// the ones whose place would reach it, go one spacing beyond it. Left out of the stack, its place
/// was given to the next dimension, which then lay on it.
#[test]
fn dimspace_puts_no_dimension_on_one_it_may_not_move() {
    let (base_at, spacing) = (10.0, 10.0);
    let height = |s: &Session, h: &String| dim(s, h).defpt.y;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // The locked dimension line and the free one: the locked one at the first place and off it,
    // the free one beyond it and nearer the base.
    for (held_at, free_at) in [(20.0, 30.0), (30.0, 40.0), (23.0, 40.0), (20.0, 15.0), (17.0, 15.0)] {
        let what = format!("locked at {held_at}, free at {free_at}");
        let (mut s, hs) = stack(&[base_at, held_at, free_at]);
        let [base, held, free] = &hs[..] else { panic!("three dimensions") };
        lock(&mut s, held);
        let before = dim(&s, held);
        let r = s.execute("dimspace", &json!({ "base": base, "handles": [held, free], "spacing": spacing })).unwrap();
        assert_eq!((count(&r), &r["locked"]), (1, &json!(1)), "{what}: {r}");
        assert_eq!(dim(&s, held), before, "{what}");
        let beyond = height(&s, free) - height(&s, held);
        assert!(near(beyond, spacing), "{what}: the free one is {beyond} beyond the locked one");
    }

    // One free dimension on each side of the locked one: an even stack, the locked one in it.
    let (mut s, hs) = stack(&[base_at, 15.0, 30.0, 50.0]);
    let [base, first, held, last] = &hs[..] else { panic!("four dimensions") };
    lock(&mut s, held);
    s.execute("dimspace", &json!({ "base": base, "handles": [first, held, last], "spacing": spacing })).unwrap();
    let lines = [base, first, held, last].map(|h| height(&s, h));
    assert!(lines.windows(2).all(|w| near(w[1] - w[0], spacing)), "{lines:?}");

    // Two locked dimensions among three free ones: each free one is one spacing beyond the line
    // before it, which is the base, a free one or a locked one.
    let (mut s, hs) = stack(&[base_at, 15.0, 30.0, 32.0, 60.0, 100.0]);
    let [base, free1, held1, free2, held2, free3] = &hs[..] else { panic!("six dimensions") };
    lock(&mut s, held1);
    lock(&mut s, held2);
    s.execute("dimspace", &json!({ "base": base, "handles": hs[1..], "spacing": spacing })).unwrap();
    for (free, before) in [(free1, base), (free2, held1), (free3, held2)] {
        let beyond = height(&s, free) - height(&s, before);
        assert!(near(beyond, spacing), "two locked: {beyond} beyond the line before it");
    }

    // A locked dimension further out than the place is not in the way, and with a spacing of 0
    // the free one goes on the base line whatever is locked.
    for (spacing, held_at) in [(spacing, 50.0), (0.0, 20.0)] {
        let (mut s, hs) = stack(&[base_at, held_at, 40.0]);
        let [base, held, free] = &hs[..] else { panic!("three dimensions") };
        lock(&mut s, held);
        s.execute("dimspace", &json!({ "base": base, "handles": [held, free], "spacing": spacing })).unwrap();
        assert!(near(height(&s, free) - height(&s, base), spacing), "spacing {spacing}: {}", height(&s, free));
    }
}

/// The same for angular dimensions with one vertex, whose arcs are spaced by radius.
#[test]
fn dimspace_puts_no_angular_dimension_on_one_it_may_not_move() {
    let radius = |s: &Session, h: &String| dim(s, h).defpt.xy().len();
    for (held_at, free_at) in [(20.0, 30.0), (30.0, 40.0), (20.0, 15.0)] {
        let what = format!("locked at {held_at}, free at {free_at}");
        let mut s = Session::new();
        let [base, held, free] = [10.0, held_at, free_at].map(|r: f64| {
            let at = r * std::f64::consts::FRAC_1_SQRT_2;
            s.execute("dimangular", &json!({ "vertex": [0, 0], "p1": [50, 0], "p2": [0, 50], "at": [at, at] })).unwrap();
            s.doc().unwrap().model.last().unwrap().handle.hex()
        });
        lock(&mut s, &held);
        let before = dim(&s, &held);
        let r = s.execute("dimspace", &json!({ "base": base, "handles": [held, free], "spacing": 10 })).unwrap();
        assert_eq!((count(&r), &r["locked"]), (1, &json!(1)), "{what}: {r}");
        assert_eq!(dim(&s, &held), before, "{what}");
        let beyond = radius(&s, &free) - radius(&s, &held);
        assert!((beyond - 10.0).abs() < 1e-9, "{what}: the free arc is {beyond} beyond the locked one");
    }
}

/// DIMSPACE puts no dimension close in front of one on a locked layer either. Where its place
/// would be less than half a spacing before the locked one, it goes one spacing beyond the locked
/// one; a locked one further out leaves the place free. It was put there whenever the locked one
/// was beyond the place, however little.
#[test]
fn dimspace_puts_no_dimension_close_in_front_of_one_it_may_not_move() {
    type At = fn(&Session, &String) -> f64;
    let height: At = |s, h| dim(s, h).defpt.y;
    let radius: At = |s, h| dim(s, h).defpt.xy().len();
    let arcs = |radii: &[f64]| {
        let mut s = Session::new();
        let dims = radii.iter().map(|r| {
            let at = r * std::f64::consts::FRAC_1_SQRT_2;
            s.execute("dimangular", &json!({ "vertex": [0, 0], "p1": [50, 0], "p2": [0, 50], "at": [at, at] })).unwrap();
            s.doc().unwrap().model.last().unwrap().handle.hex()
        });
        let dims: Vec<String> = dims.collect();
        (s, dims)
    };
    let (base_at, spacing) = (10.0, 10.0);
    // How far the locked one is beyond the place the free one would get, and whether that is close.
    for (ahead, close) in [(0.5, true), (3.0, true), (7.0, false), (9.9, false)] {
        let lines = [base_at, base_at + spacing + ahead, base_at + 5.0];
        for (kind, (mut s, hs), at) in [("linear", stack(&lines), height), ("angular", arcs(&lines), radius)] {
            let what = format!("{kind}, locked {ahead} beyond the place");
            let [base, held, free] = &hs[..] else { panic!("three dimensions") };
            lock(&mut s, held);
            let before = dim(&s, held);
            s.execute("dimspace", &json!({ "base": base, "handles": [held, free], "spacing": spacing })).unwrap();
            assert_eq!(dim(&s, held), before, "{what}");
            let (spaced_from, name) = if close { (held, "locked one") } else { (base, "base") };
            let beyond = at(&s, free) - at(&s, spaced_from);
            assert!((beyond - spacing).abs() < 1e-9, "{what}: the free one is {beyond} beyond the {name}");
        }
    }

    // Exactly half a spacing beyond the place leaves it free, also with coordinates that are not
    // exact in binary: 1.15 - 1 is a little under 0.15.
    let (mut s, hs) = stack(&[1.0, 1.15, 1.05]);
    let [base, held, free] = &hs[..] else { panic!("three dimensions") };
    lock(&mut s, held);
    s.execute("dimspace", &json!({ "base": base, "handles": [held, free], "spacing": 0.1 })).unwrap();
    let beyond = height(&s, free) - height(&s, base);
    assert!((beyond - 0.1).abs() < 1e-9, "locked half a spacing beyond the place: the free one is {beyond} beyond the base");

    // A spacing so small that the tolerance is more than half of it: the locked one lies on the
    // place, and the free one still goes one spacing beyond it, not on it.
    let spacing = 1.5e-9;
    let (mut s, hs) = stack(&[1.0, 1.0 + spacing, 1.0 + spacing / 3.0]);
    let [base, held, free] = &hs[..] else { panic!("three dimensions") };
    lock(&mut s, held);
    s.execute("dimspace", &json!({ "base": base, "handles": [held, free], "spacing": spacing })).unwrap();
    let beyond = height(&s, free) - height(&s, held);
    assert!((beyond - spacing).abs() < spacing / 100.0, "a spacing of {spacing}: the free one is {beyond} beyond the locked one");
}
