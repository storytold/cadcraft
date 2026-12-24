//! Browse named drawing objects and apply the registered RENAME command.

use cadcraft_doc::Drawing;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::text::TextField;
use serde_json::json;

use crate::CadApp;

const TABLES: &[(&str, &str)] = &[
    ("block", "Blocks"),
    ("layer", "Layers"),
    ("linetype", "Linetype"),
    ("style", "Text style"),
    ("dimstyle", "Dimension style"),
    ("mleaderstyle", "Multileader style"),
    ("tablestyle", "Table style"),
    ("ucs", "Named UCS"),
    ("view", "View"),
    ("vport", "Viewport Configurations"),
];

pub(super) struct State {
    uid: u64,
    table: &'static str,
    filter: String,
    selected: String,
    new_name: String,
    error: Option<String>,
}

fn names<'a>(d: &'a Drawing, table: &str, filter: &str) -> Vec<&'a str> {
    let mut names: Vec<&str> = match table {
        "block" => d.blocks.values().filter(|b| !b.anonymous && !b.name.starts_with('*')).map(|b| b.name.as_str()).collect(),
        "layer" => d.layers.iter().map(|x| x.name.as_str()).filter(|n| *n != "0" && !n.eq_ignore_ascii_case("Defpoints")).collect(),
        "linetype" => d
            .linetypes
            .iter()
            .map(|x| x.name.as_str())
            .filter(|n| !["ByLayer", "ByBlock", "Continuous"].iter().any(|p| n.eq_ignore_ascii_case(p)))
            .collect(),
        "style" => d.text_styles.iter().map(|x| x.name.as_str()).collect(),
        "dimstyle" => d.dim_styles.iter().map(|x| x.name.as_str()).collect(),
        "mleaderstyle" => d.mleader_styles.iter().map(|x| x.name.as_str()).collect(),
        "tablestyle" => d.table_styles.iter().map(|x| x.name.as_str()).collect(),
        "ucs" => d.ucss.iter().map(|x| x.name.as_str()).collect(),
        "view" => d.views.iter().map(|x| x.name.as_str()).collect(),
        "vport" => d.vports.iter().filter(|v| !v.is_active()).map(|v| v.name.as_str()).collect(),
        _ => Vec::new(),
    };
    let filter = filter.trim().to_lowercase();
    let styles = matches!(table, "style" | "dimstyle" | "mleaderstyle" | "tablestyle");
    names.retain(|n| !(styles && n.eq_ignore_ascii_case("Standard")) && n.to_lowercase().contains(&filter));
    names.sort_by_cached_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

pub(super) fn open(app: &mut CadApp) {
    let Ok(doc) = app.session.state() else { return };
    app.rename_dlg =
        Some(State { uid: doc.uid, table: "block", filter: String::new(), selected: String::new(), new_name: String::new(), error: None });
    app.ui.dialog = Some("rename".into());
}

impl State {
    fn apply(&mut self, app: &mut CadApp) {
        let to = self.new_name.trim();
        match app.run("rename", json!({"table":self.table,"from":self.selected,"to":to})) {
            Ok(_) => {
                self.selected = to.to_owned();
                self.filter.clear();
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(mut st) = app.rename_dlg.take() else {
        *open = false;
        return;
    };
    if app.session.state().ok().map(|d| d.uid) != Some(st.uid) {
        *open = false;
        return;
    }
    let Ok(d) = app.session.doc() else {
        *open = false;
        return;
    };
    let mut apply = false;
    let mut close = false;
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("rename_objects"),
        Dialog::new(crate::tl!("Rename")).opened(Bind::bound(open)).resizable(true),
        |ui| {
            ui.columns(2, |cols| {
                for &(table, label) in TABLES {
                    if crate::dialogs::choice(&mut cols[0], crate::i18n::t(label), st.table == table, false).clicks > 0 && st.table != table {
                        st.table = table;
                        st.selected.clear();
                        st.new_name.clear();
                        st.filter.clear();
                        st.error = None;
                    }
                }
                let ui = &mut cols[1];
                let label = Text::new(crate::tl!("Filter")).show(ui);
                TextField::new(crate::tl!("Filter"), Bind::bound(&mut st.filter))
                    .limit(None)
                    .keeps_on_escape()
                    .show(ui)
                    .response
                    .labelled_by(label.id);
                let entries = names(d, st.table, &st.filter);
                if !entries.contains(&st.selected.as_str()) {
                    st.selected.clear();
                    st.new_name.clear();
                }
                egui::ScrollArea::vertical().max_height(220.).show(ui, |ui| {
                    for name in entries {
                        if crate::dialogs::choice(ui, name, st.selected == name, false).clicks > 0 {
                            st.selected = name.to_owned();
                            st.new_name = name.to_owned();
                            st.error = None;
                        }
                    }
                });
            });
            let label = Text::new(crate::tl!("New name")).show(ui);
            let edit = TextField::new(crate::tl!("New name"), Bind::bound(&mut st.new_name)).limit(None).submits().show(ui);
            edit.response.labelled_by(label.id);
            if let Some(msg) = &st.error {
                Text::new(msg.to_string()).tone(Tone::Warn).show(ui);
            }
            Row::new().show(ui, |ui, _| {
                let ready = !st.selected.is_empty() && !st.new_name.trim().is_empty() && st.new_name.trim() != st.selected;
                apply = Button::new(crate::tl!("Rename")).enabled(ready).show(ui).clicked() || (ready && edit.submitted);
                close = Button::new(crate::tl!("Close")).show(ui).clicked();
            });
        },
    );
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open = false;
    }
    if *open {
        if apply {
            st.apply(app);
        }
        app.rename_dlg = Some(st);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use cadcraft_engine::Session;
    #[test]
    fn rename_with_inline_inputs_renames_block_without_opening_dialog() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let circle = app.run("circle", json!({"center": [0, 0], "radius": 1})).unwrap();
        app.run(
            "block",
            json!({
                "name": "Old",
                "base": [0, 0],
                "handles": [circle["handle"]],
                "keep": "convert"
            }),
        )
        .unwrap();

        app.cmdline("RENAME block Old New");

        assert!(app.ui.dialog.is_none());
        let drawing = app.session.doc().unwrap();
        assert!(names(drawing, "block", "Old").is_empty());
        assert_eq!(names(drawing, "block", "New"), ["New"]);
    }
    #[test]
    fn rename_dialog_uses_the_active_drawing_and_keeps_prompt_and_json_forms() {
        let mut app = CadApp::new(Session::new(), Services::default());
        for name in ["Zulu", "alpha"] {
            app.run("layer.new", json!({"name":name})).unwrap();
        }
        app.cmdline("RENAME");
        assert_eq!(app.ui.dialog.as_deref(), Some("rename"));
        let mut st = app.rename_dlg.take().unwrap();
        let circle = app.run("circle", json!({"center":[0,0], "radius":1})).unwrap();
        app.run("block", json!({"name":"Window 01","base":[0,0],"handles":[circle["handle"]],"keep":"convert"})).unwrap();
        assert_eq!(names(app.session.doc().unwrap(), st.table, "WINDOW"), ["Window 01"]);
        st.selected = "Window 01".into();
        st.new_name = "Window A".into();
        st.apply(&mut app);
        assert!(st.error.is_none());
        assert!(app.session.doc().unwrap().model.iter().any(|e| matches!(&e.kind,cadcraft_doc::EntityKind::Insert(i) if i.block == "Window A")));
        st.table = "layer";
        assert_eq!(names(app.session.doc().unwrap(), st.table, "ALP"), ["alpha"]);
        st.selected = "alpha".into();
        st.new_name = "Zulu".into();
        st.apply(&mut app);
        assert!(st.error.is_some());
        st.new_name = "Atelier".into();
        st.apply(&mut app);
        assert!(st.error.is_none());
        assert!(app.session.doc().unwrap().layer("Atelier").is_some());
        app.ui.dialog = None;
        app.cmdline("-RENAME");
        assert!(app.session.prompting());
        assert!(app.ui.dialog.is_none());
    }
}
