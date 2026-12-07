//! The live array parameters ([`cadcraft_engine::ArrayLive`]) of a running ARRAYRECT / ARRAYPOLAR:
//! read and written from the array window, and kept in step with the command line.

use cadcraft_engine::doc::{ArrayKind, ArrayParams, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{ArrayLive, ArrayLiveKind, Input, Session};
use serde_json::json;

/// A session with one line selected pickfirst, so the array command goes straight to its Main
/// option loop.
fn selected() -> Session {
    let mut s = Session::new();
    let r = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap()).unwrap();
    s.set_selection(vec![h]);
    s
}

fn first_handle(s: &Session) -> Handle {
    s.doc().unwrap().model.iter().next().unwrap().handle
}

#[test]
fn rect_live_reads_and_writes_through_the_session() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    let live = s.array_live().unwrap();
    assert_eq!(live.kind, ArrayLiveKind::Rectangular);
    assert_eq!((live.cols, live.rows, live.levels), (4, 3, 1));
    assert_eq!(live.center, None);
    assert_eq!((live.items, live.rotate), (0, false));

    // Writing through the window.
    let mut v = live.clone();
    (v.cols, v.rows, v.levels) = (2, 5, 2);
    (v.col_spacing, v.row_spacing, v.level_spacing, v.row_elevation) = (3.0, 4.0, 5.0, 0.5);
    v.associative = true;
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!((now.cols, now.rows, now.levels), (2, 5, 2));
    assert_eq!((now.col_spacing, now.row_spacing, now.level_spacing, now.row_elevation), (3.0, 4.0, 5.0, 0.5));
    assert!(now.associative);

    // Commit creates the array and clears the running command.
    assert!(s.commit_array().unwrap());
    assert!(s.running.is_none());
    assert!(s.array_live().is_none());
    let n = s.doc().unwrap().model.iter().filter(|e| matches!(&e.kind, EntityKind::Insert(_))).count();
    assert_eq!(n, 1, "commit did not create an array block reference");
}

#[test]
fn command_line_input_is_reflected_in_array_live() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    s.cmdline("columns").unwrap();
    s.cmdline("6").unwrap();
    assert_eq!(s.array_live().unwrap().cols, 6);
    // A count is followed by its spacing: Enter keeps it and returns to the option loop.
    s.cmdline("").unwrap();
    s.cmdline("rows").unwrap();
    s.cmdline("2").unwrap();
    assert_eq!(s.array_live().unwrap().rows, 2);
    // Enter keeps the row spacing and the row elevation, back at the option loop.
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.array_live().unwrap().rows, 2);
    // `x` (eXit) ends the command, so there is no live array left.
    s.cmdline("x").unwrap();
    assert!(s.array_live().is_none());
}

#[test]
fn rect_set_array_live_refuses_bad_values_without_changing_state() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    let before = s.array_live().unwrap();

    let mut zero = before.clone();
    zero.cols = 0;
    assert!(s.set_array_live(&zero).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    let mut inf = before.clone();
    inf.col_spacing = f64::INFINITY;
    assert!(s.set_array_live(&inf).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    // Kind mismatch.
    let mut wrong = before.clone();
    wrong.kind = ArrayLiveKind::Polar;
    assert!(s.set_array_live(&wrong).is_err());
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn rect_array_pick_center_is_refused() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    assert!(!s.array_pick_center());
}

#[test]
fn polar_live_reads_and_writes_and_picks_the_center() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    // The centre prompt is up: the live values are the defaults.
    let live = s.array_live().unwrap();
    assert_eq!(live.kind, ArrayLiveKind::Polar);
    assert_eq!(live.center, Some(Vec2::new(5.0, 0.0)));
    assert_eq!((live.items, live.rows, live.levels), (6, 1, 1));
    assert_eq!((live.cols, live.col_spacing), (0, 0.0));

    // Pick the centre on the canvas, then feed the point: the command moves to Main.
    assert!(s.array_pick_center());
    s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    assert_eq!(s.array_live().unwrap().center, Some(Vec2::new(5.0, 5.0)));
    assert!(!s.current_prompt().unwrap().message.contains("center point of array"));

    // Editing the window: items, fill, rotate, rows, spacings.
    let mut v = s.array_live().unwrap();
    (v.items, v.fill, v.rotate) = (4, 180.0, false);
    (v.rows, v.row_spacing, v.level_spacing, v.row_elevation) = (2, 3.0, 4.0, 0.0);
    v.associative = false;
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!((now.items, now.fill, now.rotate), (4, 180.0, false));
    assert_eq!((now.rows, now.row_spacing, now.level_spacing, now.row_elevation), (2, 3.0, 4.0, 0.0));
    assert!(!now.associative);

    assert!(s.commit_array().unwrap());
    assert!(s.running.is_none());
}

#[test]
fn polar_set_array_live_sets_the_center_and_advances_from_center_stage() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    // Still at the Center stage.
    assert_eq!(s.array_live().unwrap().center, Some(Vec2::new(5.0, 0.0)));
    let mut v = s.array_live().unwrap();
    v.center = Some(Vec2::new(7.0, -2.0));
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!(now.center, Some(Vec2::new(7.0, -2.0)));
    assert!(!s.current_prompt().unwrap().message.contains("center point of array"));
}

#[test]
fn polar_center_none_while_at_center_stays_at_center() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    let mut v = s.array_live().unwrap();
    v.center = None;
    s.set_array_live(&v).unwrap();
    assert!(s.current_prompt().unwrap().message.contains("center point of array"));
}

#[test]
fn polar_set_array_live_refuses_bad_values() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    let before = s.array_live().unwrap();

    let mut zero = before.clone();
    zero.fill = 0.0;
    assert!(s.set_array_live(&zero).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    let mut big = before.clone();
    big.fill = 361.0;
    assert!(s.set_array_live(&big).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    let mut no_items = before.clone();
    no_items.items = 0;
    assert!(s.set_array_live(&no_items).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    let mut inf = before.clone();
    inf.row_spacing = f64::NAN;
    assert!(s.set_array_live(&inf).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    let mut wrong = before.clone();
    wrong.kind = ArrayLiveKind::Rectangular;
    assert!(s.set_array_live(&wrong).is_err());
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn no_running_array_is_a_noop() {
    let mut s = Session::new();
    assert!(s.array_live().is_none());
    let v = ArrayLive {
        kind: ArrayLiveKind::Rectangular,
        cols: 2,
        rows: 2,
        col_spacing: 1.0,
        row_spacing: 1.0,
        levels: 1,
        level_spacing: 0.0,
        row_elevation: 0.0,
        associative: true,
        items: 0,
        fill: 0.0,
        rotate: false,
        center: None,
        between: None,
        edit: false,
    };
    s.set_array_live(&v).unwrap();
    assert!(!s.array_pick_center());
    assert!(!s.commit_array().unwrap());
    assert!(s.array_live().is_none());
}

#[test]
fn commit_while_selecting_objects_is_refused() {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    s.start("arrayrect").unwrap();
    // No pickfirst selection: the command is still asking for objects.
    assert!(!s.commit_array().unwrap());
    assert!(s.running.is_some());

    // Feed a selection: the command is ready, so it commits.
    let h = first_handle(&s);
    s.input(Input::Pick(vec![h])).unwrap();
    // A pick does not end the selection prompt; Enter does, and the command is ready.
    assert!(!s.commit_array().unwrap());
    s.input(Input::Enter).unwrap();
    assert!(s.array_live().is_some());
    assert!(s.commit_array().unwrap());
    assert!(s.running.is_none());
}

#[test]
fn commit_creates_polar_copies() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    s.input(Input::Point(Vec2::new(1.0, 1.0))).unwrap();
    let mut v = s.array_live().unwrap();
    v.items = 5;
    v.fill = 360.0;
    s.set_array_live(&v).unwrap();
    assert!(s.commit_array().unwrap());
    assert!(s.running.is_none());
}

#[test]
fn rect_live_has_no_angle_between() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    assert_eq!(s.array_live().unwrap().between, None);
    // Writing the rectangular values leaves the polar-only field alone.
    let mut v = s.array_live().unwrap();
    v.between = Some(45.0);
    s.set_array_live(&v).unwrap();
    assert_eq!(s.array_live().unwrap().between, None);
}

#[test]
fn polar_live_exposes_the_angle_between() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    // The defaults are 6 items over a full turn: 60 degrees between items.
    assert_eq!(s.array_live().unwrap().between, Some(60.0));

    let mut v = s.array_live().unwrap();
    v.items = 1;
    v.fill = 90.0;
    s.set_array_live(&v).unwrap();
    // A single item has no gap: the angle between is the fill angle.
    assert_eq!(s.array_live().unwrap().between, Some(90.0));
}

#[test]
fn polar_set_array_live_derives_the_fill_from_the_angle_between() {
    let mut s = selected();
    s.start("arraypolar").unwrap();

    // Items and Angle between edited together: the fill uses the new item count.
    let mut v = s.array_live().unwrap();
    v.items = 4;
    v.between = Some(45.0);
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!((now.items, now.fill), (4, 135.0));
    assert_eq!(now.between, Some(45.0));

    // A full turn spread over 3 items: 180 degrees each.
    let mut v = now.clone();
    v.items = 3;
    v.between = Some(180.0);
    s.set_array_live(&v).unwrap();
    assert_eq!(s.array_live().unwrap().fill, 360.0);

    // An edited Fill angle wins over the angle between.
    let mut v = s.array_live().unwrap();
    v.items = 4;
    v.fill = 90.0;
    v.between = Some(45.0);
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!((now.items, now.fill), (4, 90.0));
    assert_eq!(now.between, Some(30.0));
}

#[test]
fn polar_set_array_live_refuses_a_bad_angle_between() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    let before = s.array_live().unwrap();

    let mut zero = before.clone();
    zero.between = Some(0.0);
    assert!(s.set_array_live(&zero).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    let mut inf = before.clone();
    inf.between = Some(f64::NAN);
    assert!(s.set_array_live(&inf).is_err());
    assert_eq!(s.array_live().unwrap(), before);

    // The items would span more than a full turn.
    let mut wide = before.clone();
    wide.items = 4;
    wide.between = Some(180.0);
    assert!(s.set_array_live(&wide).is_err());
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn polar_set_array_live_refuses_a_non_finite_angle_between() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    let before = s.array_live().unwrap();

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut v = before.clone();
        v.between = Some(bad);
        let err = s.set_array_live(&v).unwrap_err();
        assert!(err.to_string().contains("nonzero angle"), "got: {err}");
        assert_eq!(s.array_live().unwrap(), before);
    }
}

#[test]
fn commit_at_the_center_refuses_and_leaves_the_command_untouched() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    let before_doc = s.doc().unwrap().clone();
    let before_prompt = s.current_prompt().unwrap().message.clone();
    let before_live = s.array_live().unwrap();

    assert!(!s.commit_array().unwrap());
    assert!(s.running.is_some());
    assert_eq!(s.current_prompt().unwrap().message, before_prompt);
    assert_eq!(s.doc().unwrap(), &before_doc);
    assert_eq!(s.array_live().unwrap(), before_live);
}

#[test]
fn commit_after_an_edited_center_succeeds() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    let mut v = s.array_live().unwrap();
    v.center = Some(Vec2::new(7.0, -2.0));
    s.set_array_live(&v).unwrap();
    assert!(!s.current_prompt().unwrap().message.contains("center point of array"));

    assert!(s.commit_array().unwrap());
    assert!(s.running.is_none());
}

#[test]
fn commit_from_the_items_stage_succeeds() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    s.input(Input::Point(Vec2::new(1.0, 1.0))).unwrap();
    s.cmdline("items").unwrap();
    assert!(s.current_prompt().unwrap().message.contains("items"));

    assert!(s.commit_array().unwrap());
    assert!(s.running.is_none());
}

#[test]
fn commit_at_the_center_base_stage_refuses() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    s.cmdline("base point").unwrap();
    assert!(s.current_prompt().unwrap().message.contains("base point"));
    let before = s.array_live().unwrap();

    assert!(!s.commit_array().unwrap());
    assert!(s.running.is_some());
    assert_eq!(s.array_live().unwrap(), before);
}

/// The live setter enforces MAXARRAY just like the commit path.
fn low_maxarray(s: &mut Session, max: i64) {
    s.execute("setvar", &json!({ "name": "MAXARRAY", "value": max })).unwrap();
}

#[test]
fn live_rect_refuses_an_oversized_total_unchanged() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    low_maxarray(&mut s, 100);
    let before = s.array_live().unwrap();

    let mut big = before.clone();
    (big.rows, big.cols) = (10, 11);
    let e = s.set_array_live(&big).unwrap_err();
    assert!(e.to_string().contains("MAXARRAY"), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn live_polar_refuses_an_oversized_total_unchanged() {
    let mut s = selected();
    s.start("arraypolar").unwrap();
    low_maxarray(&mut s, 100);
    let before = s.array_live().unwrap();

    let mut big = before.clone();
    (big.items, big.rows) = (20, 6);
    let e = s.set_array_live(&big).unwrap_err();
    assert!(e.to_string().contains("MAXARRAY"), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn live_rect_accepts_exactly_at_the_limit() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    low_maxarray(&mut s, 100);
    let mut v = s.array_live().unwrap();
    v.associative = false;
    (v.rows, v.cols) = (10, 10);
    s.set_array_live(&v).unwrap();
    assert_eq!((s.array_live().unwrap().rows, s.array_live().unwrap().cols), (10, 10));
}

#[test]
fn live_rect_excludes_levels_when_not_associative() {
    let mut s = selected();
    s.start("arrayrect").unwrap();
    low_maxarray(&mut s, 100);
    // rows × cols = 100 fits; rows × cols × levels would not, but levels is ignored.
    let mut v = s.array_live().unwrap();
    v.associative = false;
    (v.rows, v.cols, v.levels) = (10, 10, 50);
    s.set_array_live(&v).unwrap();
    assert_eq!(s.array_live().unwrap().levels, 50);
}

/// How wide the drawing in model space is.
fn drawn_width(s: &Session) -> f64 {
    let b = s.doc().unwrap().extents(&cadcraft_engine::doc::Space::Model);
    b.max.x - b.min.x
}

/// OK in the array window while the frames work out a count typed at the command line: the count
/// answers its prompt first, as it has when it was worked out at once, and the array has it.
#[test]
fn commit_comes_after_a_pending_expressions_value() {
    let committed = [false, true].map(|frames| {
        let mut s = selected();
        s.lisp_by_frames(frames);
        s.start("arrayrect").unwrap();
        s.cmdline("columns").unwrap();
        s.cmdline(&super::lisp_answer_by_frames::slow("6")).unwrap();
        assert_eq!(s.lisp_busy(), frames);
        assert!(s.commit_array().unwrap(), "frames {frames}");
        assert!(!s.lisp_running(), "frames {frames}: nothing of the expression is left");
        drawn_width(&s)
    });
    let mut plain = selected();
    plain.start("arrayrect").unwrap();
    assert!(plain.commit_array().unwrap());
    assert!(committed[0] > drawn_width(&plain), "six columns are wider than the default four");
    assert_eq!(committed[1], committed[0], "over frames, and at once");
}

/// "Pick center" in the array window while the frames work out an item count: the count answers
/// the prompt it was typed at, then the command asks for the centre.
#[test]
fn pick_center_comes_after_a_pending_expressions_value() {
    for frames in [false, true] {
        let mut s = selected();
        s.lisp_by_frames(frames);
        s.start("arraypolar").unwrap();
        s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
        s.cmdline("items").unwrap();
        s.cmdline(&super::lisp_answer_by_frames::slow("8")).unwrap();
        assert_eq!(s.lisp_busy(), frames);
        assert!(s.array_pick_center(), "frames {frames}");
        assert_eq!(s.array_live().unwrap().items, 8, "frames {frames}: the count answered its own prompt");
        assert!(s.current_prompt().unwrap().message.contains("center point of array"), "frames {frames}: {}", s.prompt_text());
    }
}

/// An edit in the array window while the frames work out a column count typed at the command
/// line comes after that count, as it does when the count was worked out at once: the window's
/// values are the last ones given, so the array has them.
#[test]
fn an_edit_comes_after_a_pending_expressions_value() {
    let lives = [false, true].map(|frames| {
        let mut s = selected();
        s.lisp_by_frames(frames);
        s.start("arrayrect").unwrap();
        let mut edited = s.array_live().unwrap();
        edited.rows += 2;
        s.cmdline("columns").unwrap();
        s.cmdline(&super::lisp_answer_by_frames::slow("9")).unwrap();
        assert_eq!(s.lisp_busy(), frames);
        s.set_array_live(&edited).unwrap();
        assert!(!s.lisp_running(), "frames {frames}: nothing of the expression is left");
        let live = s.array_live().unwrap();
        assert_eq!((live.cols, live.rows), (edited.cols, edited.rows), "frames {frames}");
        live
    });
    assert_eq!(lives[1], lives[0], "over frames, and at once");
}

/// A session with a rectangular array (3 columns) and its handle.
fn rect_array(s: &mut Session) -> Handle {
    let r = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let line = Handle::parse_hex(r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap()).unwrap();
    let a = s.execute("arrayrect", &json!({"handles": [line], "rows": 1, "cols": 3, "colSpacing": 2})).unwrap();
    Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap()
}

/// A session with a polar array (4 items) and its handle.
fn polar_array(s: &mut Session) -> Handle {
    let c = s.execute("circle", &json!({"center": [10, 0], "radius": 1})).unwrap();
    let circle = Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    let a = s.execute("arraypolar", &json!({"handles": [circle], "center": [0, 0], "count": 4})).unwrap();
    Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap()
}

/// The array parameters stored on the block reference `h`.
fn stored(s: &Session, h: Handle) -> ArrayParams {
    let d = s.doc().unwrap();
    d.array_params(d.entity(h).unwrap()).unwrap()
}

/// The block name the array's block reference points at.
fn block_of(s: &Session, h: Handle) -> String {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Insert(i) => i.block.clone(),
        _ => panic!("not an insert"),
    }
}

#[test]
fn edit_live_reads_the_array_with_edit_true() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    let live = s.array_live().unwrap();
    assert!(live.edit, "the edit session must report edit: true");
    assert_eq!(live.kind, ArrayLiveKind::Rectangular);
    assert_eq!((live.cols, live.rows, live.levels), (3, 1, 1));
    assert_eq!(live.col_spacing, 2.0);
    assert_eq!(live.center, None);
}

#[test]
fn edit_set_array_live_changes_items_and_fill_and_rebuilds() {
    let mut s = Session::new();
    let a = polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    let before_block = block_of(&s, a);
    let before = s.array_live().unwrap();
    assert_eq!(before.items, 4);

    let mut v = before.clone();
    (v.items, v.fill) = (6, 180.0);
    s.set_array_live(&v).unwrap();

    let now = s.array_live().unwrap();
    assert_eq!((now.items, now.fill), (6, 180.0));
    assert!(now.edit);
    // The array entity was rebuilt: a new block reference with the new parameters.
    assert_ne!(block_of(&s, a), before_block);
    assert_eq!(stored(&s, a).grid(), (6, 1));
}

#[test]
fn edit_set_array_live_bumps_the_revision() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    let before = s.state().unwrap().revision;
    let mut v = s.array_live().unwrap();
    v.cols = 2;
    s.set_array_live(&v).unwrap();
    let after = s.state().unwrap().revision;
    assert!(after > before, "a live edit must bump the revision so the canvas refreshes");
}

#[test]
fn edit_commit_ends_the_edit_and_pushes_one_undo_entry() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    let before = stored(&s, a);

    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    // Two live edits in the same session.
    let mut v = s.array_live().unwrap();
    v.cols = 2;
    s.set_array_live(&v).unwrap();
    let mut v = s.array_live().unwrap();
    v.row_spacing = 9.0;
    s.set_array_live(&v).unwrap();
    assert_eq!(stored(&s, a).grid(), (2, 1));

    // Exit ends the edit and the live array is gone.
    assert!(s.commit_array().unwrap());
    assert!(s.running.is_none());
    assert!(s.array_live().is_none());

    // A single undo reverts the whole session in one entry.
    let label = s.undo().unwrap();
    assert_eq!(label.as_deref(), Some("Edit Array"));
    assert_eq!(stored(&s, a), before);
}

#[test]
fn edit_set_array_live_rect_zero_cols_reports_the_create_error() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    let before = s.array_live().unwrap();

    let mut v = before.clone();
    v.cols = 0;
    let e = s.set_array_live(&v).unwrap_err().to_string();
    assert!(e.contains("Requires at least one column, row and level."), "{e}");
    // The refused value left both the array and the window untouched.
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn edit_set_array_live_non_finite_spacing_reports_the_create_error() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    let before = s.array_live().unwrap();

    let mut v = before.clone();
    v.col_spacing = f64::NAN;
    let e = s.set_array_live(&v).unwrap_err().to_string();
    assert!(e.contains("Requires finite distances."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn edit_set_array_live_polar_zero_items_reports_the_create_error() {
    let mut s = Session::new();
    let a = polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    let before = s.array_live().unwrap();

    let mut v = before.clone();
    v.items = 0;
    let e = s.set_array_live(&v).unwrap_err().to_string();
    assert!(e.contains("Requires at least one item, row and level."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn edit_set_array_live_valid_values_rebuild_the_entity() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    let before_block = block_of(&s, a);

    let mut v = s.array_live().unwrap();
    (v.cols, v.rows) = (2, 3);
    s.set_array_live(&v).unwrap();

    let now = s.array_live().unwrap();
    assert_eq!((now.cols, now.rows), (2, 3));
    // A valid edit rebuilds the array into a fresh block reference.
    assert_ne!(block_of(&s, a), before_block);
    assert_eq!(stored(&s, a).grid(), (2, 3));
}

#[test]
fn edit_array_live_is_none_after_the_array_is_erased() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    assert!(s.array_live().is_some());
    // Erase the array the edit window is bound to: the window must close.
    s.execute("erase", &json!({ "handles": [a] })).unwrap();
    assert!(s.array_live().is_none(), "an erased array closes the edit window");
}

#[test]
fn edit_esc_keeps_the_changes_like_x() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    let before = stored(&s, a);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    let undo = s.state().unwrap().undo.len();

    let mut v = s.array_live().unwrap();
    v.cols = 2;
    v.row_spacing = 9.0;
    s.set_array_live(&v).unwrap();
    s.cancel();

    assert!(s.running.is_none(), "Esc ends the command like X");
    assert_eq!(stored(&s, a).grid(), (2, 1), "the applied values stay");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "exactly one undo step");
    let label = s.undo().unwrap();
    assert_eq!(label.as_deref(), Some("Edit Array"));
    assert_eq!(stored(&s, a), before, "one UNDO restores the parameters from before ARRAYEDIT");
}

#[test]
fn edit_esc_after_a_refused_value_pushes_no_undo() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    let before = stored(&s, a);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    let undo = s.state().unwrap().undo.len();

    // Only a refused value (zero rows) before the cancel: nothing changed.
    let mut v = s.array_live().unwrap();
    v.rows = 0;
    assert!(s.set_array_live(&v).is_err());
    s.cancel();

    assert!(s.running.is_none());
    assert_eq!(stored(&s, a), before, "a refused value changes nothing");
    assert_eq!(s.state().unwrap().undo.len(), undo, "no undo step when nothing changed");
}

#[test]
fn edit_live_sees_an_external_change() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    // Change the array from outside while the window is open: no cached values to go stale.
    s.execute("arrayedit", &json!({"handle": a.hex(), "cols": 5, "rowSpacing": 9.0})).unwrap();

    let live = s.array_live().unwrap();
    assert_eq!(live.cols, 5, "the external change is visible at once");
    assert_eq!(live.row_spacing, 9.0);
}

#[test]
fn edit_live_does_not_overwrite_an_external_change() {
    let mut s = Session::new();
    let a = rect_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    s.execute("arrayedit", &json!({"handle": a.hex(), "cols": 5, "rowSpacing": 9.0})).unwrap();

    // A later field edit starts from the fresh values and keeps the other parameters.
    let mut v = s.array_live().unwrap();
    v.levels = 2;
    s.set_array_live(&v).unwrap();

    let p = stored(&s, a);
    assert_eq!(p.grid().0, 5, "the external column count is kept");
    assert_eq!(p.levels, 2);
    let ArrayKind::Rect(r) = &p.kind else { panic!("still a rectangular array") };
    assert_eq!(r.row_spacing, 9.0, "the external row spacing is kept");
}

/// The stored local centre of a polar array.
fn local_center(s: &Session, h: Handle) -> Vec2 {
    match stored(s, h).kind {
        ArrayKind::Polar(k) => k.center,
        ArrayKind::Rect(_) => panic!("not a polar array"),
    }
}

/// A polar array whose base point is not the origin, and its handle.
fn polar_array_with_base(s: &mut Session, base: [f64; 2], center: [f64; 2]) -> Handle {
    let c = s.execute("circle", &json!({"center": [10, 0], "radius": 1})).unwrap();
    let circle = Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    let a = s.execute("arraypolar", &json!({"handles": [circle], "base": base, "center": center, "count": 4})).unwrap();
    Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap()
}

#[test]
fn edit_live_polar_center_is_world_with_a_base_point() {
    let mut s = Session::new();
    // Base [5, 5] differs from the origin, so the stored (local) centre is not the world centre.
    let a = polar_array_with_base(&mut s, [5.0, 5.0], [0.0, 0.0]);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    // The window shows the centre in world coordinates, where the array is drawn.
    assert_eq!(s.array_live().unwrap().center, Some(Vec2::new(0.0, 0.0)));

    // Editing the centre to a world point moves the array there.
    let mut v = s.array_live().unwrap();
    v.center = Some(Vec2::new(3.0, 4.0));
    s.set_array_live(&v).unwrap();
    assert_eq!(s.array_live().unwrap().center, Some(Vec2::new(3.0, 4.0)));
}

#[test]
fn edit_live_polar_between_derives_fill_and_refuses_a_bad_gap() {
    let mut s = Session::new();
    let a = polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    // Editing Angle between derives the fill through the engine's rule (new item count).
    let mut v = s.array_live().unwrap();
    v.items = 4;
    v.between = Some(45.0);
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!(now.fill, 135.0);
    assert_eq!(now.between, Some(45.0));

    // An invalid gap returns the create error and leaves the array unchanged.
    let before = s.array_live().unwrap();
    let mut bad = before.clone();
    bad.between = Some(0.0);
    let e = s.set_array_live(&bad).unwrap_err().to_string();
    assert!(e.contains("Requires a nonzero angle."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn edit_live_polar_center_stays_world_after_base_point() {
    let mut s = Session::new();
    // Base [10, 0] (the centroid) differs from the origin; the world centre is [0, 0].
    let a = polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    assert_eq!(s.array_live().unwrap().center, Some(Vec2::new(0.0, 0.0)));
    let local_before = local_center(&s, a);

    // Move the base point: the array stays drawn at the same world centre, while the stored
    // local centre changes. The window must still report the world centre, so it has to
    // convert with the block's new base point.
    s.cmdline("base point").unwrap();
    s.input(Input::Point(Vec2::new(2.0, 0.0))).unwrap();
    assert_eq!(s.array_live().unwrap().center, Some(Vec2::new(0.0, 0.0)));
    assert_ne!(local_center(&s, a), local_before, "the stored local centre moved with the base point");
}
/// A polar array whose stored gap is tiny: 100 items spread over a 1e-8 fill.
fn tiny_gap_polar_array(s: &mut Session) -> Handle {
    let c = s.execute("circle", &json!({"center": [10, 0], "radius": 1})).unwrap();
    let circle = Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    let a = s.execute("arraypolar", &json!({"handles": [circle], "center": [0, 0], "count": 100, "angle": 1e-8})).unwrap();
    Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap()
}

#[test]
fn edit_live_polar_refuses_zero_between_on_a_tiny_gap() {
    let mut s = Session::new();
    let a = tiny_gap_polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    // A zero Angle between must reach fill_for_between and be refused, even though the
    // stored gap (1e-8 / 99) is below the engine's nonzero threshold.
    let before = s.array_live().unwrap();
    let mut zero = before.clone();
    zero.between = Some(0.0);
    let e = s.set_array_live(&zero).unwrap_err().to_string();
    assert!(e.contains("Requires a nonzero angle."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);

    // A normal gap change still derives the fill from the new between.
    let mut v = s.array_live().unwrap();
    v.items = 4;
    v.between = Some(45.0);
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!(now.fill, 135.0);
    assert_eq!(now.between, Some(45.0));
}

#[test]
fn create_live_polar_refuses_zero_between_on_a_tiny_gap() {
    let mut s = selected();
    s.start("arraypolar").unwrap();

    // Establish a tiny stored gap (100 items, fill 1e-8) through the create window.
    let mut v = s.array_live().unwrap();
    v.items = 100;
    v.fill = 1e-8;
    s.set_array_live(&v).unwrap();

    let before = s.array_live().unwrap();
    let mut zero = before.clone();
    zero.between = Some(0.0);
    let e = s.set_array_live(&zero).unwrap_err().to_string();
    assert!(e.contains("Requires a nonzero angle."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn edit_live_polar_rotate_only_on_a_tiny_gap_is_ok() {
    let mut s = Session::new();
    let a = tiny_gap_polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    // Changing only `rotate` must not be refused: the stored gap (1e-8 / 99) is unchanged, so the
    // between-changed test must see no change and keep the fill.
    let before = s.array_live().unwrap();
    let mut v = before.clone();
    v.rotate = !before.rotate;
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!(now.rotate, !before.rotate);
    assert_eq!(now.fill, before.fill);
}

#[test]
fn create_live_polar_rotate_only_on_a_tiny_gap_is_ok() {
    let mut s = selected();
    s.start("arraypolar").unwrap();

    let mut v = s.array_live().unwrap();
    v.items = 100;
    v.fill = 1e-8;
    s.set_array_live(&v).unwrap();

    // Same tiny-gap behaviour through the create window: an unchanged gap is not an error.
    let before = s.array_live().unwrap();
    let mut r = before.clone();
    r.rotate = !before.rotate;
    s.set_array_live(&r).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!(now.rotate, !before.rotate);
    assert_eq!(now.fill, before.fill);
}

#[test]
fn edit_live_polar_nan_between_with_unchanged_fill_is_refused() {
    let mut s = Session::new();
    let a = polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    // A non-finite Angle between with an unchanged Fill angle must be refused, as ARRAYPOLAR does.
    let before = s.array_live().unwrap();
    let mut nan = before.clone();
    nan.between = Some(f64::NAN);
    let e = s.set_array_live(&nan).unwrap_err().to_string();
    assert!(e.contains("Requires a nonzero angle."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn edit_live_polar_nan_between_with_changed_fill_applies_the_fill() {
    let mut s = Session::new();
    let a = polar_array(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();

    // When the explicit Fill angle changes, it wins over the non-finite Angle between: no error,
    // and the new fill is applied.
    let before = s.array_live().unwrap();
    let mut v = before.clone();
    v.between = Some(f64::NAN);
    v.fill = 90.0;
    s.set_array_live(&v).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!(now.fill, 90.0);
}
/// A committed polar array of 100 items over a 1e-8 fill (stored gap ~1e-10). The command
/// line floors the fill at 1e-9, so the sub-1e-12 gap is reached by shrinking the fill through
/// the edit window afterwards.
fn tiny_gap_polar_array_100(s: &mut Session) -> Handle {
    let c = s.execute("circle", &json!({"center": [10, 0], "radius": 1})).unwrap();
    let circle = Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    let a = s.execute("arraypolar", &json!({"handles": [circle], "center": [0, 0], "count": 100, "angle": 1e-8})).unwrap();
    Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap()
}

/// Shrink the stored fill of the running array edit to 1e-11, so the gap (1e-11 / 99) falls
/// below 1e-12.
fn shrink_fill_below_threshold(s: &mut Session) {
    let mut v = s.array_live().unwrap();
    v.fill = 1e-11;
    s.set_array_live(&v).unwrap();
}

#[test]
fn edit_live_polar_zero_between_below_threshold_is_refused() {
    let mut s = Session::new();
    let a = tiny_gap_polar_array_100(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    shrink_fill_below_threshold(&mut s);

    // The stored gap (1e-11 / 99) is below 1e-12: an exact comparison must still refuse a
    // user-entered zero Angle between.
    let before = s.array_live().unwrap();
    let mut zero = before.clone();
    zero.between = Some(0.0);
    let e = s.set_array_live(&zero).unwrap_err().to_string();
    assert!(e.contains("Requires a nonzero angle."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn create_live_polar_zero_between_below_threshold_is_refused() {
    let mut s = selected();
    s.start("arraypolar").unwrap();

    // Establish a sub-1e-12 stored gap (100 items, fill 1e-11) through the create window.
    let mut v = s.array_live().unwrap();
    v.items = 100;
    v.fill = 1e-11;
    s.set_array_live(&v).unwrap();

    let before = s.array_live().unwrap();
    let mut zero = before.clone();
    zero.between = Some(0.0);
    let e = s.set_array_live(&zero).unwrap_err().to_string();
    assert!(e.contains("Requires a nonzero angle."), "{e}");
    assert_eq!(s.array_live().unwrap(), before);
}

#[test]
fn edit_live_polar_rotate_only_below_threshold_is_ok() {
    let mut s = Session::new();
    let a = tiny_gap_polar_array_100(&mut s);
    s.set_selection(vec![a]);
    s.start("arrayedit").unwrap();
    shrink_fill_below_threshold(&mut s);

    // An unchanged sub-1e-12 gap with only `rotate` edited must not be refused.
    let before = s.array_live().unwrap();
    let mut r = before.clone();
    r.rotate = !before.rotate;
    s.set_array_live(&r).unwrap();
    let now = s.array_live().unwrap();
    assert_eq!(now.rotate, !before.rotate);
    assert_eq!(now.fill, before.fill);
}
