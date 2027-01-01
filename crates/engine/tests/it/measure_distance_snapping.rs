//! DIST snaps to the model geometry displayed in paper-space viewports (#516).

use cadcraft_engine::doc::{Block, Circle, Common, Drawing, Ellipse, Entity, EntityKind, Handle, Insert, Line, Space, Viewport};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::pointmod::snap_candidates;
use cadcraft_engine::snap::{SnapCurve, SnapHit, mode, osnap, osnap_all};
use cadcraft_engine::{Input, Session};
use serde_json::json;

fn drawing() -> (Drawing, Space) {
    let mut d = Drawing::new_imperial();
    let paper = Space::Paper("Layout1".into());
    for (a, b) in [(Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0)), (Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0))] {
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: a.to3(0.0), b: b.to3(0.0) })).unwrap();
    }
    d.add(
        &paper,
        Common::default(),
        EntityKind::Viewport(Viewport {
            center: Vec3::new(100.0, 50.0, 0.0),
            width: 20.0,
            height: 20.0,
            view_center: Vec2::new(10.0, 0.0),
            view_height: 40.0,
            id: 2,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            from_below: false,
            extra: Vec::new(),
            twist: 0.0,
        }),
    )
    .unwrap();
    (d, paper)
}

fn viewport(d: &Drawing, paper: &Space) -> Handle {
    d.space(paper).unwrap().iter().find(|e| matches!(e.kind, EntityKind::Viewport(_))).unwrap().handle
}

fn edit_viewport(d: &mut Drawing, paper: &Space, edit: impl FnOnce(&mut Viewport)) {
    d.modify_entity(viewport(d, paper), |e| match &mut e.kind {
        EntityKind::Viewport(vp) => edit(vp),
        _ => panic!("viewport fixture"),
    })
    .unwrap();
}

fn session(d: Drawing) -> Session {
    let mut s = Session::empty();
    s.open_drawing(d, "Drawing", None);
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    s.execute("view.set", &json!({"center":[100,50],"height":30})).unwrap();
    s.settings.osmode = mode::END | mode::INT;
    s
}

fn pick(s: &Session, at: Vec2, modes: u32) -> SnapHit {
    osnap(s.doc().unwrap(), &s.space(), at + Vec2::new(0.05, 0.04), 0.5, modes, None, false).expect("model snap through viewport")
}

#[test]
fn paper_space_snaps_to_visible_model_endpoints_and_intersections() {
    let (d, paper) = drawing();
    for (cursor, at, modes, expected) in [
        (Vec2::new(95.1, 50.1), Vec2::new(95.0, 50.0), mode::END | mode::INT, mode::END),
        (Vec2::new(100.1, 50.1), Vec2::new(100.0, 50.0), mode::INT, mode::INT),
    ] {
        let hit = osnap(&d, &paper, cursor, 0.5, modes, None, false).expect("visible model geometry must snap from PAPER");
        assert_eq!(hit.mode, expected);
        assert!(hit.point.near(at, 1e-9));
        let source = hit.viewport.unwrap();
        assert_eq!(source.scale, 0.5);
        assert!(source.point.near(Vec2::new((at.x - 100.0) * 2.0 + 10.0, (at.y - 50.0) * 2.0), 1e-9));
    }
}

#[test]
fn model_space_running_snaps_and_disabled_snaps_keep_their_behavior() {
    let (d, paper) = drawing();
    let hit = osnap(&d, &Space::Model, Vec2::new(0.1, 0.1), 0.5, mode::END, None, false).unwrap();
    assert_eq!(hit.point, Vec2::ZERO);
    assert!(hit.viewport.is_none());
    for modes in [0, mode::END | mode::INT | mode::OFF] {
        assert!(osnap(&d, &paper, Vec2::new(95.1, 50.1), 0.5, modes, None, false).is_none());
    }
}

#[test]
fn distance_uses_model_units_for_two_snaps_in_the_same_viewport() {
    let (d, _) = drawing();
    let mut s = session(d);
    let before = s.state().unwrap().is_dirty();
    s.start("dist").unwrap();
    s.input_snapped(pick(&s, Vec2::new(95.0, 50.0), mode::END)).unwrap();
    assert_eq!(s.current_prompt().unwrap().base, Some(Vec2::new(95.0, 50.0)), "preview remains in paper coordinates");
    s.input_snapped(pick(&s, Vec2::new(100.0, 50.0), mode::INT)).unwrap();
    assert!(s.running.is_none());
    assert!(s.log.iter().any(|l| l.starts_with("Distance = 10.0000,")), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.starts_with("Delta X = 10.0000,  Delta Y = 0.0000")));
    assert_eq!(s.state().unwrap().is_dirty(), before, "inquiry must not edit the drawing");
}

/// The `Distance` line DIST printed.
fn distance_line(s: &Session) -> Option<&String> {
    s.log.iter().find(|l| l.starts_with("Distance = "))
}

/// A point an expression typed at the prompt worked out over frames (#3666) is a typed point: a
/// snapped click that comes while the frames work it out does not lend it its viewport origin.
#[test]
fn a_snapped_click_does_not_lend_its_origin_to_a_pending_expressions_point() {
    let expression = super::lisp_answer_by_frames::slow("(list 95 50)");
    let measure = |frames: bool| {
        let (d, _) = drawing();
        let mut s = session(d);
        s.lisp_by_frames(frames);
        s.start("dist").unwrap();
        s.cmdline(&expression).unwrap();
        assert_eq!(s.lisp_busy(), frames, "the expression waits for the next frame");
        s.input_snapped(pick(&s, Vec2::new(100.0, 50.0), mode::INT)).unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        distance_line(&s).cloned().expect("DIST measured")
    };
    let at_once = measure(false);
    assert!(at_once.starts_with("Distance = 5.0000,"), "paper units from the typed point: {at_once}");
    assert_eq!(measure(true), at_once);
}

#[test]
fn typed_and_programmatic_points_are_measured_in_paper_units() {
    let (d, _) = drawing();
    let mut s = session(d);
    for snapped_first in [true, false] {
        s.start("dist").unwrap();
        if snapped_first {
            s.input_snapped(pick(&s, Vec2::new(95.0, 50.0), mode::END)).unwrap();
            s.input(Input::Point(Vec2::new(100.0, 50.0))).unwrap();
        } else {
            s.input(Input::Point(Vec2::new(95.0, 50.0))).unwrap();
            s.input_snapped(pick(&s, Vec2::new(100.0, 50.0), mode::INT)).unwrap();
        }
        assert!(s.log.iter().any(|l| l.starts_with("Distance = 5.0000,")), "{:?}", s.log);
        s.log.clear();
    }
    assert_eq!(s.execute("dist", &json!({"p1":[95,50],"p2":[100,50]})).unwrap()["distance"], json!(5.0));
}

#[test]
fn points_from_different_viewports_use_paper_units() {
    let (mut d, paper) = drawing();
    let mut vp = match &d.entity(viewport(&d, &paper)).unwrap().kind {
        EntityKind::Viewport(vp) => vp.clone(),
        _ => panic!("viewport fixture"),
    };
    vp.center.x = 120.0;
    vp.view_height = 20.0;
    vp.id = 3;
    d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    let mut s = session(d);
    s.start("dist").unwrap();
    let first = pick(&s, Vec2::new(95.0, 50.0), mode::END);
    let second = pick(&s, Vec2::new(110.0, 50.0), mode::END);
    assert_ne!(first.viewport.unwrap().viewport, second.viewport.unwrap().viewport);
    assert_eq!(first.viewport.unwrap().point, second.viewport.unwrap().point);
    s.input_snapped(first).unwrap();
    s.input_snapped(second).unwrap();
    assert!(s.log.iter().any(|l| l.starts_with("Distance = 15.0000,")), "{:?}", s.log);
}

#[test]
fn multiple_points_length_and_undo_keep_the_measurement_units() {
    let (d, _) = drawing();
    let mut s = session(d);
    s.start("dist").unwrap();
    s.input_snapped(pick(&s, Vec2::new(95.0, 50.0), mode::END)).unwrap();
    s.input(Input::Keyword("Multiple points".into())).unwrap();
    s.input_snapped(pick(&s, Vec2::new(100.0, 50.0), mode::INT)).unwrap();
    s.input_snapped(pick(&s, Vec2::new(105.0, 50.0), mode::END)).unwrap();
    s.input(Input::Keyword("Length".into())).unwrap();
    s.input(Input::Text("5".into())).unwrap();
    assert_eq!(s.log.last().unwrap(), "Distance = 25.0000");
    assert_eq!(s.current_prompt().unwrap().base, Some(Vec2::new(107.5, 50.0)));
    s.input(Input::Keyword("Undo".into())).unwrap();
    s.input(Input::Point(Vec2::new(102.0, 52.0))).unwrap();
    s.input(Input::Keyword("Undo".into())).unwrap();
    s.input(Input::Enter).unwrap();
    assert_eq!(s.log.last().unwrap(), "Distance = 20.0000");
}

#[test]
fn multiple_points_arc_options_keep_the_measurement_units() {
    let (d, _) = drawing();
    let mut s = session(d);
    s.start("dist").unwrap();
    s.input_snapped(pick(&s, Vec2::new(95.0, 50.0), mode::END)).unwrap();
    s.input(Input::Keyword("Multiple points".into())).unwrap();
    s.input_snapped(pick(&s, Vec2::new(100.0, 50.0), mode::INT)).unwrap();
    // A half circle of radius 2.5 on paper, ended by its included angle, is radius 5 in the
    // model: 10 + 5 pi.
    s.input(Input::Keyword("Arc".into())).unwrap();
    s.input(Input::Keyword("CEnter".into())).unwrap();
    s.input(Input::Point(Vec2::new(100.0, 52.5))).unwrap();
    s.input(Input::Keyword("Angle".into())).unwrap();
    s.input(Input::Text("180".into())).unwrap();
    assert_eq!(s.log.last().unwrap(), "Distance = 25.7080");
    let base = s.current_prompt().unwrap().base.unwrap();
    assert!(base.near(Vec2::new(100.0, 55.0), 1e-9), "the path stays in paper coordinates: {base:?}");
    s.input(Input::Enter).unwrap();
    assert_eq!(s.log.last().unwrap(), "Distance = 25.7080");

    // A typed radius is in model units: 5 is 2.5 on paper, the same half circle.
    let start = |s: &mut Session| {
        s.start("dist").unwrap();
        s.input_snapped(pick(s, Vec2::new(95.0, 50.0), mode::END)).unwrap();
        s.input(Input::Keyword("Multiple points".into())).unwrap();
        s.input_snapped(pick(s, Vec2::new(100.0, 50.0), mode::INT)).unwrap();
        s.input(Input::Keyword("Arc".into())).unwrap();
    };
    start(&mut s);
    for i in [Input::Keyword("Radius".into()), Input::Text("5".into()), Input::Keyword("Angle".into()), Input::Text("180".into()), Input::Enter] {
        s.input(i).unwrap();
    }
    assert_eq!(s.log.last().unwrap(), "Distance = 25.7080");

    // A snapped end point off the circle gives the direction of the end: the model end is the
    // arc's, not the snapped point (0,0). Radius 5 from angle -90 to the angle of (-2,-1).
    start(&mut s);
    s.input(Input::Keyword("CEnter".into())).unwrap();
    s.input(Input::Point(Vec2::new(100.0, 52.5))).unwrap();
    s.input_snapped(pick(&s, Vec2::new(95.0, 50.0), mode::END)).unwrap();
    let sweep = (-1.0f64).atan2(-2.0) + std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU;
    assert_eq!(s.log.last().unwrap(), &format!("Distance = {:.4}", 10.0 + 5.0 * sweep));
    s.input(Input::Enter).unwrap();

    // A typed end point is a paper point, as in line mode: the path is measured in paper units.
    start(&mut s);
    s.input(Input::Keyword("CEnter".into())).unwrap();
    s.input(Input::Point(Vec2::new(100.0, 52.5))).unwrap();
    s.input(Input::Point(Vec2::new(100.0, 55.0))).unwrap();
    assert_eq!(s.log.last().unwrap(), "Distance = 12.8540");
}

/// A viewport can show the model turned (#4978): Length goes on along the line drawn on the sheet,
/// and a point snapped after an arc is measured from the arc's end in the model.
#[test]
fn multiple_points_follow_a_turned_viewport() {
    for degrees in [0.0f64, 90.0, 180.0, 210.0] {
        let (mut d, paper) = drawing();
        edit_viewport(&mut d, &paper, |vp| vp.twist = degrees.to_radians());
        let EntityKind::Viewport(vp) = d.entity(viewport(&d, &paper)).unwrap().kind.clone() else { panic!("viewport fixture") };
        let at = |x: f64, y: f64| vp.model_to_paper(Vec2::new(x, y));
        let mut s = session(d);
        let start = |s: &mut Session| {
            s.start("dist").unwrap();
            s.input_snapped(pick(s, at(0.0, 0.0), mode::END)).unwrap();
            s.input(Input::Keyword("Multiple points".into())).unwrap();
            s.input_snapped(pick(s, at(20.0, 0.0), mode::END)).unwrap();
        };
        let base = |s: &Session| s.current_prompt().unwrap().base.unwrap();

        start(&mut s);
        s.input(Input::Keyword("Length".into())).unwrap();
        s.input(Input::Text("5".into())).unwrap();
        assert!(base(&s).near(at(25.0, 0.0), 1e-9), "{degrees}: {:?}", base(&s));
        s.input_snapped(pick(&s, at(10.0, 0.0), mode::INT)).unwrap();
        assert_eq!(s.log.last().unwrap(), "Distance = 40.0000", "{degrees}: 20 + 5, then 15 back");
        s.input(Input::Enter).unwrap();

        // A half circle of radius 5 from 20,0 to 20,10 of the model, then on to 15,10 and 10,10.
        start(&mut s);
        s.input(Input::Keyword("Arc".into())).unwrap();
        s.input(Input::Keyword("CEnter".into())).unwrap();
        s.input(Input::Point(at(20.0, 5.0))).unwrap();
        s.input(Input::Keyword("Angle".into())).unwrap();
        s.input(Input::Text("180".into())).unwrap();
        assert!(base(&s).near(at(20.0, 10.0), 1e-9), "{degrees}: {:?}", base(&s));
        s.input(Input::Keyword("Line".into())).unwrap();
        s.input(Input::Keyword("Length".into())).unwrap();
        s.input(Input::Text("5".into())).unwrap();
        assert!(base(&s).near(at(15.0, 10.0), 1e-9), "{degrees}, along the arc's end: {:?}", base(&s));
        s.input_snapped(pick(&s, at(10.0, 10.0), mode::END)).unwrap();
        assert_eq!(s.log.last().unwrap(), "Distance = 45.7080", "{degrees}: 20 + 5 pi + 5 + 5");
        s.input(Input::Enter).unwrap();
    }
}

#[test]
fn an_arc_end_picked_through_another_viewport_uses_paper_units() {
    let (mut d, paper) = drawing();
    let mut vp = match &d.entity(viewport(&d, &paper)).unwrap().kind {
        EntityKind::Viewport(vp) => vp.clone(),
        _ => panic!("viewport fixture"),
    };
    vp.center.x = 120.0;
    vp.view_height = 20.0;
    vp.id = 3;
    d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    let mut s = session(d);
    let mut measure = |snap: bool| {
        s.start("dist").unwrap();
        let first = pick(&s, Vec2::new(95.0, 50.0), mode::END);
        let second = pick(&s, Vec2::new(100.0, 50.0), mode::INT);
        let end = pick(&s, Vec2::new(110.0, 50.0), mode::END);
        assert_ne!(first.viewport.unwrap().viewport, end.viewport.unwrap().viewport);
        for (n, hit) in [first, second].into_iter().enumerate() {
            if n == 1 {
                s.input(Input::Keyword("Multiple points".into())).unwrap();
            }
            if snap { s.input_snapped(hit).unwrap() } else { s.input(Input::Point(hit.point)).unwrap() }
        }
        s.input(Input::Keyword("Arc".into())).unwrap();
        s.input(Input::Keyword("Second pt".into())).unwrap();
        s.input(Input::Point(Vec2::new(105.0, 52.0))).unwrap();
        if snap {
            s.input_snapped(end).unwrap()
        } else {
            s.input(Input::Point(end.point)).unwrap()
        }
        s.input(Input::Enter).unwrap();
        s.log.last().unwrap().clone()
    };
    let typed = measure(false);
    assert_eq!(typed, "Distance = 16.0347", "5 along X, then the arc through 105,52 to 110,50");
    assert_eq!(measure(true), typed);
}

#[test]
fn explicit_endpoint_and_intersection_overrides_work_from_the_command_line() {
    let (d, _) = drawing();
    let mut s = session(d);
    s.settings.osmode = mode::OFF;
    s.cmdline("dist").unwrap();
    s.cmdline("end").unwrap();
    s.cmdline("95.05,50.04").unwrap();
    s.cmdline("int").unwrap();
    s.cmdline("100.05,50.04").unwrap();
    assert!(s.running.is_none());
    assert!(s.log.iter().any(|l| l.starts_with("Distance = 10.0000,")), "{:?}", s.log);
}

#[test]
fn clipped_endpoints_do_not_hide_a_visible_candidate() {
    let (mut d, paper) = drawing();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(30.2, 2.0, 0.0), b: Vec3::new(29.0, 2.0, 0.0) })).unwrap();
    let hit = osnap(&d, &paper, Vec2::new(110.11, 51.0), 0.8, mode::END, None, false).unwrap();
    assert_eq!(hit.point, Vec2::new(109.5, 51.0), "only the endpoint inside the viewport is visible");
    assert!(osnap(&d, &paper, Vec2::new(110.11, 51.0), 0.2, mode::END, None, false).is_none());
}

/// Across spaces a click takes the viewport's Endpoint over a paper-space Nearest that scores
/// closer, as within one space a snap point beats Nearest. Tab starts at the click's snap and
/// still reaches the paper-space Nearest.
#[test]
fn a_viewport_endpoint_beats_a_closer_paper_space_nearest() {
    let (mut d, paper) = drawing();
    // A paper-space line 0.3 left of the model endpoint (0, 0), which the viewport shows at (95, 50).
    d.add(&paper, Common::default(), EntityKind::Line(Line { a: Vec3::new(94.7, 48.0, 0.0), b: Vec3::new(94.7, 52.0, 0.0) })).unwrap();
    let (cursor, modes) = (Vec2::new(94.8, 50.0), mode::END | mode::NEA);
    let hit = osnap(&d, &paper, cursor, 0.5, modes, None, false).unwrap();
    assert!(hit.mode == mode::END && hit.viewport.is_some() && hit.point.near(Vec2::new(95.0, 50.0), 1e-9), "{hit:?}");
    let all = snap_candidates(&d, &paper, cursor, 0.5, modes, None, false);
    assert_eq!(all.first(), Some(&hit), "Tab starts at the click's snap");
    assert!(
        all.iter().any(|h| h.mode == mode::NEA && h.viewport.is_none() && h.point.near(Vec2::new(94.7, 50.0), 1e-9)),
        "Tab reaches the paper-space Nearest: {all:?}"
    );
}

/// Overlapping viewports can show different model points at one paper point; Tab offers each,
/// since DIST measures in the model units of the viewport picked.
#[test]
fn overlapping_viewports_each_offer_their_model_point() {
    let (mut d, paper) = drawing();
    // This viewport shows the model endpoint (20, 0) at paper (100, 50), a second one over it (0, 0).
    edit_viewport(&mut d, &paper, |vp| vp.view_center = Vec2::new(20.0, 0.0));
    let mut vp = match &d.entity(viewport(&d, &paper)).unwrap().kind {
        EntityKind::Viewport(vp) => vp.clone(),
        _ => panic!("viewport fixture"),
    };
    vp.view_center = Vec2::new(0.0, 0.0);
    vp.id = 3;
    d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    let all = osnap_all(&d, &paper, Vec2::new(100.05, 50.04), 0.5, mode::END, None, false);
    let mut models: Vec<Vec2> =
        all.iter().filter(|h| h.point.near(Vec2::new(100.0, 50.0), 1e-9)).filter_map(|h| h.viewport).map(|v| v.point).collect();
    models.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(models, [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0)], "{all:?}");
}

#[test]
fn viewport_frozen_layers_do_not_hide_paper_space_geometry() {
    let (mut d, paper) = drawing();
    edit_viewport(&mut d, &paper, |vp| vp.frozen_layers.push("0".into()));
    assert!(osnap(&d, &paper, Vec2::new(95.1, 50.1), 0.5, mode::END, None, false).is_none());
    d.add(&paper, Common::default(), EntityKind::Line(Line { a: Vec3::new(99.0, 51.0, 0.0), b: Vec3::new(101.0, 51.0, 0.0) })).unwrap();
    let hit = osnap(&d, &paper, Vec2::new(99.1, 51.1), 0.5, mode::END, None, false).unwrap();
    assert_eq!(hit.point, Vec2::new(99.0, 51.0));
    assert!(hit.viewport.is_none());
}

#[test]
fn viewport_frozen_layers_apply_inside_nested_block_references() {
    let (mut d, paper) = drawing();
    d.layers.push(cadcraft_engine::doc::Layer { name: "Detail".into(), ..Default::default() });
    let mut inner = Block::new("Inner");
    inner.entities.push(Entity {
        handle: d.new_handle(),
        common: Common::default(),
        kind: EntityKind::Line(Line { a: Vec3::new(0.0, 4.0, 0.0), b: Vec3::new(2.0, 4.0, 0.0) }),
    });
    d.blocks.insert(inner.name.clone(), std::sync::Arc::new(inner));
    let insert = |block: &str| {
        EntityKind::Insert(Insert {
            block: block.into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        })
    };
    let mut outer = Block::new("Outer");
    outer.entities.push(Entity { handle: d.new_handle(), common: Common { layer: "Detail".into(), ..Default::default() }, kind: insert("Inner") });
    d.blocks.insert(outer.name.clone(), std::sync::Arc::new(outer));
    d.add(&Space::Model, Common::default(), insert("Outer")).unwrap();
    let cursor = Vec2::new(95.05, 52.04);
    assert_eq!(osnap(&d, &paper, cursor, 0.5, mode::END, None, false).unwrap().point, Vec2::new(95.0, 52.0));
    edit_viewport(&mut d, &paper, |vp| vp.frozen_layers.push("detail".into()));
    assert!(osnap(&d, &paper, cursor, 0.5, mode::END, None, false).is_none());
    assert_eq!(osnap(&d, &Space::Model, Vec2::new(0.1, 4.1), 0.5, mode::END, None, false).unwrap().point, Vec2::new(0.0, 4.0));
}

#[test]
fn clipped_deferred_curves_do_not_hide_a_visible_candidate() {
    let (mut d, paper) = drawing();
    // Hide the viewport border so its perpendicular snap does not win this query.
    d.layers.push(cadcraft_engine::doc::Layer { name: "Viewports".into(), on: false, ..Default::default() });
    d.modify_entity(viewport(&d, &paper), |e| e.common.layer = "Viewports".into()).unwrap();
    for x in [30.2, 29.0] {
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 1.0, 0.0), b: Vec3::new(x, 3.0, 0.0) })).unwrap();
    }
    let hit = osnap(&d, &paper, Vec2::new(110.11, 51.0), 0.8, mode::PER, None, true).unwrap();
    assert_eq!(hit.point, Vec2::new(109.5, 51.0));
    assert!(hit.deferred.is_some());
    assert!(hit.viewport.is_some());
}

#[test]
fn off_or_frozen_viewport_borders_keep_contents_but_hidden_viewports_do_not() {
    let (mut d, paper) = drawing();
    d.layer_mut("0").unwrap().on = false;
    // Put model geometry on a different, visible layer.
    d.layers.push(cadcraft_engine::doc::Layer { name: "Geometry".into(), ..Default::default() });
    let handles: Vec<Handle> = d.model.iter().map(|e| e.handle).collect();
    for h in handles {
        d.modify_entity(h, |e| e.common.layer = "Geometry".into()).unwrap();
    }
    assert!(osnap(&d, &paper, Vec2::new(95.1, 50.1), 0.5, mode::END, None, false).is_some());
    // The viewport still shows its model with its layer frozen (#4924), so a pick there is a model point.
    let layer = d.layer_mut("0").unwrap();
    (layer.on, layer.frozen) = (true, true);
    let hit = osnap(&d, &paper, Vec2::new(95.1, 50.1), 0.5, mode::END, None, false).unwrap();
    assert!(hit.viewport.is_some());
    d.layer_mut("0").unwrap().frozen = false;
    let h = d.space(&paper).unwrap().iter().find(|e| matches!(e.kind, EntityKind::Viewport(_))).unwrap().handle;
    d.modify_entity(h, |e| e.common.visible = false).unwrap();
    assert!(osnap(&d, &paper, Vec2::new(95.1, 50.1), 0.5, mode::END, None, false).is_none());
}

#[test]
fn deferred_curves_are_projected_into_paper_coordinates() {
    let (mut d, paper) = drawing();
    d.add(&Space::Model, Common::default(), EntityKind::Circle(Circle { center: Vec3::new(10.0, 4.0, 0.0), radius: 2.0 })).unwrap();
    let hit = osnap(&d, &paper, Vec2::new(101.1, 52.0), 0.5, mode::TAN, None, true).unwrap();
    assert!(hit.point.near(Vec2::new(101.0, 52.0), 1e-9));
    match hit.deferred.unwrap().curve {
        SnapCurve::Circle { center, radius } => {
            assert_eq!(center, Vec2::new(100.0, 52.0));
            assert_eq!(radius, 1.0);
        }
        _ => panic!("circle tangent"),
    }
}

#[test]
fn malformed_and_paper_space_viewports_are_not_snap_sources() {
    for (width, height, view_height, id) in [
        (20.0, 20.0, 40.0, 1),
        (-20.0, 20.0, 40.0, 2),
        (20.0, 20.0, 0.0, 2),
        (f64::NAN, 20.0, 40.0, 2),
        (20.0, f64::INFINITY, 40.0, 2),
        (20.0, 1e308, 1e-308, 2),
    ] {
        let (mut d, paper) = drawing();
        edit_viewport(&mut d, &paper, |vp| (vp.width, vp.height, vp.view_height, vp.id) = (width, height, view_height, id));
        assert!(osnap(&d, &paper, Vec2::new(95.1, 50.1), 0.5, mode::END, None, false).is_none());
    }
}

/// Nearest on a curve that leaves the viewport: the curve's closest point to the cursor is outside
/// the viewport, another point of it within the aperture is inside, and Nearest snaps there.
#[test]
fn nearest_takes_the_visible_part_of_a_curve_crossing_the_viewport_edge() {
    let (mut d, paper) = drawing();
    // The viewport shows model y up to 20. A tall ellipse peaks at (15, 20.1), just outside.
    let ellipse = Ellipse { center: Vec3::new(15.0, 0.0, 0.0), major: Vec3::new(0.0, 20.1, 0.0), ratio: 0.1, start: 0.0, end: std::f64::consts::TAU };
    d.add(&Space::Model, Common::default(), EntityKind::Ellipse(ellipse)).unwrap();
    // The viewport's border is on a layer that is off, so it offers no Nearest of its own.
    d.layers.push(cadcraft_engine::doc::Layer { name: "Border".into(), on: false, ..Default::default() });
    let vp = viewport(&d, &paper);
    d.modify_entity(vp, |e| e.common.layer = "Border".into()).unwrap();
    // Model (15, 19.99): 0.11 from the peak, about 0.2 from where the ellipse comes back inside.
    let cursor = Vec2::new(102.5, 59.995);
    let hit = osnap(&d, &paper, cursor, 0.5, mode::NEA, None, false).expect("a visible nearest point");
    let model = hit.viewport.expect("seen through the viewport").point;
    assert!(model.y <= 20.0 + 1e-9 && model.dist(Vec2::new(15.0, 19.99)) <= 1.0, "{hit:?}");
}

#[test]
fn a_twisted_viewport_offers_the_visible_perpendicular_when_a_nearer_one_is_off_the_sheet() {
    // A viewport twisted 45°, 20 square at 0,0 on the sheet, scale 1. Through it, a line along
    // y = 0 under the cursor and one along x = 9.3 (sheet coordinates). From the base 12,3 the
    // foot on the first, 12,0, is inside the turned model box but off the viewport; the foot on
    // the second, 9.3,3, is on it.
    let mut d = Drawing::new_imperial();
    let paper = Space::Paper("Layout1".into());
    let vp = Viewport {
        center: Vec3::ZERO,
        width: 20.0,
        height: 20.0,
        view_center: Vec2::ZERO,
        view_height: 20.0,
        id: 2,
        twist: std::f64::consts::FRAC_PI_4,
        ..Viewport::default()
    };
    for (a, b) in [(Vec2::new(-9.0, 0.0), Vec2::new(30.0, 0.0)), (Vec2::new(9.3, -9.0), Vec2::new(9.3, 9.0))] {
        let (a, b) = (vp.paper_to_model(a), vp.paper_to_model(b));
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: a.to3(0.0), b: b.to3(0.0) })).unwrap();
    }
    d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    let hit = osnap(&d, &paper, Vec2::new(9.0, 0.0), 0.5, mode::PER, Some(Vec2::new(12.0, 3.0)), false).expect("the visible foot");
    assert_eq!(hit.mode, mode::PER);
    assert!(hit.point.near(Vec2::new(9.3, 3.0), 1e-9), "{hit:?}");
}

/// A snap through a viewport is on the sheet, at world Z 0, also when the UCS of the layout is
/// raised and a LISP routine asked for the point (#3787). A plain pick there is on the UCS plane.
#[test]
fn a_routines_snap_through_a_viewport_stays_on_the_sheet_in_a_raised_ucs() {
    let points = |s: &Session| -> Vec<Vec3> {
        let paper = s.doc().unwrap().space(&s.space()).unwrap();
        paper.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect()
    };
    let start = |code: &str| {
        let mut s = session(drawing().0);
        s.execute("ucs", &json!({"option":"origin","origin":[0,0,5]})).unwrap();
        s.cmdline(code).unwrap();
        s
    };
    for code in [r#"(command "_.POINT" pause)"#, r#"(command "_.POINT" (getpoint))"#, r#"(progn (command "_.POINT") (princ))"#] {
        let mut s = start(code);
        s.input_snapped(pick(&s, Vec2::new(95.0, 50.0), mode::END)).unwrap();
        assert_eq!(points(&s), vec![Vec3::new(95.0, 50.0, 0.0)], "{code}");

        let mut s = start(code);
        s.input(Input::Point(Vec2::new(95.0, 50.0))).unwrap();
        assert_eq!(points(&s), vec![Vec3::new(95.0, 50.0, 5.0)], "a plain pick, {code}");
    }
}

/// The same for a snap typed for each point of M2P, which hands its point to the frame below.
#[test]
fn m2p_between_snaps_through_a_viewport_stays_on_the_sheet_in_a_raised_ucs() {
    let mut s = session(drawing().0);
    s.execute("ucs", &json!({"option":"origin","origin":[0,0,5]})).unwrap();
    s.cmdline(r#"(command "_.POINT" pause)"#).unwrap();
    s.cmdline("m2p").unwrap();
    for (snap, x) in [("end", 95.0), ("int", 100.0)] {
        s.cmdline(snap).unwrap();
        s.input(Input::Point(Vec2::new(x + 0.01, 50.01))).unwrap();
    }
    let paper = s.doc().unwrap().space(&s.space()).unwrap();
    let points: Vec<Vec3> = paper.iter().filter_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p) } else { None }).collect();
    assert_eq!(points, vec![Vec3::new(97.5, 50.0, 0.0)]);
}
