//! The status bar's viewport scale list and lock toggle (layouts only): they show the scale of
//! the active viewport (MSPACE) or of the one selected viewport, and change it through
//! `viewport.set`.

use cadcraft_doc::{EntityKind, Handle, Space, Viewport};
use craft::ui::contract::{Bind, Entry, Props as _};
use craft::ui::pickers::Select;
use egui::{Rect, pos2, vec2};
use serde_json::json;

use crate::CadApp;
use crate::icons::{self, Icon};

/// Standard ratio scales (paper units : model units).
pub const RATIOS: &[(&str, f64)] = &[
    ("1:1", 1.0),
    ("1:2", 0.5),
    ("1:4", 0.25),
    ("1:5", 0.2),
    ("1:8", 0.125),
    ("1:10", 0.1),
    ("1:16", 1.0 / 16.0),
    ("1:20", 0.05),
    ("1:30", 1.0 / 30.0),
    ("1:40", 0.025),
    ("1:50", 0.02),
    ("1:100", 0.01),
    ("1:200", 0.005),
    ("1:500", 0.002),
    ("1:1000", 0.001),
    ("2:1", 2.0),
    ("4:1", 4.0),
    ("8:1", 8.0),
    ("10:1", 10.0),
    ("100:1", 100.0),
];

/// Architectural scales for sheets in inches (paper inches per model inch).
pub const ARCHITECTURAL: &[(&str, f64)] = &[
    ("1/128\" = 1'-0\"", 1.0 / 1536.0),
    ("1/64\" = 1'-0\"", 1.0 / 768.0),
    ("1/32\" = 1'-0\"", 1.0 / 384.0),
    ("1/16\" = 1'-0\"", 1.0 / 192.0),
    ("3/32\" = 1'-0\"", 1.0 / 128.0),
    ("1/8\" = 1'-0\"", 1.0 / 96.0),
    ("3/16\" = 1'-0\"", 1.0 / 64.0),
    ("1/4\" = 1'-0\"", 1.0 / 48.0),
    ("3/8\" = 1'-0\"", 1.0 / 32.0),
    ("1/2\" = 1'-0\"", 1.0 / 24.0),
    ("3/4\" = 1'-0\"", 1.0 / 16.0),
    ("1\" = 1'-0\"", 1.0 / 12.0),
    ("1-1/2\" = 1'-0\"", 1.0 / 8.0),
    ("3\" = 1'-0\"", 0.25),
    ("6\" = 1'-0\"", 0.5),
    ("1'-0\" = 1'-0\"", 1.0),
];

/// Engineering (civil) scales for sheets in inches: one paper inch per tens of model feet.
pub const ENGINEERING: &[(&str, f64)] = &[
    ("1\" = 10'-0\"", 1.0 / 120.0),
    ("1\" = 20'-0\"", 1.0 / 240.0),
    ("1\" = 30'-0\"", 1.0 / 360.0),
    ("1\" = 40'-0\"", 1.0 / 480.0),
    ("1\" = 50'-0\"", 1.0 / 600.0),
    ("1\" = 60'-0\"", 1.0 / 720.0),
    ("1\" = 100'-0\"", 1.0 / 1200.0),
];

/// Static list of scales offered on a sheet: ratios, plus architectural and engineering scales
/// when it is in inches.
fn scales_slice(metric: bool) -> &'static [(&'static str, f64)] {
    if metric {
        return RATIOS;
    }
    static IMPERIAL: std::sync::OnceLock<Vec<(&'static str, f64)>> = std::sync::OnceLock::new();
    IMPERIAL.get_or_init(|| {
        let mut v = RATIOS.to_vec();
        v.extend_from_slice(ARCHITECTURAL);
        v.extend_from_slice(ENGINEERING);
        v
    })
}

/// Static `Select` entries matching [`scales_slice`], built once per unit system.
fn scale_entries(metric: bool) -> &'static [Entry<usize>] {
    if metric {
        static METRIC: std::sync::OnceLock<Vec<Entry<usize>>> = std::sync::OnceLock::new();
        METRIC.get_or_init(|| scales_slice(true).iter().enumerate().map(|(i, (name, _))| Entry::new(i, *name)).collect())
    } else {
        static IMPERIAL: std::sync::OnceLock<Vec<Entry<usize>>> = std::sync::OnceLock::new();
        IMPERIAL.get_or_init(|| scales_slice(false).iter().enumerate().map(|(i, (name, _))| Entry::new(i, *name)).collect())
    }
}

/// The scales offered on a sheet: ratios, plus architectural and engineering scales when it is in inches.
pub fn scales(metric: bool) -> Vec<(&'static str, f64)> {
    scales_slice(metric).to_vec()
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= b.abs() * 1e-6
}

/// How a scale reads: a standard name, else a ratio such as `1:37.5`.
pub fn label(scale: f64, metric: bool) -> String {
    if !(scale.is_finite() && scale > 0.0) {
        return "?".into();
    }
    if let Some((n, _)) = scales_slice(metric).iter().find(|(_, v)| same(*v, scale)) {
        return (*n).to_string();
    }
    let num = |x: f64| {
        let r = (x * 1000.0).round() / 1000.0;
        if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
    };
    if scale >= 1.0 { format!("{}:1", num(scale)) } else { format!("1:{}", num(1.0 / scale)) }
}

/// The viewport the control acts on: the active one (MSPACE), else the single selected one.
pub fn target(app: &CadApp) -> Option<(Handle, Viewport)> {
    let st = app.session.state().ok()?;
    if !matches!(st.space, Space::Paper(_)) {
        return None;
    }
    if let Some(a) = st.active_viewport() {
        return Some(a);
    }
    let sel = app.session.selection();
    let [h] = sel.as_slice() else { return None };
    match &st.doc.space(&st.space)?.get(*h)?.kind {
        EntityKind::Viewport(v) if v.id != 1 => Some((*h, v.clone())),
        _ => None,
    }
}

/// Set the scale of viewport `h` around the same view centre.
pub(crate) fn set(app: &mut CadApp, h: Handle, scale: f64) {
    let r = app.run("viewport.set", json!({ "handle": h.hex(), "scale": scale }));
    app.canvas.list = None;
    if let Err(e) = r {
        app.status = Some((e, crate::now_ms()));
    }
}

/// The scales offered for the active drawing, that of `vp` checked; the one clicked, if any.
pub(crate) fn choices(app: &CadApp, ui: &mut egui::Ui, vp: &Viewport) -> Option<f64> {
    let mut pick = None;
    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        for (name, v) in scales(metric(app)) {
            if crate::dialogs::choice(ui, name, same(v, scale_of(vp)), false).clicks > 0 {
                pick = Some(v);
            }
        }
    });
    pick
}

fn scale_of(vp: &Viewport) -> f64 {
    if vp.view_height > 0.0 { vp.height / vp.view_height } else { 0.0 }
}

/// Whether the shown layout's sheet is in millimetres: its page setup says, and MEASUREMENT only
/// where that leaves it open.
fn metric(app: &CadApp) -> bool {
    let Ok(st) = app.session.state() else { return false };
    let page = st.space.layout().and_then(|n| st.doc.layout(n)).map(|l| &l.page);
    page.is_some_and(|p| cadcraft_render::paper::page_unit_mm(&st.doc, p) == 1.0)
}

/// Draw the scale list and lock toggle ending at `right`; returns their left edge.
pub fn status(app: &mut CadApp, ui: &mut egui::Ui, right: f32, cy: f32) -> f32 {
    let Some((h, vp)) = target(app) else { return right };
    let metric = metric(app);
    let scale = scale_of(&vp);
    // Lock toggle.
    let lr = Rect::from_min_size(pos2(right - 20.0, cy - 9.0), vec2(18.0, 18.0));
    let icon = if vp.locked { Icon::Lock } else { Icon::Unlock };
    let tip = if vp.locked { crate::tl!("Unlock viewport") } else { crate::tl!("Lock viewport") };
    if icons::button_at(ui, ui.scope_id().with("vp_lock"), lr, icon, tip, Some(vp.locked)).clicked() {
        let r = app.run("viewport.set", json!({ "handle": h.hex(), "locked": !vp.locked }));
        app.canvas.list = None;
        if let Err(e) = r {
            app.status = Some((e, crate::now_ms()));
        }
    }
    // Scale list.
    let choices = scales_slice(metric);
    let index = choices.iter().position(|(_, value)| same(*value, scale)).unwrap_or(choices.len());
    let entries = scale_entries(metric);
    let title = crate::tl!("Viewport scale");
    let select = Select::new(title, Bind::given(index), entries)
        .id_salt("vp_scale")
        .enabled(!vp.locked)
        .unlisted_label(label(scale, metric))
        .list_width(150.0)
        .tooltip(if vp.locked { crate::tl!("Viewport is locked") } else { title });
    let (left, pick) = crate::chrome::scale_at(ui, select, title, lr.left() - 4.0, cy);
    if let Some((_, v)) = pick.and_then(|i| choices.get(i)) {
        set(app, h, *v);
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(label(0.02, true), "1:50");
        assert_eq!(label(1.0 / 48.0, false), "1/4\" = 1'-0\"");
        assert_eq!(label(1.0 / 48.0, true), "1:48");
        assert_eq!(label(1.0 / 37.5, true), "1:37.5");
        assert_eq!(label(3.0, true), "3:1");
        assert_eq!(label(f64::NAN, true), "?");
        assert_eq!(label(0.0, true), "?");
    }

    /// The scale names follow the layout's own paper units, not MEASUREMENT (#1826).
    #[test]
    fn scale_names_follow_the_sheets_units() {
        for (imperial, units, metric_sheet) in [(true, Some("mm"), true), (false, Some("inches"), false), (true, None, false), (false, None, true)] {
            let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
            app.session.execute("new", &json!({ "metric": !imperial })).unwrap();
            if let Some(u) = units {
                app.session.execute("pagesetup", &json!({ "layout": "Layout1", "paperUnits": u })).unwrap();
            }
            app.session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            assert_eq!(metric(&app), metric_sheet, "imperial {imperial}, paper units {units:?}");
        }
    }

    #[test]
    fn engineering_scales_for_imperial_drawings() {
        assert_eq!(label(1.0 / 120.0, false), "1\" = 10'-0\"");
        assert_eq!(label(1.0 / 240.0, false), "1\" = 20'-0\"");
        assert_eq!(label(1.0 / 1200.0, false), "1\" = 100'-0\"");
        assert_eq!(label(1.0 / 240.0, true), "1:240");
        let names: Vec<_> = scales(false).into_iter().map(|(n, _)| n).collect();
        for n in ["1\" = 10'-0\"", "1\" = 20'-0\"", "1\" = 30'-0\"", "1\" = 40'-0\"", "1\" = 50'-0\"", "1\" = 60'-0\"", "1\" = 100'-0\""] {
            assert!(names.contains(&n), "{n} missing");
        }
    }
}
