//! The Options dialog's All settings tab: every setting the OPTIONS JSON form reports, one row
//! each, edited in place, and the whole document as editable JSON. Changes go through the same
//! `options` call as the other tabs, so the values are checked as everywhere else; a refused value
//! is shown here and nothing changes.

use egui::RichText;
use serde_json::{Map, Value};

use crate::CadApp;
use crate::theme::Tokens;

/// The last refused change, kept until a change is accepted (egui temp data).
pub(super) const ERROR: &str = "cc_options_advanced_error";
const FILTER: &str = "cc_options_advanced_filter";
const JSON_TEXT: &str = "cc_options_advanced_json";
const JSON_OPEN: &str = "cc_options_advanced_json_open";
const JSON_PENDING: &str = "cc_options_advanced_json_pending";
const JSON_BASELINE: &str = "cc_options_advanced_json_baseline";

/// The report the retained JSON edits, rather than a later live report. A drawing or style
/// switch invalidates the draft so its document-specific values cannot reach another style.
#[derive(Clone)]
struct JsonBaseline {
    origin: (Option<u64>, Option<String>),
    report: Map<String, Value>,
    interface: Map<String, Value>,
}

/// The compact text of a value for its edit field.
fn compact(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// What the text of an edit field means for a setting whose value is `old`: a string stays a
/// string, a number or boolean is read as one, an array or object as JSON; `null` takes whatever
/// JSON the text is, else the text. `Err` is the reason it is refused.
pub(super) fn parse_edit(old: &Value, text: &str) -> Result<Value, String> {
    let t = text.trim();
    match old {
        Value::String(_) => Ok(Value::String(text.to_string())),
        Value::Bool(_) => match t.to_ascii_lowercase().as_str() {
            "true" | "1" | "on" | "yes" => Ok(Value::Bool(true)),
            "false" | "0" | "off" | "no" => Ok(Value::Bool(false)),
            _ => Err("expected true or false".into()),
        },
        // Whole numbers keep their precision (a large u64 too); a fraction is read as a finite
        // f64, and inf, NaN or an overflow is refused rather than sent as null.
        Value::Number(n) if n.is_i64() || n.is_u64() => t
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| t.parse::<u64>().map(Value::from))
            .ok()
            .or_else(|| t.parse::<f64>().ok().filter(|x| x.is_finite()).map(Value::from))
            .ok_or_else(|| "expected a number".to_string()),
        Value::Number(_) => t.parse::<f64>().ok().filter(|x| x.is_finite()).map(Value::from).ok_or_else(|| "expected a number".to_string()),
        Value::Array(_) | Value::Object(_) => serde_json::from_str(t).map_err(|e| format!("not valid JSON: {e}")),
        Value::Null => {
            if t.is_empty() {
                Ok(Value::Null)
            } else {
                Ok(serde_json::from_str(t).unwrap_or_else(|_| Value::String(text.to_string())))
            }
        }
    }
}

/// The settings of `new` that differ from `old` (an object each): what an edited document changes.
pub(super) fn changed(old: &Map<String, Value>, new: &Map<String, Value>) -> Map<String, Value> {
    new.iter().filter(|(k, v)| old.get(*k) != Some(*v)).filter_map(|(k, v)| Some((k.clone(), edit_of(k, old.get(k), v)?))).collect()
}

/// What an edit of `key` from `old` to `new` sends. `dimStyle` sets the fields it names on the
/// current dimension style and keeps them for new drawings, so only the fields that changed go:
/// the whole reported style would overwrite the saved defaults of fields the user did not touch.
/// `None` when no field of it changed. Every other setting is sent as edited, an empty object
/// too (`dimDefaults: {}` forgets the defaults for new drawings).
fn edit_of(key: &str, old: Option<&Value>, new: &Value) -> Option<Value> {
    match (key, old, new) {
        ("dimStyle", Some(Value::Object(old)), Value::Object(new)) => {
            let fields: Map<String, Value> = new.iter().filter(|(k, v)| old.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
            (!fields.is_empty()).then_some(Value::Object(fields))
        }
        _ => Some(new.clone()),
    }
}

/// What a JSON document `new` changes: settings (`report` keys) and interface state (`interface`
/// keys), or the first unknown key. Read-only language fields from a reply carry no edit.
pub(super) fn split_edits(
    report: &Map<String, Value>,
    interface: &Map<String, Value>,
    new: &Map<String, Value>,
) -> Result<(Map<String, Value>, Map<String, Value>), String> {
    if let Some(key) = new.keys().find(|k| !report.contains_key(*k) && !interface.contains_key(*k) && !super::is_language_report_key(k)) {
        return Err(key.clone());
    }
    let mut diff = changed(report, new);
    diff.retain(|k, _| report.contains_key(k));
    let mut ui_diff = changed(interface, new);
    ui_diff.retain(|k, _| interface.contains_key(k));
    Ok((diff, ui_diff))
}

/// A row's retained text and the value it was started from, so a later live change is not
/// mistaken for an edit.
#[derive(Clone)]
struct RowDraft {
    text: String,
    original: Value,
}

/// A text field that commits when it loses focus or on Enter; `Some(draft)` on a change.
fn commit_text(ui: &mut egui::Ui, id: egui::Id, current: &Value, width: f32, label: egui::Id) -> Option<RowDraft> {
    let mut draft = ui.data(|d| d.get_temp::<RowDraft>(id)).unwrap_or_else(|| RowDraft { text: compact(current), original: current.clone() });
    let r = ui.add(egui::TextEdit::singleline(&mut draft.text).desired_width(width)).labelled_by(label);
    if r.changed() || r.gained_focus() {
        ui.data_mut(|d| d.insert_temp(id, draft.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<RowDraft>(id));
        if draft.text != compact(&draft.original) {
            return Some(draft);
        }
    }
    None
}

/// Show `text` above the All settings rows until the next edit (`None` clears it): a refused value
/// or JSON document says why.
fn set_error(ui: &egui::Ui, text: Option<String>) {
    let id = egui::Id::unique(ERROR);
    ui.data_mut(|d| {
        match text {
            Some(t) => {
                d.insert_temp(id, t);
            }
            None => d.remove::<String>(id),
        };
    });
}

/// Interface state fields the All settings tab leaves alone: the open dialog and the panel layout
/// (their own commands and dialogs change them).
const INTERFACE_SKIPPED: [&str; 2] = ["dialog", "docking"];

/// The interface state (`ui.set` fields) that the options JSON form does not report already.
fn interface_state(app: &CadApp, report: &Map<String, Value>) -> Map<String, Value> {
    match serde_json::to_value(&app.ui) {
        Ok(Value::Object(m)) => m.into_iter().filter(|(k, _)| !report.contains_key(k) && !INTERFACE_SKIPPED.contains(&k.as_str())).collect(),
        _ => Map::new(),
    }
}

/// Whether the All settings tab shows only the settings that match its filter.
pub(super) fn is_filtered(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<String>(egui::Id::unique(FILTER))).is_some_and(|f| !f.trim().is_empty())
}

/// `edits` go through the `options` call; `ui_edits` through [`CadApp::set_ui_state`].
pub(super) fn advanced(app: &CadApp, ui: &mut egui::Ui, edits: &mut Map<String, Value>, ui_edits: &mut Map<String, Value>) {
    let t = Tokens::get();
    let report = match super::report(app) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Some(e) = ui.data(|d| d.get_temp::<String>(egui::Id::unique(ERROR))) {
        ui.label(RichText::new(e).color(egui::Color32::from_rgb(0xe0, 0x5a, 0x4a)));
    }
    let mut filter = ui.data(|d| d.get_temp::<String>(egui::Id::unique(FILTER))).unwrap_or_default();
    ui.horizontal(|ui| {
        let label = ui.label(crate::tl!("Filter"));
        if ui.add(egui::TextEdit::singleline(&mut filter).desired_width(180.0)).labelled_by(label.id).changed() {
            ui.data_mut(|d| d.insert_temp(egui::Id::unique(FILTER), filter.clone()));
        }
        ui.label(RichText::new(crate::tf!("{n} settings", n = report.len() + interface_state(app, &report).len())).small().color(t.text_dim));
    });
    let needle = filter.trim().to_ascii_lowercase();
    let interface = interface_state(app, &report);
    let origin = (app.session.state().ok().map(|s| s.uid), super::current_dim_style_name(app));
    ui.add_space(4.0);
    ui.push_id(("options_rows", &origin), |ui| {
        egui::ScrollArea::vertical().id_salt("options_advanced").max_height(250.0).auto_shrink([false, true]).show(ui, |ui| {
            super::dialog::grid(ui, "options_advanced_grid", |ui| {
                for (key, value) in &report {
                    if !needle.is_empty() && !key.to_ascii_lowercase().contains(&needle) {
                        continue;
                    }
                    let label = ui.label(RichText::new(key).monospace());
                    row(ui, key, label.id, value, edits);
                    ui.end_row();
                }
                let shown: Vec<_> = interface.iter().filter(|(k, _)| needle.is_empty() || k.to_ascii_lowercase().contains(&needle)).collect();
                if !shown.is_empty() {
                    ui.label(RichText::new(crate::tl!("Interface state")).strong());
                    ui.label(RichText::new(crate::tl!("Panels, toolbars and recent files")).small().color(t.text_dim));
                    ui.end_row();
                    for (key, value) in shown {
                        let label = ui.label(RichText::new(key).monospace());
                        row(ui, key, label.id, value, ui_edits);
                        ui.end_row();
                    }
                }
            });
        });
        ui.add_space(4.0);
    });
    json_editor(ui, origin, &report, &interface, edits, ui_edits);
}

/// One setting's editor, named by its row's `label` for screen readers: a check box for a
/// boolean, a number field for a number, else a text field.
fn row(ui: &mut egui::Ui, key: &str, label: egui::Id, value: &Value, edits: &mut Map<String, Value>) {
    match value {
        Value::Bool(b) => {
            let mut on = *b;
            if ui.checkbox(&mut on, "").labelled_by(label).changed() {
                edits.insert(key.into(), Value::Bool(on));
            }
        }
        Value::Number(n) if n.is_i64() || n.is_u64() => {
            let mut x = n.as_i64().unwrap_or(0);
            if ui.add(egui::DragValue::new(&mut x).speed(1.0)).labelled_by(label).changed() {
                edits.insert(key.into(), Value::from(x));
            }
        }
        Value::Number(n) => {
            let mut x = n.as_f64().unwrap_or(0.0);
            if ui.add(egui::DragValue::new(&mut x).speed(0.05).max_decimals(6)).labelled_by(label).changed() {
                edits.insert(key.into(), Value::from(x));
            }
        }
        other => {
            let id = ui.make_persistent_id(("cc_options_advanced_text", key));
            if let Some(draft) = commit_text(ui, id, other, 290.0, label) {
                match parse_edit(&draft.original, &draft.text) {
                    Ok(v) => {
                        if let Some(v) = edit_of(key, Some(&draft.original), &v) {
                            edits.insert(key.into(), v);
                        }
                    }
                    Err(e) => set_error(ui, Some(format!("{key}: {e}"))),
                }
            }
        }
    }
}

/// The whole document as JSON to edit, settings and interface state: Apply sends what changed
/// through `options` (settings) or `ui_edits` (interface state); an unknown key changes nothing.
fn json_editor(
    ui: &mut egui::Ui,
    origin: (Option<u64>, Option<String>),
    report: &Map<String, Value>,
    interface: &Map<String, Value>,
    edits: &mut Map<String, Value>,
    ui_edits: &mut Map<String, Value>,
) {
    let open_id = egui::Id::unique(JSON_OPEN);
    let text_id = egui::Id::unique(JSON_TEXT);
    let baseline_id = egui::Id::unique(JSON_BASELINE);
    let baseline = ui.data(|d| d.get_temp::<JsonBaseline>(baseline_id));
    if baseline.as_ref().is_some_and(|b| b.origin != origin) {
        ui.data_mut(|d| d.remove::<String>(text_id));
        set_error(ui, None);
    }
    let baseline = baseline.filter(|b| b.origin == origin && ui.data(|d| d.get_temp::<String>(text_id)).is_some()).unwrap_or_else(|| JsonBaseline {
        origin,
        report: report.clone(),
        interface: interface.clone(),
    });
    ui.data_mut(|d| d.insert_temp(baseline_id, baseline.clone()));
    let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let r = egui::CollapsingHeader::new(crate::tl!("Edit as JSON")).id_salt("options_advanced_json").default_open(open).show(ui, |ui| {
        let pretty = || {
            let mut all = report.clone();
            all.extend(interface.clone());
            serde_json::to_string_pretty(&Value::Object(all)).unwrap_or_default()
        };
        let mut text = ui.data(|d| d.get_temp::<String>(text_id)).unwrap_or_else(pretty);
        let edit = egui::TextEdit::multiline(&mut text).code_editor().desired_rows(6).desired_width(f32::INFINITY);
        // A full report has hundreds of lines. Keep the error and Apply controls on screen.
        egui::ScrollArea::vertical().id_salt("options_advanced_json_text").max_height(160.0).auto_shrink([false, true]).show(ui, |ui| ui.add(edit));
        // The text and its baseline stay a pair until Apply or Reload, so retain the text even unedited.
        ui.data_mut(|d| d.insert_temp(text_id, text.clone()));
        ui.horizontal(|ui| {
            if ui.button(crate::tl!("Apply")).clicked() {
                match serde_json::from_str::<Value>(&text) {
                    Ok(Value::Object(new)) => match split_edits(&baseline.report, &baseline.interface, &new) {
                        Ok((diff, ui_diff)) => {
                            set_error(ui, None);
                            ui.data_mut(|d| d.insert_temp(egui::Id::unique(JSON_PENDING), new));
                            edits.extend(diff);
                            ui_edits.extend(ui_diff);
                            // Semantic validation happens after drawing the dialog. Preserve the
                            // submitted text so refused values can be corrected; Reload refreshes it.
                            ui.data_mut(|d| d.insert_temp(text_id, text.clone()));
                        }
                        Err(key) => set_error(ui, Some(format!("{}: {key}", crate::tl!("Unknown setting")))),
                    },
                    Ok(_) => set_error(ui, Some(crate::tl!("The settings must be a JSON object.").to_string())),
                    Err(e) => set_error(ui, Some(format!("{}: {e}", crate::tl!("Not valid JSON")))),
                }
            }
            if ui.button(crate::tl!("Reload")).clicked() {
                ui.data_mut(|d| {
                    d.remove::<String>(text_id);
                    d.remove::<JsonBaseline>(baseline_id);
                });
                set_error(ui, None);
            }
            if ui.button(crate::tl!("Copy as JSON")).clicked() {
                ui.ctx().copy_text(pretty());
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(open_id, r.openness > 0.5));
}

/// Advance each accepted part of a submitted draft, retaining refused text for correction.
pub(super) fn finish_apply(ctx: &egui::Context, settings_ok: bool, interface_ok: bool) {
    ctx.data_mut(|d| {
        let Some(new) = d.get_temp::<Map<String, Value>>(egui::Id::unique(JSON_PENDING)) else { return };
        d.remove::<Map<String, Value>>(egui::Id::unique(JSON_PENDING));
        let id = egui::Id::unique(JSON_BASELINE);
        if let Some(mut baseline) = d.get_temp::<JsonBaseline>(id) {
            for (values, accepted) in [(&mut baseline.report, settings_ok), (&mut baseline.interface, interface_ok)] {
                if accepted {
                    for (key, value) in values.iter_mut() {
                        if let Some(submitted) = new.get(key) {
                            *value = submitted.clone();
                        }
                    }
                }
            }
            d.insert_temp(id, baseline);
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A text field's edit becomes the same kind of JSON value as the setting it edits (bool,
    /// number, list), or an error the tab shows.
    #[test]
    fn edited_text_is_read_as_the_kind_of_value_it_replaces() {
        assert_eq!(parse_edit(&json!("dark"), "light"), Ok(json!("light")));
        assert_eq!(parse_edit(&json!("a"), " spaced "), Ok(json!(" spaced ")), "a string is kept as typed");
        assert_eq!(parse_edit(&json!(true), "OFF"), Ok(json!(false)));
        assert!(parse_edit(&json!(true), "maybe").is_err());
        assert_eq!(parse_edit(&json!(7), "12"), Ok(json!(12)));
        assert_eq!(parse_edit(&json!(7), "1.5"), Ok(json!(1.5)), "the engine decides whether a whole number is needed");
        assert!(parse_edit(&json!(7), "x").is_err());
        // Not a number at all, rather than null (review of #2166), and a whole number beyond i64
        // keeps its precision.
        for t in ["inf", "NaN", "-inf", "1e1000"] {
            assert!(parse_edit(&json!(7), t).is_err(), "{t}");
        }
        assert_eq!(parse_edit(&json!(7), "18446744073709551615"), Ok(json!(u64::MAX)));
        assert_eq!(parse_edit(&json!(0.5), "2"), Ok(json!(2.0)));
        assert!(parse_edit(&json!(0.5), "NaN").is_err() && parse_edit(&json!(0.5), "inf").is_err());
        assert_eq!(parse_edit(&json!([1.0, 1.0]), "[2, 3]"), Ok(json!([2, 3])));
        assert!(parse_edit(&json!([1.0, 1.0]), "[2,").is_err());
        assert_eq!(parse_edit(&Value::Null, ""), Ok(Value::Null), "empty means the default");
        assert_eq!(parse_edit(&Value::Null, "#ff0000"), Ok(json!("#ff0000")));
        assert_eq!(parse_edit(&Value::Null, "12"), Ok(json!(12)));
    }

    /// Apply sends only what changed, so an unedited document re-sets nothing.
    #[test]
    fn only_the_settings_that_differ_are_sent() {
        let old = json!({ "a": 1, "b": "x", "c": null }).as_object().cloned().unwrap_or_default();
        let new = json!({ "a": 1, "b": "y", "c": null, "d": true }).as_object().cloned().unwrap_or_default();
        assert_eq!(Value::Object(changed(&old, &new)), json!({ "b": "y", "d": true }));
        assert!(changed(&old, &old).is_empty());
    }

    /// An edit of the current dimension style sends only the fields that changed, so the saved
    /// defaults of the others (`dimDefaults`) stay as they were; other objects go whole.
    #[test]
    fn a_dim_style_edit_sends_only_the_changed_fields() {
        let map = |v: Value| v.as_object().cloned().unwrap_or_default();
        let old = map(json!({ "dimStyle": { "DIMDEC": 2, "DIMTXT": 2.5 }, "other": { "a": 1, "b": 2 } }));
        let new = map(json!({ "dimStyle": { "DIMDEC": 2, "DIMTXT": 3.5 }, "other": { "a": 1, "b": 3 } }));
        assert_eq!(Value::Object(changed(&old, &new)), json!({ "dimStyle": { "DIMTXT": 3.5 }, "other": { "a": 1, "b": 3 } }));
        assert_eq!(edit_of("dimStyle", old.get("dimStyle"), &json!({ "DIMDEC": 2, "DIMTXT": 2.5 })), None, "nothing changed");
        // Emptying dimDefaults forgets the defaults for new drawings: that edit goes.
        let old = map(json!({ "dimDefaults": { "DIMDEC": 7 } }));
        let new = map(json!({ "dimDefaults": {} }));
        assert_eq!(Value::Object(changed(&old, &new)), json!({ "dimDefaults": {} }));
        assert_eq!(edit_of("dimDefaults", old.get("dimDefaults"), &json!({})), Some(json!({})));
    }

    /// Settings go to `options`, interface keys to `set_ui_state`, and a key that is neither
    /// changes nothing.
    #[test]
    fn the_json_document_routes_settings_and_interface_state_and_refuses_unknown_keys() {
        let map = |v: Value| v.as_object().cloned().unwrap_or_default();
        let report = map(json!({ "a": 1, "b": "x" }));
        let interface = map(json!({ "showToolbar": true }));
        let (settings, ui) = split_edits(&report, &interface, &map(json!({ "a": 2, "b": "x", "showToolbar": false }))).unwrap();
        assert_eq!((Value::Object(settings), Value::Object(ui)), (json!({ "a": 2 }), json!({ "showToolbar": false })));
        assert_eq!(split_edits(&report, &interface, &map(json!({ "nope": 1 }))), Err("nope".to_string()));
    }
}
