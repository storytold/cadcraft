//! Block Attribute Manager (BATTMAN): a block's attribute definitions in a list, with buttons to
//! synchronize, move and remove them and fields to edit the selected one. Every change runs the
//! `battman` command (`app.run`), so it is undoable and scriptable.

use cadcraft_doc::EntityKind;
use craft::behavior::ColumnWidth;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row as UiRow};
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use egui::vec2;
use serde_json::{Value, json};

use crate::CadApp;

/// One attribute definition as listed.
struct Row {
    tag: String,
    prompt: String,
    default: String,
    invisible: bool,
    constant: bool,
    height: f64,
    layer: String,
}

fn temp<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, id: &str) -> Option<T> {
    ctx.data_mut(|d| d.get_temp::<T>(egui::Id::unique(id)))
}

fn set_temp<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, id: &str, v: T) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(id), v));
}

/// A text field committing on Enter / focus loss when changed (an empty value too).
fn text_field(ui: &mut egui::Ui, id: egui::Id, value: &str, caption: &'static str) -> Option<String> {
    let label = Text::new(caption).show(ui);
    let resp = TextField::new(caption, Bind::given(value.to_owned())).id(id.with("te")).width_chars(20).limit(None).submits().show(ui);
    resp.response.labelled_by(label.id);
    resp.events.committed().filter(|v| v.as_str() != value).cloned()
}

fn fmt_num(v: f64) -> String {
    let s = format!("{v:.4}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// Show the dialog; returns the command to run.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Option<(&'static str, Value)> {
    let Ok(d) = app.session.doc() else {
        crate::dialogs::tool(
            ctx,
            egui::Id::unique("Block Attribute Manager"),
            Dialog::new("Block Attribute Manager").least_width(craft::ui::contract::LeastWidth::Points(446)).opened(Bind::bound(open)),
            |ui| {
                Text::new("Open a drawing first.").show(ui);
            },
        );
        return None;
    };
    // BEDIT keeps the current definitions in model space until BCLOSE. None of the
    // displayed fields depends on their translation back to block coordinates.
    let edited = app.session.state().ok().and_then(|state| state.edited_key());
    let definitions = |name: &str| d.blocks.get(name).map(|b| if edited == Some(name) { &d.model } else { &b.entities });
    // Text being typed belongs to this drawing, not to a block of the same name in another.
    let drawing = crate::palettes::drawing_id(app);
    let mut blocks: Vec<String> = d
        .blocks
        .iter()
        .filter(|(name, b)| {
            !b.anonymous && definitions(name).is_some_and(|entities| entities.iter().any(|e| matches!(e.kind, EntityKind::AttDef(_))))
        })
        .map(|(name, _)| name.clone())
        .collect();
    blocks.sort_by_key(|n| n.to_ascii_uppercase());
    let mut layers: Vec<String> = d.layers.iter().map(|l| l.name.clone()).collect();
    layers.sort_by_key(|name| crate::layers::natural_lower(name));
    let mut block = temp::<String>(ctx, "battman_block").filter(|b| blocks.contains(b)).or_else(|| blocks.first().cloned()).unwrap_or_default();
    let rows: Vec<Row> = definitions(&block)
        .map(|entities| {
            entities
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::AttDef(a) => Some(Row {
                        tag: a.tag.clone(),
                        prompt: a.prompt.clone(),
                        default: a.text.value.clone(),
                        invisible: a.invisible,
                        constant: a.constant,
                        height: a.text.height,
                        layer: e.common.layer.clone(),
                    }),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let refs = count_references(d, &block);
    let mut sel = temp::<String>(ctx, "battman_sel").filter(|s| rows.iter().any(|r| r.tag == *s)).or_else(|| rows.first().map(|r| r.tag.clone()));
    let mut apply = temp::<bool>(ctx, "battman_apply").unwrap_or(true);
    let mut action: Option<(&'static str, Value)> = None;
    let act = |p: Value, apply: bool| {
        let mut p = p;
        if let Some(o) = p.as_object_mut() {
            o.insert("sync".into(), json!(apply));
        }
        Some(("battman", p))
    };
    let dialog = Dialog::new("Block Attribute Manager").least_width(craft::ui::contract::LeastWidth::Points(446)).opened(Bind::bound(open));
    crate::dialogs::tool(ctx, egui::Id::unique("Block Attribute Manager"), dialog, |ui| {
        ui.set_min_width(460.0_f32.min(ui.available_width()));
        if blocks.is_empty() {
            Text::new("This drawing has no blocks with attributes.").show(ui);
            return;
        }
        UiRow::new().show(ui, |ui, _| {
            Text::new("Block:").show(ui);
            let choices = blocks.iter().map(|b| Entry::new(b.clone(), b.clone())).collect::<Vec<_>>();
            let pick = crate::framework::select(crate::tl!("Block"), Bind::given(block.clone()), &choices).show(ui);
            if let Some(picked) = pick.events.committed()
                && *picked != block
            {
                block.clone_from(picked);
                sel = None;
            }
            Text::new(format!("Found in drawing: {refs}")).shade(Shade::Muted).show(ui);
        });
        crate::dialogs::rule(ui);
        {
            egui::ScrollArea::vertical().max_height(180.0).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("battman_grid").striped(true).num_columns(4).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                    for h in ["Tag", "Prompt", "Default", "Modes"] {
                        Text::new(h.to_string()).role(TypeRole::BodyStrong).show(ui);
                    }
                    ui.end_row();
                    for r in &rows {
                        if crate::dialogs::choice(ui, &r.tag, sel.as_deref() == Some(r.tag.as_str()), false).clicks > 0 {
                            sel = Some(r.tag.clone());
                        }
                        Text::new(r.prompt.to_string()).show(ui);
                        Text::new(r.default.to_string()).show(ui);
                        let modes = [(r.invisible, "I"), (r.constant, "C")].iter().filter(|(on, _)| *on).map(|(_, m)| *m).collect::<String>();
                        Text::new(modes.to_string()).shade(Shade::Muted).show(ui);
                        ui.end_row();
                    }
                });
            });
            UiRow::new().show(ui, |ui, _| {
                if Button::new("Sync").tooltip("Bring every reference in line with these definitions").show(ui).clicked() {
                    action = act(json!({ "name": block, "action": "sync" }), true);
                }
                let picked = sel.clone().unwrap_or_default();
                let i = rows.iter().position(|r| r.tag == picked);
                if Button::new("Move Up").enabled(i.is_some_and(|i| i > 0)).show(ui).clicked() {
                    action = act(json!({ "name": block, "action": "up", "tag": picked }), apply);
                }
                if Button::new("Move Down").enabled(i.is_some_and(|i| i + 1 < rows.len())).show(ui).clicked() {
                    action = act(json!({ "name": block, "action": "down", "tag": picked }), apply);
                }
                if Button::new("Remove").enabled(i.is_some()).show(ui).clicked() {
                    action = act(json!({ "name": block, "action": "remove", "tag": picked }), apply);
                }
            });
        }
        crate::dialogs::rule(ui);
        if let Some(r) = sel.as_ref().and_then(|s| rows.iter().find(|r| r.tag == *s)) {
            Text::new(format!("Edit attribute {}", r.tag)).role(TypeRole::BodyStrong).show(ui);
            let edit = |key: &str, v: Value| json!({ "name": block, "action": "edit", "tag": r.tag, key: v });
            Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("battman_edit").show(ui, |ui, _| {
                if let Some(v) = text_field(ui, egui::Id::unique(("battman_tag", drawing, &block, &r.tag)), &r.tag, "Tag") {
                    action = act(edit("newTag", json!(v)), apply);
                    sel = Some(v.trim().to_ascii_uppercase());
                }

                if let Some(v) = text_field(ui, egui::Id::unique(("battman_prompt", drawing, &block, &r.tag)), &r.prompt, "Prompt") {
                    action = act(edit("prompt", json!(v)), apply);
                }

                if let Some(v) = text_field(ui, egui::Id::unique(("battman_default", drawing, &block, &r.tag)), &r.default, "Default") {
                    action = act(edit("default", json!(v)), apply);
                }

                Text::new("Mode").show(ui);
                UiRow::new().show(ui, |ui, _| {
                    let (mut inv, mut con) = (r.invisible, r.constant);
                    if Checkbox::new(Bind::bound(&mut inv)).label("Invisible").show(ui).response.changed() {
                        action = act(edit("invisible", json!(inv)), apply);
                    }
                    if Checkbox::new(Bind::bound(&mut con)).label("Constant").show(ui).response.changed() {
                        action = act(edit("constant", json!(con)), apply);
                    }
                });

                let height = text_field(ui, egui::Id::unique(("battman_height", drawing, &block, &r.tag)), &fmt_num(r.height), "Height");
                if let Some(h) = height.and_then(|v| v.trim().parse::<f64>().ok()).filter(|h| h.is_finite() && *h > 0.0) {
                    action = act(edit("height", json!(h)), apply);
                }

                Text::new("Layer").show(ui);
                let choices = layers.iter().map(|l| Entry::new(l.clone(), l.clone())).collect::<Vec<_>>();
                let pick =
                    crate::framework::select(crate::tl!("Layer"), Bind::given(r.layer.clone()), &choices).unlisted_label(r.layer.clone()).show(ui);
                if let Some(layer) = pick.events.committed()
                    && layer != &r.layer
                {
                    action = act(edit("layer", json!(layer)), apply);
                }
            });
        }
        crate::dialogs::rule(ui);
        Checkbox::new(Bind::bound(&mut apply)).label("Apply changes to existing references").show(ui);
    });
    set_temp(ctx, "battman_block", block);
    if let Some(s) = sel {
        set_temp(ctx, "battman_sel", s);
    }
    set_temp(ctx, "battman_apply", apply);
    action
}

/// References of block `name` in model space, the layouts and other blocks.
fn count_references(d: &cadcraft_doc::Drawing, name: &str) -> usize {
    let is_ref = |e: &std::sync::Arc<cadcraft_doc::Entity>| matches!(&e.kind, EntityKind::Insert(i) if i.block.eq_ignore_ascii_case(name));
    let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities));
    let blocks = d.blocks.iter().filter(|(k, _)| !k.eq_ignore_ascii_case(name)).map(|(_, b)| &b.entities);
    spaces.chain(blocks).map(|st| st.iter().filter(|e| is_ref(e)).count()).sum()
}

#[cfg(test)]
mod tests {
    use cadcraft_engine::Session;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    use crate::{CadApp, Services};

    #[test]
    fn block_list_down_then_escape_preserves_selected_attribute() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let a1 = app.run("attdef", json!({ "tag": "FIRST", "prompt": "First", "default": "1", "at": [0, 0] })).unwrap()["handle"].clone();
        let a2 = app.run("attdef", json!({ "tag": "SECOND", "prompt": "Second", "default": "2", "at": [0, 2] })).unwrap()["handle"].clone();
        app.run("block", json!({ "name": "Alpha", "base": [0, 0], "handles": [a1, a2] })).unwrap();
        let b1 = app.run("attdef", json!({ "tag": "OTHER", "prompt": "Other", "default": "3", "at": [0, 0] })).unwrap()["handle"].clone();
        app.run("block", json!({ "name": "Beta", "base": [0, 0], "handles": [b1] })).unwrap();
        app.ui.dialog = Some("battman".into());

        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(5);

        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Block").value().as_deref(), Some("Alpha"));
        // Select SECOND so Move Up is enabled and the editor shows SECOND.
        h.get_by_label("SECOND").click();
        h.run_steps(3);
        assert!(h.query_by_label("Edit attribute SECOND").is_some(), "SECOND is selected");
        assert!(!h.get_by_role_and_label(Role::Button, "Move Up").accesskit_node().is_disabled());

        // Open Block list, step Down to Beta (without committing), then press Escape.
        h.get_by_role_and_label(Role::ComboBox, "Block").click();
        h.run_steps(3);
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Block").value().as_deref(), Some("Beta"), "Down moves highlight to Beta");
        assert!(h.query_by_label("Edit attribute SECOND").is_some(), "Down must not switch blocks or drop attribute selection before commit");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Block").value().as_deref(), Some("Alpha"), "Escape restores Alpha");
        assert!(h.query_by_label("Edit attribute SECOND").is_some(), "Escape preserves selected attribute SECOND");
        assert!(!h.get_by_role_and_label(Role::Button, "Move Up").accesskit_node().is_disabled(), "Move Up still acts on SECOND");

        // Enter commits switching to Beta.
        h.get_by_role_and_label(Role::ComboBox, "Block").click();
        h.run_steps(3);
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(3);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Block").value().as_deref(), Some("Beta"));
        assert!(h.query_by_label("Edit attribute OTHER").is_some(), "Enter commits switching to Beta");
    }
}
