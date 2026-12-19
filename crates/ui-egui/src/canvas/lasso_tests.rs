use super::*;
use cadcraft_engine::select::{Lasso, LassoKind};

fn app() -> CadApp {
    CadApp::new(cadcraft_engine::Session::new(), crate::Services::default())
}

#[test]
fn a_lasso_keeps_early_samples_but_only_replaces_the_window_after_the_drag_delay() {
    let mut app = app();
    let from = Pos2::new(100.0, 100.0);
    let to = Pos2::new(150.0, 100.0);
    app.session.begin_window(Vec2::ZERO);
    app.canvas.press = Some(press::Press::new(from, true));
    app.canvas.pending_lasso = Some(Lasso::new(Vec2::ZERO));
    activate_lasso(&mut app, to, 1.0);
    assert!(app.canvas.lasso.is_none() && app.session.pending_window.is_some());
    activate_lasso(&mut app, to, 1.0 + press::DRAG_DELAY);
    assert!(app.canvas.lasso.is_some() && app.session.pending_window.is_none());
    activate_lasso(&mut app, from, 2.0);
    assert!(app.canvas.lasso.is_some() && app.session.pending_window.is_none(), "an active lasso stays latched when closed back at the press");
}

#[test]
fn a_twisted_views_lasso_mode_comes_from_screen_direction() {
    let mut app = app();
    let xf = Xf { rect: Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)), center: Vec2::ZERO, scale: 10.0, twist: std::f64::consts::PI };
    app.canvas.pending_lasso = Some(Lasso::new(Vec2::ZERO));
    lasso::sample(&mut app, &xf, xf.to_screen(Vec2::new(5.0, 0.0)), false);
    assert_eq!(app.canvas.pending_lasso.as_ref().map(Lasso::kind), Some(LassoKind::Crossing));
}
