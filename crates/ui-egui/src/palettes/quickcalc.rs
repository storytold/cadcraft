//! The QuickCalc palette: a thin face on the engine's CAL command. Expressions, conversions and
//! variables are evaluated by `cal`; values are read from the drawing by `quickcalc.pick`, whose
//! point prompts run on the command line like any other command.

use craft::behavior::ColumnWidth;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props, Show, ShowContainer, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};
use craft::ui::sections::Section;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use egui::vec2;
use serde_json::{Value, json};

use crate::CadApp;

/// What `quickcalc.pick` writes to the command history before the value it read.
const PICKED: &str = "QuickCalc: ";
/// History entries kept.
const MAX_HISTORY: usize = 100;
/// Variables kept.
const MAX_VARS: usize = 50;
/// Bound each saved expression/result and variable name, including hand-edited preferences.
// CAL accepts expressions up to 10,000 bytes, including a variable's name on its own.
const MAX_TEXT_BYTES: usize = 10_000;
const MAX_NAME_BYTES: usize = MAX_TEXT_BYTES;
const KINDS: [(&str, &str); 4] = [("length", "Length"), ("area", "Area"), ("volume", "Volume"), ("angle", "Angle")];

#[derive(Clone, Default)]
pub(crate) struct State {
    input: String,
    /// (expression, result) newest last.
    history: Vec<(String, String)>,
    /// The last result: a number or `[x, y]`, the `ans` variable.
    ans: Option<Value>,
    error: Option<String>,
    /// Variables: name and value (a number or `[x, y]`).
    vars: Vec<(String, Value)>,
    var_name: String,
    var_expr: String,
    /// Unit tables from `cal {units: true}`: kind → [(id, symbol)].
    units: Option<Vec<(String, Vec<(String, String)>)>>,
    kind: usize,
    from: usize,
    to: usize,
    conv_value: String,
    conv_result: String,
    /// The command history length when a pick started; the pick's value follows it.
    pending: Option<usize>,
}

fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME_BYTES
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !["pi", "e", "ans"].contains(&name)
}

/// CAL variables are finite numbers or 2D points; no nested arrays or objects.
fn valid_value(value: &Value) -> bool {
    let number = |v: &Value| v.as_f64().is_some_and(f64::is_finite);
    number(value) || value.as_array().is_some_and(|a| a.len() == 2 && a.iter().all(number))
}

/// A variable's value as typed into an expression: a number, or a point as `[x,y]`.
fn var_text(v: &Value) -> String {
    match v.as_array() {
        Some(a) => format!("[{}]", a.iter().map(|c| c.as_f64().map(|c| c.to_string()).unwrap_or_default()).collect::<Vec<_>>().join(",")),
        None => v.as_f64().map(|n| n.to_string()).unwrap_or_default(),
    }
}

/// `cal`'s value or point, as a variable value.
fn result_value(r: &Value) -> Option<Value> {
    r.get("point").cloned().or_else(|| r.get("value").cloned()).filter(|v| !v.is_null())
}

impl State {
    /// Only durable calculator data: never resume an in-flight drawing pick after a restart.
    pub(crate) fn prefs(&self) -> Value {
        let history: Vec<_> = self
            .history
            .iter()
            .rev()
            .take(MAX_HISTORY)
            .filter(|(expr, result)| expr.len() <= MAX_TEXT_BYTES && result.len() <= MAX_TEXT_BYTES)
            .collect();
        let vars: Vec<_> = self.vars.iter().filter(|(name, value)| valid_name(name) && valid_value(value)).take(MAX_VARS).collect();
        json!({"history": history.into_iter().rev().collect::<Vec<_>>(), "vars": vars,
            "ans": self.ans.as_ref().filter(|v| valid_value(v))})
    }

    /// Restore bounded, independently validated entries; older preferences have no calculator.
    pub(crate) fn load_prefs(&mut self, value: &Value) {
        if !value.is_object() {
            return;
        }
        if let Some(history) = value.get("history").and_then(Value::as_array) {
            self.history = history
                .iter()
                .rev()
                .take(MAX_HISTORY)
                .filter_map(|entry| {
                    let pair = entry.as_array().filter(|a| a.len() == 2)?;
                    let expr = pair.first()?.as_str().filter(|s| s.len() <= MAX_TEXT_BYTES)?;
                    let result = pair.get(1)?.as_str().filter(|s| s.len() <= MAX_TEXT_BYTES)?;
                    Some((expr.to_string(), result.to_string()))
                })
                .collect();
            self.history.reverse();
        }
        if let Some(vars) = value.get("vars").and_then(Value::as_array) {
            self.vars.clear();
            for entry in vars {
                // Only valid entries count toward the limit.
                if self.vars.len() >= MAX_VARS {
                    break;
                }
                let Some(pair) = entry.as_array().filter(|a| a.len() == 2) else { continue };
                let Some(name) = pair.first().and_then(Value::as_str).filter(|s| s.len() <= MAX_NAME_BYTES) else { continue };
                let name = name.to_ascii_lowercase();
                let Some(value) = pair.get(1).filter(|v| valid_value(v)) else { continue };
                if valid_name(&name) {
                    self.vars.retain(|(key, _)| key != &name);
                    self.vars.push((name, value.clone()));
                }
            }
        }
        if let Some(ans) = value.get("ans") {
            self.ans = valid_value(ans).then(|| ans.clone());
        }
    }

    fn vars_json(&self) -> Value {
        let mut m = serde_json::Map::new();
        for (k, v) in &self.vars {
            m.insert(k.clone(), v.clone());
        }
        if let Some(a) = &self.ans {
            m.entry("ans").or_insert(a.clone());
        }
        Value::Object(m)
    }
    fn evaluate(&mut self, app: &mut CadApp) {
        let expr = self.input.trim().to_string();
        if expr.is_empty() {
            return;
        }
        match app.run("cal", json!({ "expr": expr, "vars": self.vars_json() })) {
            Ok(r) => {
                let text = r.get("message").and_then(Value::as_str).unwrap_or_default().to_string();
                self.ans = result_value(&r);
                self.history.push((expr, text.clone()));
                if self.history.len() > MAX_HISTORY {
                    self.history.remove(0);
                }
                self.input = text;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
    fn add_var(&mut self, app: &mut CadApp) {
        let name = self.var_name.trim().to_ascii_lowercase();
        let valid = valid_name(&name);
        if !valid {
            self.error = Some(crate::tl!("A variable name starts with a letter and has only letters, digits and _").into());
            return;
        }
        match app.run("cal", json!({ "expr": self.var_expr.trim(), "vars": self.vars_json() })) {
            Ok(r) => {
                if let Some(v) = result_value(&r) {
                    self.vars.retain(|(k, _)| *k != name);
                    if self.vars.len() < MAX_VARS {
                        self.vars.push((name, v));
                    }
                    self.var_name.clear();
                    self.var_expr.clear();
                    self.error = None;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }
    fn units(&mut self, app: &mut CadApp) -> Vec<(String, Vec<(String, String)>)> {
        if self.units.is_none() {
            let r = app.run("cal", json!({ "units": true })).unwrap_or_default();
            let tables = KINDS
                .iter()
                .map(|(kind, _)| {
                    let list = r["units"][*kind]
                        .as_array()
                        .map(|a| {
                            a.iter().filter_map(|u| Some((u.get("id")?.as_str()?.to_string(), u.get("symbol")?.as_str()?.to_string()))).collect()
                        })
                        .unwrap_or_default();
                    (kind.to_string(), list)
                })
                .collect();
            self.units = Some(tables);
            self.default_pair();
        }
        self.units.clone().unwrap_or_default()
    }
    /// A common pair of units for the chosen kind (millimetres to inches, …).
    fn default_pair(&mut self) {
        let (from, to) = match KINDS.get(self.kind).map(|k| k.0) {
            Some("length") => ("mm", "in"),
            Some("area") => ("m2", "ft2"),
            Some("volume") => ("l", "galus"),
            _ => ("deg", "rad"),
        };
        let list = self.units.as_ref().and_then(|t| t.get(self.kind)).map(|(_, l)| l.as_slice()).unwrap_or_default();
        let at = |id: &str| list.iter().position(|(u, _)| u == id).unwrap_or(0);
        (self.from, self.to) = (at(from), at(to));
    }
    fn convert(&mut self, app: &mut CadApp) {
        let tables = self.units(app);
        let Some((kind, list)) = tables.get(self.kind) else { return };
        let (Some(from), Some(to)) = (list.get(self.from), list.get(self.to)) else { return };
        let value = if self.conv_value.trim().is_empty() { "1".to_string() } else { self.conv_value.trim().to_string() };
        let p = json!({ "convert": { "type": kind, "from": from.0, "to": to.0, "value": value }, "vars": self.vars_json() });
        match app.run("cal", p) {
            Ok(r) => {
                self.conv_result = r.get("value").and_then(Value::as_f64).map(|v| v.to_string()).unwrap_or_default();
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
    /// Start reading a value from the drawing; the points are asked for on the command line.
    fn pick(&mut self, app: &mut CadApp, mode: &str) {
        self.pending = Some(app.session.log.len());
        app.start("quickcalc.pick");
        app.cmdline(mode);
    }
    /// When the pick has ended, put the value it read into the expression.
    fn collect(&mut self, app: &CadApp) {
        let Some(from) = self.pending else { return };
        if app.session.running.is_some() {
            return;
        }
        self.pending = None;
        let log = &app.session.log;
        // The history is trimmed from the front when it grows long: then look at its end only.
        let from = if from <= log.len() { from } else { log.len().saturating_sub(20) };
        let Some(v) = log.get(from..).unwrap_or_default().iter().rev().find_map(|l| l.strip_prefix(PICKED)) else { return };
        let v = v.trim();
        let text = if v.contains(',') { format!("[{v}]") } else { v.to_string() };
        if !self.input.is_empty() && !self.input.ends_with([' ', '(', ',', '+', '-', '*', '/', '^', '[']) {
            self.input.clear();
        }
        self.input.push_str(&text);
    }
}

/// Close only QuickCalc when present; otherwise restore it through the normal open path.
/// Hiding the panel leaves its expression, history and variables intact.
pub(crate) fn toggle(app: &mut CadApp) -> Result<Value, String> {
    let panel = crate::docking::Panel::QuickCalc;
    if app.ui.docking.layout().contains(&panel) {
        crate::docking::command(app, false, &json!({ "operation": "close", "panel": panel.id() }))
    } else {
        open(app)
    }
}

/// Open the palette. The first time it floats by the right edge of the drawing; afterwards it
/// returns where it was closed.
pub fn open(app: &mut CadApp) -> Result<Value, String> {
    let panel = crate::docking::Panel::QuickCalc;
    let first = !app.ui.docking.layout().contains(&panel) && !app.ui.docking.hidden().iter().any(|(p, _)| *p == panel);
    let r = crate::docking::command(app, false, &json!({ "operation": "open", "panel": panel.id() }))?;
    if !first {
        return Ok(r);
    }
    let area = app.canvas.rect.unwrap_or(egui::Rect::from_min_size(egui::pos2(220.0, 80.0), vec2(1000.0, 800.0)));
    let (w, h) = (300.0, (area.height() - 40.0).clamp(200.0, 560.0));
    let rect = [area.right() - w - 16.0, area.top() + 24.0, w, h];
    crate::docking::command(app, false, &json!({ "operation": "float", "panel": panel.id(), "rect": rect }))
}

/// The unit-conversion value row. The visible "Value" label names the numeric field (its
/// AccessKit label becomes "Value"), and the placeholder repeats the meaning instead of the
/// unexplained "1" example.
fn value_row(ui: &mut egui::Ui, value: &mut String) {
    let label = Text::new(crate::tl!("Value")).show(ui);
    let field = TextField::new(crate::tl!("Value"), Bind::bound(value))
        .limit(None)
        .placeholder(crate::tl!("Value"))
        .width_chars(13)
        .show(ui)
        .response
        .labelled_by(label.id);
    // The visible field owns the accessible name. Also expose the hint that the
    // text adapter puts on its hidden editor.
    ui.ctx().accesskit_node_builder(field.id, |node| node.set_placeholder(crate::tl!("Value")));
}

/// Quick Calculator dock body: expression entry with evaluation, variables and unit conversion.
pub fn show(app: &mut CadApp, ui: &mut egui::Ui) {
    let mut st = std::mem::take(&mut app.quickcalc);
    st.collect(app);
    egui::ScrollArea::vertical().id_salt("dock-quickcalc").auto_shrink([false, false]).show(ui, |ui| {
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        // The expression and its buttons.
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let r = TextField::new(crate::tl!("Expression"), Bind::bound(&mut st.input))
                .limit(None)
                .placeholder(crate::tl!("Expression"))
                .sizing(Sizing::FillWidth)
                .mono()
                .submits()
                .show(ui);
            if r.submitted {
                st.evaluate(app);
            }
        });
        if let Some(e) = &st.error {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                Text::new(e.to_string()).shade(Shade::Muted).role(TypeRole::Caption).show(ui);
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_space(6.0);
            if Button::new("=").show(ui).response.on_hover_text(crate::tl!("Evaluate")).clicked() {
                st.evaluate(app);
            }
            if Button::new(crate::tl!("Clear")).show(ui).clicked() {
                st.input.clear();
                st.error = None;
            }
            let has_value = !st.input.trim().is_empty();
            if Button::new(crate::tl!("Paste to Command Line")).enabled(has_value).show(ui).clicked() {
                let v = st.input.trim().trim_start_matches('[').trim_end_matches(']').to_string();
                app.cmdline(&v);
            }
        });
        // Values read from the drawing.
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            Text::new(crate::tl!("Get from the Drawing")).shade(Shade::Muted).show(ui);
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_space(6.0);
            for (mode, label) in [
                ("Point", crate::tl!("Point")),
                ("Distance", crate::tl!("Distance")),
                ("Angle", crate::tl!("Angle")),
                ("Intersection", crate::tl!("Intersection")),
            ] {
                if Button::new(label.to_string()).enabled(st.pending.is_none()).show(ui).clicked() {
                    st.pick(app, mode);
                }
            }
        });
        // History: click an entry to reuse its expression, its result with the second button.
        Section::new(crate::tl!("History")).id_salt("qc-history").show(ui, |ui, _| {
            let mut reuse = None;
            for (expr, result) in st.history.iter().rev().take(20) {
                Row::new().show(ui, |ui, _| {
                    if Button::new(expr.to_string()).size(craft::theme::ControlSize::Sm).sizing(Sizing::Content).show(ui).clicked() {
                        reuse = Some(expr.clone());
                    }
                    Text::new("=").shade(Shade::Muted).show(ui);
                    if Button::new(result.to_string()).size(craft::theme::ControlSize::Sm).sizing(Sizing::Content).show(ui).clicked() {
                        reuse = Some(if result.contains(',') { format!("[{result}]") } else { result.clone() });
                    }
                });
            }
            if let Some(e) = reuse {
                st.input = e;
            }
            if !st.history.is_empty() && Button::new(crate::tl!("Clear History")).size(craft::theme::ControlSize::Sm).show(ui).clicked() {
                st.history.clear();
            }
        });
        // Units conversion.
        Section::new(crate::tl!("Units Conversion")).id_salt("qc-units").show(ui, |ui, _| {
            let tables = st.units(app);
            Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("qc-units-grid").show(ui, |ui, _| {
                Text::new(crate::tl!("Type")).show(ui);
                let kinds = KINDS.iter().enumerate().map(|(i, (_, label))| Entry::new(i, crate::i18n::t(label))).collect::<Vec<_>>();
                let pick = crate::framework::show_palette_select(ui, "qc_kind", |ui, epoch| {
                    crate::framework::select(crate::tl!("Type"), Bind::given(st.kind), &kinds).id_salt(("qc_kind", epoch)).show(ui)
                });
                if let Some(&kind) = pick.events.committed()
                    && kind != st.kind
                {
                    st.kind = kind;
                    st.default_pair();
                    st.conv_result.clear();
                }

                let units = tables
                    .get(st.kind)
                    .into_iter()
                    .flat_map(|(_, list)| list.iter())
                    .enumerate()
                    .map(|(i, (_, sym))| Entry::new(i, sym.clone()))
                    .collect::<Vec<_>>();
                for (label, salt, sel) in [(crate::tl!("From"), "qc-from", &mut st.from), (crate::tl!("To"), "qc-to", &mut st.to)] {
                    Text::new(label).show(ui);
                    let pick = crate::framework::show_palette_select(ui, salt, |ui, epoch| {
                        crate::framework::select(label, Bind::given(*sel), &units).id_salt((salt, epoch)).show(ui)
                    });
                    if let Some(&unit) = pick.events.committed() {
                        *sel = unit;
                    }
                }
                value_row(ui, &mut st.conv_value);
            });
            // The label column can be narrower than the action, especially in a dock.
            Row::new().wrap(true).show(ui, |ui, _| {
                if Button::new(crate::tl!("Convert")).sizing(Sizing::Content).show(ui).clicked() {
                    st.convert(app);
                }
                if !st.conv_result.is_empty() {
                    let r = Button::new(st.conv_result.clone()).size(craft::theme::ControlSize::Sm).sizing(Sizing::Content).show(ui);
                    if r.clicked() {
                        st.input.push_str(&st.conv_result);
                    }
                }
            });
        });
        // Variables: click one to put its name into the expression.
        Section::new(crate::tl!("Variables")).id_salt("qc-vars").show(ui, |ui, _| {
            let mut remove = None;
            for (i, (name, v)) in st.vars.iter().enumerate() {
                Row::new().show(ui, |ui, _| {
                    if Button::new(name.to_string()).size(craft::theme::ControlSize::Sm).sizing(Sizing::Content).show(ui).clicked() {
                        st.input.push_str(name);
                    }
                    Text::new(format!("= {}", var_text(v))).role(TypeRole::Mono).shade(Shade::Muted).show(ui);
                    if Button::new("×").size(craft::theme::ControlSize::Sm).show(ui).response.on_hover_text(crate::tl!("Delete")).clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                st.vars.remove(i);
            }
            Row::new().show(ui, |ui, _| {
                TextField::new(crate::tl!("Name"), Bind::bound(&mut st.var_name)).limit(None).placeholder(crate::tl!("Name")).width_chars(6).show(ui);
                Text::new("=").show(ui);
                TextField::new(crate::tl!("Expression"), Bind::bound(&mut st.var_expr))
                    .limit(None)
                    .placeholder(crate::tl!("Expression"))
                    .width_chars(11)
                    .show(ui);
                if Button::new(crate::tl!("Add")).show(ui).clicked() {
                    st.add_var(app);
                }
            });
        });
    });
    app.quickcalc = st;
}

#[cfg(test)]
mod tests {
    use cadcraft_engine::Session;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use super::{MAX_HISTORY, MAX_TEXT_BYTES, MAX_VARS, State, value_row};
    use crate::{CadApp, Services};
    use serde_json::{Value, json};

    #[test]
    fn preferences_restore_numbers_points_history_and_ans_without_pending_input() {
        let mut app = CadApp::new(Session::default(), Services::default());
        let mut state = State { var_name: "Width".into(), var_expr: "2+3".into(), ..State::default() };
        state.add_var(&mut app);
        state.var_name = "origin".into();
        state.var_expr = "[3,4]".into();
        state.add_var(&mut app);
        state.input = "origin*width".into();
        state.evaluate(&mut app);
        state.pending = Some(123);
        state.error = Some("transient error".into());
        app.quickcalc = state;

        let mut restarted = CadApp::new(Session::default(), Services::default());
        let drawing = restarted.session.doc().unwrap().clone();
        restarted.load_prefs(&app.prefs_json());
        let mut state = std::mem::take(&mut restarted.quickcalc);
        assert_eq!(state.history, [("origin*width".into(), "15,20".into())]);
        assert_eq!(state.vars, [("width".into(), json!(5.0)), ("origin".into(), json!([3.0, 4.0]))]);
        assert_eq!(state.ans, Some(json!([15.0, 20.0])));
        assert!(state.pending.is_none());
        assert!(state.error.is_none());
        assert!(state.input.is_empty());
        state.input = "ans+origin".into();
        state.evaluate(&mut restarted);
        assert_eq!(state.ans, Some(json!([18.0, 24.0])));
        assert_eq!(restarted.session.doc().unwrap(), &drawing);
        assert!(restarted.session.running.is_none());
    }

    #[test]
    fn malformed_entries_do_not_hide_valid_calculator_data_or_other_preferences() {
        let mut app = CadApp::new(Session::default(), Services::default());
        app.load_prefs(
            &json!({"theme": "light", "quickcalc": {
                "history": [null, ["bad"], [false, 3], ["2+3", "5"]],
                "vars": [["PI", 3], ["1bad", 5], ["nested", [[1,2],3]], ["bad", [1,2,3]],
                    ["object", {"x":1}], ["WIDTH", 4], ["width", 5], ["origin", [3,4]]],
                "ans": "NaN"
            }})
            .to_string(),
        );
        assert_eq!(app.ui.theme.as_str(), "light");
        assert_eq!(app.quickcalc.history, [("2+3".into(), "5".into())]);
        assert_eq!(app.quickcalc.vars, [("width".into(), json!(5)), ("origin".into(), json!([3, 4]))]);
        assert!(app.quickcalc.ans.is_none());
        let saved = app.prefs_json();
        for malformed in ["not JSON", "{}", r#"{"quickcalc":null}"#, r#"{"quickcalc":{"vars":false,"history":0}}"#] {
            app.load_prefs(malformed);
            assert_eq!(app.prefs_json(), saved);
        }
    }

    #[test]
    fn stored_calculator_data_is_bounded_and_cleared_data_stays_cleared() {
        let mut state = State::default();
        let history: Vec<_> = (0..MAX_HISTORY + 10).map(|i| json!([i.to_string(), i.to_string()])).collect();
        let vars: Vec<_> = (0..MAX_VARS + 10).map(|i| json!([format!("v{i}"), i])).collect();
        state.load_prefs(&json!({"history": history, "vars": vars, "ans": 5}));
        assert_eq!(state.history.len(), MAX_HISTORY);
        assert_eq!(state.history.first().unwrap().0, "10");
        assert_eq!(state.history.last().unwrap().0, (MAX_HISTORY + 9).to_string());
        assert_eq!(state.vars.len(), MAX_VARS);
        let oversized = "x".repeat(MAX_TEXT_BYTES + 1);
        state.load_prefs(&json!({"history": [[oversized, "1"]], "vars": [[oversized, 1]]}));
        assert!(state.history.is_empty());
        assert!(state.vars.is_empty());
        let mut restored = State { history: vec![("old".into(), "1".into())], vars: vec![("old".into(), json!(1))], ..State::default() };
        restored.load_prefs(&state.prefs());
        assert!(restored.history.is_empty());
        assert!(restored.vars.is_empty());
        assert_eq!(restored.ans, Some(json!(5)));
        // An invalid answer is discarded rather than reused as a calculator value.
        restored.load_prefs(&json!({"ans": [1, null]}));
        assert_eq!(restored.ans, None);
        assert_eq!(restored.prefs()["ans"], Value::Null);
    }

    /// The conversion value field is named by its visible label under bundled fonts only, so a
    /// system face cannot hide a missing glyph and a bare "1" placeholder cannot pass as a name.
    #[test]
    fn value_field_is_named_by_its_visible_label() {
        let mut harness =
            Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(320.0, 80.0)).build_ui(|ui| {
                let mut value = String::new();
                value_row(ui, &mut value);
            });
        harness.run();
        let field = harness.get_by_role_and_label(Role::TextInput, "Value");
        assert!(field.accesskit_node().labelled_by().next().is_some(), "named by the visible Value label");
        assert_eq!(field.accesskit_node().placeholder(), Some("Value"));
        assert!(harness.unnamed_widgets().is_empty(), "unnamed controls: {:?}", harness.unnamed_widgets());
    }
}
