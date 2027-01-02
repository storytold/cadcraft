//! The Multiline Style Manager (MLSTYLE): the drawing's multiline styles with a preview, Set
//! Current, New, Modify, Rename and Delete. New and Modify edit a copy of the style (its elements,
//! fill, joints and caps), which OK writes with one `mlstyle` command, so it is one undo step.

use std::hash::{Hash, Hasher};

use cadcraft_color::Color;
use cadcraft_doc::{Drawing, MAX_MLINE_ELEMENTS, MLineCaps, MLineElement, MLineStyle, STANDARD_MLINE_STYLE};
use cadcraft_engine::cmd::{mline_style_in_use, usable_mline_style_name};
use craft::behavior::overlay::MinWidth;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::popover::Popover;
use craft::ui::primitives::HAlign;
use egui::{RichText, vec2};
use serde_json::{Map, Value, json};

use crate::CadApp;
use crate::theme::Tokens;

const STATE: &str = "mlstyle_manager";
/// The range of a cap's angle, in degrees.
const CAP_ANGLES: std::ops::RangeInclusive<f64> = 10.0..=170.0;

#[derive(Clone, Default)]
struct State {
    /// The style chosen in the list.
    selected: String,
    page: Page,
    /// OK was clicked: the style the list chooses once the command succeeds.
    after_ok: Option<String>,
    /// Why the last command or typed value was refused.
    error: Option<String>,
    /// The field lost focus on a pointer press and refused the edit.
    refused_on_press: bool,
    /// The drawing the pages were opened on ([`cadcraft_engine::DocState::uid`]).
    doc: u64,
}

#[derive(Clone, Default)]
enum Page {
    #[default]
    List,
    Rename {
        from: String,
        to: String,
    },
    Edit(Box<Edit>),
}

/// A style being modified or created.
#[derive(Clone)]
struct Edit {
    /// The style it started from, and as edited.
    original: MLineStyle,
    style: MLineStyle,
    create: bool,
    /// Multilines use it, so only its description can change.
    in_use: bool,
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> super::Action {
    let Ok(d) = app.session.doc() else {
        super::no_drawing(ctx, crate::tl!("Multiline Style Manager"), open);
        return None;
    };
    let mut st: State = super::temp(ctx, STATE).unwrap_or_default();
    // A page left open while another drawing became active is cancelled: its values are the first
    // drawing's, and OK would write them into this one.
    let uid = app.session.state().map_or(0, |s| s.uid);
    if st.doc != uid {
        st = State { doc: uid, ..State::default() };
    }
    let styles = styles(d);
    let current = d.current_mline_style().name;
    if !styles.iter().any(|s| s.name == st.selected) {
        st.selected.clone_from(&current);
    }
    let title = match &st.page {
        Page::List | Page::Rename { .. } => crate::tl!("Multiline Style Manager").to_string(),
        Page::Edit(e) if e.create => crate::tl!("New Multiline Style").to_string(),
        Page::Edit(e) => crate::tf!("Modify Multiline Style: {style}", style = e.style.name),
    };
    let mut action = None;
    egui::Window::new(title).id(egui::Id::unique(STATE)).open(open).default_width(560.0).resizable(false).collapsible(false).show(ctx, |ui| {
        let mut page = std::mem::take(&mut st.page);
        let next = match &mut page {
            Page::Edit(e) => edit_page(ui, d, e, &mut st, &mut action),
            _ => list_page(ui, d, &styles, &current, &mut page, &mut st, &mut action),
        };
        st.page = next.unwrap_or(page);
    });
    // The command line repeats a refusal; the page stays open with every edit and says it too.
    let ok = match action {
        Some(p) => match app.run("mlstyle", p) {
            Ok(_) => {
                st.error = None;
                true
            }
            Err(e) => {
                st.error = Some(e);
                false
            }
        },
        None => true,
    };
    if let Some(name) = st.after_ok.take()
        && ok
    {
        st.selected = name;
        st.page = Page::List;
        st.error = None;
    }
    // Closed, it opens on the list next time, not on a page left open.
    super::set_temp(ctx, STATE, if *open { st } else { State::default() });
    None
}

/// The drawing's styles, with STANDARD when the file came without it.
fn styles(d: &Drawing) -> Vec<MLineStyle> {
    let mut out = d.mline_styles.clone();
    if d.mline_style(STANDARD_MLINE_STYLE).is_none() {
        out.insert(0, MLineStyle::default());
    }
    out
}

/// The list of styles, the chosen one's preview and the buttons; returns the page to go to.
fn list_page(
    ui: &mut egui::Ui,
    d: &Drawing,
    styles: &[MLineStyle],
    current: &str,
    page: &mut Page,
    st: &mut State,
    action: &mut Option<Value>,
) -> Option<Page> {
    let t = Tokens::get();
    let mut next = None;
    ui.label(RichText::new(crate::tf!("Current multiline style: {style}", style = current)).color(t.text_dim));
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(170.0);
            ui.label(RichText::new(crate::tl!("Styles")).strong());
            egui::Frame::group(ui.style()).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("mlstyle_list").max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                    for s in styles {
                        let mut label = RichText::new(&s.name);
                        if s.name.eq_ignore_ascii_case(current) {
                            label = label.strong();
                        }
                        if ui.selectable_label(st.selected == s.name, label).clicked() {
                            st.selected.clone_from(&s.name);
                            st.error = None;
                            next = Some(Page::List);
                        }
                    }
                });
            });
            if let Page::Rename { from, to } = page {
                next = rename_row(ui, d, from, to, st, action).or(next.take());
            }
        });
        let Some(chosen) = styles.iter().find(|s| s.name == st.selected) else { return };
        ui.vertical(|ui| {
            ui.set_width(250.0);
            ui.label(RichText::new(crate::tf!("Preview of: {style}", style = chosen.name)).strong());
            preview(ui, d, chosen, vec2(250.0, 160.0));
            ui.label(RichText::new(crate::tl!("Description")).strong());
            ui.label(&chosen.description);
        });
        ui.vertical(|ui| {
            // One least size for the column, with the labels at its reading start; a longer label is wider.
            let button = |ui: &mut egui::Ui, on: bool, label: &str| {
                let mut button = Button::new(label.to_owned()).align(HAlign::Start).enabled(on);
                let width = button.measure_in(ui, craft::behavior::Proposal::Ideal).x.max(110.0);
                let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), egui::Sense::hover());
                button.show_at(ui, rect).clicked()
            };
            let is_current = chosen.name.eq_ignore_ascii_case(current);
            let standard = chosen.name.eq_ignore_ascii_case(STANDARD_MLINE_STYLE);
            if button(ui, !is_current, crate::tl!("Set Current")) {
                *action = Some(json!({ "name": chosen.name }));
            }
            if button(ui, true, crate::tl!("New...")) {
                let style = MLineStyle { name: new_name(d, &chosen.name), ..chosen.clone() };
                next = Some(Page::Edit(Box::new(Edit { original: chosen.clone(), style, create: true, in_use: false })));
            }
            if button(ui, true, crate::tl!("Modify...")) {
                let in_use = mline_style_in_use(d, &chosen.name);
                next = Some(Page::Edit(Box::new(Edit { original: chosen.clone(), style: chosen.clone(), create: false, in_use })));
            }
            if button(ui, !standard, crate::tl!("Rename")) {
                next = Some(Page::Rename { from: chosen.name.clone(), to: chosen.name.clone() });
            }
            if button(ui, !standard && !is_current, crate::tl!("Delete")) {
                *action = Some(json!({ "delete": chosen.name }));
                // A rename left open may be of this style.
                next = Some(Page::List);
            }
        });
    });
    error(ui, st);
    if next.is_some() {
        st.error = None;
    }
    next
}

fn rename_row(ui: &mut egui::Ui, d: &Drawing, from: &str, to: &mut String, st: &mut State, action: &mut Option<Value>) -> Option<Page> {
    let mut next = None;
    let refused = name_refused(d, to, Some(from));
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(to).desired_width(100.0)).accessible_name(crate::tl!("Name"));
        let name = to.trim();
        let usable = !name.is_empty() && refused.is_none();
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if Button::new(crate::tl!("OK")).enabled(usable).show(ui).clicked() || enter && usable {
            if name == from {
                next = Some(Page::List);
            } else {
                *action = Some(json!({ "name": from, "rename": name }));
                st.after_ok = Some(name.to_string());
            }
        }
    });
    if let Some(why) = refused {
        notice(ui, why, Tokens::get().text_dim);
    }
    next
}

/// Why a style can't be called `name`; `from` is the name of the one being renamed. An empty name
/// is refused without a word.
fn name_refused(d: &Drawing, name: &str, from: Option<&str>) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty() || from == Some(name) {
        None
    } else if !usable_mline_style_name(name) {
        Some(crate::tl!("A name has up to 31 characters and none of < > / \\ \" : ; ? * | , = `"))
    } else if listed(d, name) && !from.is_some_and(|f| f.eq_ignore_ascii_case(name)) {
        Some(crate::tl!("A multiline style with this name already exists."))
    } else {
        None
    }
}

/// Whether the list has a style called `name`: STANDARD always, also when the file came without it.
fn listed(d: &Drawing, name: &str) -> bool {
    name.eq_ignore_ascii_case(STANDARD_MLINE_STYLE) || d.mline_style(name).is_some()
}

/// "Copy of <style>", numbered when that is taken, cut to the 31 characters a name can have and
/// without those it can't (a style read from a file may have them).
fn new_name(d: &Drawing, base: &str) -> String {
    let base: String = base.chars().filter(|c| usable_mline_style_name(&format!("a{c}a"))).collect();
    let name = |i: usize| {
        let end = if i == 1 { String::new() } else { format!(" ({i})") };
        let start: String = format!("Copy of {base}").chars().take(31 - end.len()).collect();
        start.trim_end().to_string() + &end
    };
    (1..1000).map(name).find(|n| !listed(d, n)).unwrap_or_default()
}

/// The fields of the style being modified or created, beside its preview; returns the page to go to.
fn edit_page(ui: &mut egui::Ui, d: &Drawing, e: &mut Edit, st: &mut State, action: &mut Option<Value>) -> Option<Page> {
    let mut usable = true;
    egui::Grid::new("mlstyle_name").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
        if e.create {
            let label = ui.label(crate::tl!("Name"));
            ui.add(egui::TextEdit::singleline(&mut e.style.name).desired_width(240.0)).labelled_by(label.id);
            ui.end_row();
        }
        let label = ui.label(crate::tl!("Description"));
        ui.add(egui::TextEdit::singleline(&mut e.style.description).char_limit(255).desired_width(240.0)).labelled_by(label.id);
        ui.end_row();
    });
    if e.create {
        let refused = name_refused(d, &e.style.name, None);
        usable = !e.style.name.trim().is_empty() && refused.is_none();
        if let Some(why) = refused {
            notice(ui, why, Tokens::get().text_dim);
        }
    }
    if e.in_use {
        ui.label(
            RichText::new(crate::tl!("Multilines use this style, so only its description can change. New makes a copy to edit."))
                .color(Tokens::get().text_dim),
        );
    }
    crate::dialogs::rule(ui);
    let mut typed: Typed = None;
    ui.add_enabled_ui(!e.in_use, |ui| {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| elements(ui, d, &mut e.style, &mut typed));
            ui.add_space(8.0);
            ui.vertical(|ui| {
                preview(ui, d, &e.style, vec2(240.0, 150.0));
                fill(ui, &mut e.style);
                Checkbox::new(Bind::bound(&mut e.style.joints)).label(crate::tl!("Display joints")).show(ui);
                caps(ui, &mut e.style, &mut typed);
            });
        });
    });
    crate::dialogs::rule(ui);
    // A click on OK also leaves the field being typed in: a value refused then keeps the page open.
    let refused = matches!(typed, Some(Err(_))) || st.refused_on_press;
    st.refused_on_press = refused && ui.input(|i| i.pointer.primary_down());
    if let Some(r) = typed {
        st.error = r.err();
    }
    error(ui, st);
    let mut next = None;
    ui.horizontal(|ui| {
        if Button::new(crate::tl!("OK")).enabled(usable).show(ui).clicked() && !refused {
            // The style may have changed since the page opened (Undo, the automation interface): one
            // renamed or deleted would be made again from the few values edited here.
            if e.create || styles(d).contains(&e.original) {
                *action = command(e);
                st.after_ok = Some(e.style.name.trim().to_string());
            } else {
                st.error = Some(crate::tl!("This multiline style was changed or removed meanwhile. Cancel and open it again.").to_string());
            }
        }
        if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
            st.error = None;
            next = Some(Page::List);
        }
    });
    next
}

/// The `mlstyle` call that makes the style as edited: all of a new one, so it is the style in the
/// preview whatever became of the one it started from, and what differs of a modified one.
/// `None` when nothing does.
fn command(e: &Edit) -> Option<Value> {
    let (old, new) = (&e.original, &e.style);
    let mut p = Map::new();
    if e.create || new.description != old.description {
        p.insert("description".into(), json!(new.description));
    }
    if e.create || new.elements != old.elements {
        let list: Vec<Value> = new.elements.iter().map(|x| json!({ "offset": x.offset, "color": x.color.name(), "linetype": x.linetype })).collect();
        p.insert("elements".into(), json!(list));
    }
    if e.create || new.fill != old.fill {
        p.insert("fill".into(), new.fill.map_or(json!(false), |c| json!(c.name())));
    }
    if e.create || new.joints != old.joints {
        p.insert("joints".into(), json!(new.joints));
    }
    for (key, new, old) in [("startCaps", new.start_caps, old.start_caps), ("endCaps", new.end_caps, old.end_caps)] {
        if e.create || new != old {
            p.insert(key.into(), json!({ "line": new.line, "outerArc": new.outer_arc, "innerArcs": new.inner_arcs, "angle": degrees(new.angle) }));
        }
    }
    if p.is_empty() {
        return None;
    }
    p.insert("name".into(), json!(new.name.trim()));
    p.insert("current".into(), json!(false));
    Some(Value::Object(p))
}

/// Radians as degrees, without the last digits the conversion adds (170° stays in range).
fn degrees(angle: f64) -> f64 {
    (angle.to_degrees() * 1e9).round() / 1e9
}

/// The style's lines: the offset, color and linetype of each.
fn elements(ui: &mut egui::Ui, d: &Drawing, style: &mut MLineStyle, typed: &mut Typed) {
    ui.label(RichText::new(crate::tl!("Elements")).strong());
    let mut remove = None;
    let count = style.elements.len();
    egui::ScrollArea::vertical().id_salt("mlstyle_elements").max_height(280.0).auto_shrink([true, true]).show(ui, |ui| {
        egui::Grid::new("mlstyle_elements").num_columns(4).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
            for head in [crate::tl!("Offset"), crate::tl!("Color"), crate::tl!("Linetype")] {
                ui.label(head);
            }
            ui.end_row();
            for (i, x) in style.elements.iter_mut().enumerate() {
                let n = i + 1;
                let id = egui::Id::unique(("mlstyle_offset", i));
                if let Some(text) =
                    crate::parametric::named_expr_commit(ui, id, &super::fmt_num(x.offset), &crate::tf!("Offset, element {number}", number = n), 70.0)
                {
                    number(&text, |v| v.abs() < 1e12, crate::tl!("Offset: enter a valid number"), typed, |v| x.offset = v);
                }
                color(ui, egui::Id::unique(("mlstyle_color", i)), &mut x.color, &crate::tf!("Color, element {number}", number = n));
                let names = ["ByLayer", "ByBlock"].into_iter().chain(d.linetypes.iter().map(|l| l.name.as_str()).filter(|n| !by_name(n)));
                let shown = linetype_label(&x.linetype).to_string();
                egui::ComboBox::from_id_salt(("mlstyle_linetype", i))
                    .width(100.0)
                    .selected_text(&shown)
                    .show_ui(ui, |ui| {
                        for name in names {
                            if ui.selectable_label(x.linetype.eq_ignore_ascii_case(name), linetype_label(name)).clicked() {
                                x.linetype = name.to_string();
                            }
                        }
                    })
                    .response
                    .accessible_name(format!("{}: {shown}", crate::tf!("Linetype, element {number}", number = n)));
                // A style has one element at least.
                let button = Button::new(crate::tl!("Remove")).enabled(count > 1).show(ui);
                if button.response.accessible_name(crate::tf!("Remove, element {number}", number = n)).clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    });
    if let Some(i) = remove {
        style.elements.remove(i);
    }
    if Button::new(crate::tl!("Add")).enabled(count < MAX_MLINE_ELEMENTS).show(ui).clicked() {
        style.elements.push(MLineElement::default());
    }
}

fn by_name(linetype: &str) -> bool {
    linetype.eq_ignore_ascii_case("ByLayer") || linetype.eq_ignore_ascii_case("ByBlock")
}

/// A linetype's name as shown: ByLayer and ByBlock translated, the drawing's own as they are.
fn linetype_label(name: &str) -> &str {
    if name.eq_ignore_ascii_case("ByLayer") {
        crate::tl!("ByLayer")
    } else if name.eq_ignore_ascii_case("ByBlock") {
        crate::tl!("ByBlock")
    } else {
        name
    }
}

/// What a number field was left with in this pass: a value it took, or why it was refused.
type Typed = Option<Result<(), String>>;

/// Sets what a field was typed to when it is a number `valid` takes, else says `why` not.
fn number(text: &str, valid: impl Fn(f64) -> bool, why: &str, typed: &mut Typed, set: impl FnOnce(f64)) {
    match text.parse::<f64>().ok().filter(|v| v.is_finite() && valid(*v)) {
        Some(v) => {
            *typed = Some(Ok(()));
            set(v);
        }
        None => *typed = Some(Err(why.to_string())),
    }
}

/// A button with the color's name that opens the color palette.
fn color(ui: &mut egui::Ui, id: egui::Id, value: &mut Color, name: &str) {
    let rgb = value.resolve(Color::WHITE, Color::WHITE);
    let shown = value.name();
    let swatch = RichText::new("■").color(egui::Color32::from_rgb(rgb.0, rgb.1, rgb.2));
    let r = ui.add(egui::Button::new((swatch, RichText::new(crate::i18n::t(&shown)))).min_size(vec2(90.0, 20.0)));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), format!("{name}: {}", crate::i18n::t(&shown))));
    Popover::new(name.to_owned(), Bind::kept())
        .id(id.with("popover"))
        .overlay(|o| o.opened_by(&r, Trigger::Click).min_width(MinWidth::Points(300.0)))
        .show(ui, |ui, cx| {
            if let Some(c) = crate::layers::color_palette(ui, id, *value, true) {
                *value = c;
                cx.request_close();
            }
        });
}

fn fill(ui: &mut egui::Ui, style: &mut MLineStyle) {
    ui.horizontal(|ui| {
        let mut on = style.fill.is_some();
        if Checkbox::new(Bind::bound(&mut on)).label(crate::tl!("Fill")).show(ui).response.changed() {
            style.fill = on.then_some(Color::ByLayer);
        }
        if let Some(c) = &mut style.fill {
            color(ui, egui::Id::unique("mlstyle_fill"), c, crate::tl!("Fill color"));
        }
    });
}

fn caps(ui: &mut egui::Ui, style: &mut MLineStyle, typed: &mut Typed) {
    let ends = [crate::tl!("Start"), crate::tl!("End")];
    egui::Grid::new("mlstyle_caps").num_columns(3).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
        ui.label(RichText::new(crate::tl!("Caps")).strong());
        for end in ends {
            ui.label(end);
        }
        ui.end_row();
        let rows: [(&str, fn(&mut MLineCaps) -> &mut bool); 3] = [
            (crate::tl!("Line"), |c| &mut c.line),
            (crate::tl!("Outer arc"), |c| &mut c.outer_arc),
            (crate::tl!("Inner arcs"), |c| &mut c.inner_arcs),
        ];
        for (label, value) in rows {
            ui.label(label);
            for (end, c) in ends.into_iter().zip([&mut style.start_caps, &mut style.end_caps]) {
                Checkbox::new(Bind::bound(value(c))).show(ui).response.accessible_name(format!("{label}, {end}"));
            }
            ui.end_row();
        }
        let label = crate::tl!("Angle");
        ui.label(label);
        for (i, (end, c)) in ends.into_iter().zip([&mut style.start_caps, &mut style.end_caps]).enumerate() {
            let id = egui::Id::unique(("mlstyle_angle", i));
            let shown = super::fmt_num(degrees(c.angle));
            if let Some(text) = crate::parametric::named_expr_commit(ui, id, &shown, &format!("{label}, {end}"), 50.0) {
                let why = crate::tl!("Angle: enter 10 to 170 degrees");
                number(&text, |v| CAP_ANGLES.contains(&v), why, typed, |v| c.angle = v.to_radians());
            }
        }
        ui.end_row();
    });
}

fn error(ui: &mut egui::Ui, st: &State) {
    if let Some(e) = &st.error {
        notice(ui, e, Tokens::get().warn);
    }
}

/// A line of text that a screen reader says when it appears.
fn notice(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    let shown = ui.label(RichText::new(text).color(color));
    ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
}

/// A multiline with one corner in `style`, its length in proportion to the style's width.
fn preview(ui: &mut egui::Ui, d: &Drawing, style: &MLineStyle, size: egui::Vec2) {
    let mut hasher = std::hash::DefaultHasher::new();
    // Not the name or the description: typing them changes nothing drawn.
    let look = MLineStyle { name: "Preview".into(), description: String::new(), ..style.clone() }.sanitized();
    serde_json::to_string(&look).unwrap_or_default().hash(&mut hasher);
    serde_json::to_string(&d.linetypes).unwrap_or_default().hash(&mut hasher);
    let scale = d.header.f64("LTSCALE", 1.0);
    scale.to_bits().hash(&mut hasher);
    super::sample_picture(ui, "mlstyle_preview", hasher.finish(), size, || sample(d, look, scale))
        .accessible_name(crate::tf!("Preview of: {style}", style = style.name));
}

fn sample(d: &Drawing, style: MLineStyle, linetype_scale: f64) -> Option<cadcraft_engine::Session> {
    let mut s = cadcraft_engine::Session::new();
    let width = Some(style.max_offset() - style.min_offset()).filter(|w| w.is_finite() && *w > 1e-9).unwrap_or(1.0);
    let name = style.name.clone();
    let doc = s.doc_mut().ok()?;
    doc.linetypes.clone_from(&d.linetypes);
    doc.header.set_f64("LTSCALE", linetype_scale);
    doc.mline_styles.push(style);
    let points = [[0.0, 0.0], [6.0 * width, 0.0], [6.0 * width, 3.0 * width]];
    s.execute("mline", &json!({ "points": points, "style": name, "justification": "zero", "scale": 1.0 })).ok()?;
    Some(s)
}
