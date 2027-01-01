//! The status bar's annotation scale list (model space): it shows the current annotation scale
//! (CANNOSCALE) and sets it from the drawing's scale list through `setvar`; its last entry starts
//! SCALELISTEDIT.

use craft::theme::Variant;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, Sizing};
use craft::ui::pickers::Select;
use craft::ui::primitives::HAlign;
use serde_json::json;

use crate::CadApp;

/// Draw the annotation scale list ending at `right` (model space only); returns its left edge,
/// or `right` when nothing is drawn.
pub fn status(app: &mut CadApp, ui: &mut egui::Ui, right: f32, cy: f32) -> f32 {
    if !matches!(app.session.layout_space(), cadcraft_doc::Space::Model) {
        return right;
    }
    let Ok(d) = app.session.doc() else { return right };
    let current = d.current_anno_scale().name;
    let index = d.scales.iter().position(|s| s.name.eq_ignore_ascii_case(&current)).unwrap_or(d.scales.len());
    let entries: Vec<_> = d.scales.iter().enumerate().map(|(i, s)| Entry::new(i, s.name.clone())).collect();
    let label = crate::tl!("Annotation scale");
    let mut edit = false;
    let select = Select::new(label, Bind::given(index), &entries)
        .id_salt("anno_scale")
        .unlisted_label(current)
        .list_width(170.0)
        .tooltip(label)
        .list_actions(|ui, _| {
            edit = Button::new(crate::tl!("Scale List...")).variant(Variant::GHOST).sizing(Sizing::FillWidth).align(HAlign::Start).show(ui).clicked();
            edit
        });
    let (left, pick) = super::scale_at(ui, select, label, right, cy);
    if let Some(n) = pick.and_then(|i| d.scales.get(i)).map(|scale| scale.name.clone()) {
        let res = app.run("setvar", json!({ "name": "CANNOSCALE", "value": n }));
        app.canvas.list = None;
        if let Err(e) = res {
            app.status = Some((e, crate::now_ms()));
        }
    }
    if edit {
        app.start("scalelistedit");
    }
    left - 6.0
}
