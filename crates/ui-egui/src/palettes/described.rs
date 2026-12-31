//! The Properties palette rows the engine describes (`properties.describe`): text, mtext,
//! dimensions, splines and layout viewports, for one object or many of the same type, with *VARIES*, values in the drawing's
//! units, and dimension variables the dimension overrides.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cadcraft_engine::doc::{Drawing, EntityKind, Handle};
use cadcraft_engine::properties::{Description, Kind, Row, VARIES};
use cadcraft_engine::units::AngleSettings;
use craft::ui::contract::{Bind, Entry, Props as _, Show, Sizing};
use craft::ui::menu::MenuItem;
use egui::{Sense, pos2, vec2};
use serde_json::{Value, json};

use super::{edit_field, number, read_only_value_box, value_box};
use crate::CadApp;
use crate::theme::Tokens;

/// What the engine says the palette shows for `sel`, worked out again only when the drawing,
/// its revision, the selection or, for viewports, their layout's objects change (dimension rows
/// draw each dimension to measure it).
pub(super) fn described(ui: &egui::Ui, app: &CadApp, sel: &[Handle]) -> Option<Arc<Description>> {
    let st = app.session.state().ok()?;
    let mut hasher = std::hash::DefaultHasher::new();
    // Zooming inside an unlocked viewport changes its scale without a new revision, but not
    // without a new token for the layout's objects. Only a selection of viewports shows a scale
    // (so its first object is one); any other is not described again for each step of a zoom.
    let viewport = sel.first().is_some_and(|h| matches!(st.doc.entity(*h).map(|e| &e.kind), Some(EntityKind::Viewport(_))));
    let objects = st.doc.space(&st.space).filter(|_| viewport).map(cadcraft_engine::doc::EntityStore::content_token);
    (st.uid, st.revision, sel, objects).hash(&mut hasher);
    let key = hasher.finish();
    let id = egui::Id::unique("properties-describe");
    if let Some((k, d)) = ui.data(|m| m.get_temp::<(u64, Arc<Description>)>(id))
        && k == key
    {
        return Some(d);
    }
    let d = Arc::new(cadcraft_engine::properties::describe(&st.doc, sel, None));
    ui.data_mut(|m| m.insert_temp(id, (key, d.clone())));
    Some(d)
}

/// A group header, as the palette draws General and Geometry.
fn group(ui: &mut egui::Ui, title: &str) {
    let t = Tokens::get();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    ui.painter().rect_filled(r.shrink2(vec2(6.0, 1.0)), 2.0, t.chrome_dark);
    ui.painter().text(pos2(r.left() + 12.0, r.center().y), egui::Align2::LEFT_CENTER, crate::i18n::t(title), crate::theme::small(), t.text_dim);
}

/// An edit the palette makes: the `properties.set` call and the row it came from.
pub(super) struct Edit {
    pub params: Value,
    pub label: &'static str,
}

/// The described groups after General (the palette draws General itself). Returns false when
/// the description has none, so the palette draws its own rows for the object.
pub(super) fn groups(
    ui: &mut egui::Ui,
    d: &Drawing,
    lists: &super::DrawingChoiceLists,
    desc: &Description,
    ids: &[String],
    edit: &mut Option<Edit>,
    bad: &mut Option<String>,
) -> bool {
    let typed: Vec<_> = desc.groups.iter().filter(|g| g.name != "General").collect();
    if typed.is_empty() {
        return false;
    }
    let angles = AngleSettings::from_header(&d.header);
    // A fixed-height text style names itself in the dimension's Text style row.
    let text_style = typed.iter().flat_map(|g| &g.rows).find(|r| r.key == "textStyle" && !r.varies).map(|r| r.display.clone());
    let rows = Rows { lists, ids, angles: &angles, text_style: text_style.as_deref() };
    for g in typed {
        group(ui, g.name);
        for row in &g.rows {
            // The row's label names its input fields for screen readers.
            ui.name_inputs(crate::i18n::t(row.label).to_string(), |ui| described_row(ui, &rows, row, edit, bad));
        }
    }
    true
}

/// The value as the row shows it: *VARIES* and choice labels in the interface language, the
/// drawing's own names and the objects' text as they are.
fn shown(row: &Row) -> String {
    if row.varies {
        return crate::i18n::t(VARIES).to_string();
    }
    match row.kind {
        Kind::Choice if row.key == "justify" => crate::i18n::justify(&row.display).to_string(),
        Kind::Bool | Kind::Choice | Kind::Color => crate::i18n::t(&row.display).to_string(),
        Kind::Distance if row.value.is_null() => crate::i18n::t(&row.display).to_string(),
        Kind::Linetype if row.display == "ByBlock" => crate::i18n::t("ByBlock").to_string(),
        _ => row.display.clone(),
    }
}

/// Why a row can't be edited (or what decides its value), in the interface language.
fn note(row: &Row, text_style: Option<&str>) -> Option<String> {
    row.note.as_ref()?;
    Some(match (row.key, row.editable, text_style) {
        ("textHeight", false, Some(style)) => crate::tf!(
            "Set by text style \"{style}\", which has a fixed height. Give the style a height of 0 to use the dimension text height.",
            style = style
        )
        .to_string(),
        ("textHeight", _, _) => crate::tl!("Some of these dimensions take their text height from a fixed-height text style.").to_string(),
        _ => crate::i18n::t(row.note.as_deref().unwrap_or_default()).to_string(),
    })
}

/// What every described row is drawn with: cached drawing choice lists, the selected objects'
/// handles, how the drawing measures angles, and the dimension text style when the objects share one.
#[derive(Clone, Copy)]
struct Rows<'a> {
    lists: &'a super::DrawingChoiceLists,
    ids: &'a [String],
    angles: &'a AngleSettings,
    text_style: Option<&'a str>,
}

/// The drawing supplies the names of its styles and linetypes from the shared cache. Only
/// per-row `Kind::Choice` lists are formatted on demand.
fn property_choices<'a>(row: &Row, lists: &'a super::DrawingChoiceLists) -> std::borrow::Cow<'a, [Entry<Value>]> {
    match row.kind {
        Kind::Bool => std::borrow::Cow::Borrowed(&lists.described_bools),
        Kind::Color => std::borrow::Cow::Borrowed(&lists.described_colors),
        Kind::Linetype => std::borrow::Cow::Borrowed(&lists.described_linetypes),
        Kind::TextStyle => std::borrow::Cow::Borrowed(&lists.described_text_styles),
        Kind::DimStyle => std::borrow::Cow::Borrowed(&lists.described_dim_styles),
        _ => std::borrow::Cow::Owned(
            row.options
                .iter()
                .map(|o| {
                    let text = if row.kind == Kind::Choice && row.key == "justify" {
                        crate::i18n::justify(&o.label).to_owned()
                    } else if row.kind == Kind::Choice {
                        crate::i18n::t(&o.label).to_owned()
                    } else {
                        o.label.clone()
                    };
                    Entry::new(o.value.clone(), text)
                })
                .collect(),
        ),
    }
}

fn described_row(ui: &mut egui::Ui, rows: &Rows<'_>, row: &Row, edit: &mut Option<Edit>, bad: &mut Option<String>) {
    let Rows { lists, ids, angles, text_style } = *rows;
    let t = Tokens::get();
    let key = row.key;
    let mut picked: Option<Value> = None;
    super::property_line(ui, |ui| {
        // The label: in the accent color where a dimension overrides its style, with a menu
        // that goes back to the style's value.
        let color = if row.overridden { t.accent } else { t.text_dim };
        let label = crate::i18n::t(row.label);
        let mut job = egui::text::LayoutJob::simple(label.to_string(), crate::theme::body(), color, 106.0);
        job.halign = egui::Align::RIGHT;
        let galley = ui.painter().layout_job(job);
        let sense = if row.overridden { Sense::click() } else { Sense::hover() };
        let (lr, resp) = ui.allocate_exact_size(vec2(118.0, galley.size().y.max(22.0)), sense);
        ui.painter().galley(pos2(lr.right() - 6.0, lr.center().y - galley.size().y / 2.0), galley, color);
        if row.overridden {
            let opener = resp.on_hover_text(crate::tl!("Overrides the dimension style. Right-click to use the style's value."));
            crate::framework::context_menu(ui, label.to_owned(), &opener, ("clear", key, ids), |ui| {
                if MenuItem::new(crate::tl!("Use the style's value")).show(ui).ran {
                    *edit = Some(Edit { params: json!({ "handles": ids, "clear": [key] }), label: row.label });
                }
            });
        }
        let shown = shown(row);
        if !row.editable {
            let tip = note(row, text_style).unwrap_or_else(|| crate::tl!("Read-only").to_string());
            let name = if row.kind == Kind::Distance && !row.varies && row.value.is_null() && row.note.is_some() {
                format!("{label}: {shown}. {tip}")
            } else {
                format!("{label}: {shown}")
            };
            read_only_value_box(ui, &shown, &name).on_hover_text(tip);
            return;
        }
        let id = ui.scope_id().with(("described", key, ids));
        match row.kind {
            Kind::Text | Kind::Contents => picked = edit_field(ui, row.label, id, shown).map(Value::String),
            // A scale is typed as a ratio (`1:50`) or a number; text that is neither is reported.
            Kind::Scale => {
                if let Some(typed) = edit_field(ui, row.label, id, shown) {
                    match cadcraft_engine::properties::parse_scale(&typed) {
                        Some(v) => picked = Some(json!(v)),
                        None => *bad = Some(typed),
                    }
                }
            }
            Kind::Number | Kind::Percent | Kind::Distance => picked = number(edit_field(ui, row.label, id, shown), bad).map(|v| json!(v)),
            Kind::Angle | Kind::Direction => {
                if let Some(typed) = edit_field(ui, row.label, id, shown) {
                    // A direction is typed as the drawing measures directions (from ANGBASE in the
                    // ANGDIR sense; bearings and `<<` overrides absolute); properties.set takes it
                    // from +X counterclockwise.
                    let parsed = if row.kind == Kind::Direction {
                        angles.direction(&typed).map(|a| a.rem_euclid(std::f64::consts::TAU))
                    } else {
                        angles.amount(&typed)
                    };
                    match parsed {
                        Some(a) => picked = Some(json!(a.to_degrees())),
                        None => *bad = Some(typed),
                    }
                }
            }
            Kind::Bool | Kind::Choice | Kind::TextStyle | Kind::DimStyle | Kind::Color | Kind::Linetype => {
                // Use the engine value as the key. A mixed selection has no
                // current entry and stays untouched when the list is dismissed.
                let current = if row.varies { Value::Null } else { row.value.clone() };
                let choices = property_choices(row, lists);
                let picker = crate::framework::show_palette_select(ui, id, |ui, epoch| {
                    crate::framework::select(label.to_owned(), Bind::given(current), &choices)
                        .id(id.with(epoch))
                        .size(craft::theme::ControlSize::Sm)
                        .sizing(Sizing::FillWidth)
                        .list_width(190.0)
                        .unlisted_label(shown)
                        .show(ui)
                });
                if let Some(value) = picker.events.committed()
                    && (row.varies || *value != row.value)
                {
                    // Colors are displayed by name, but properties.set takes the index.
                    picked = if row.kind == Kind::Color {
                        super::PALETTE_COLORS.iter().find(|(n, _)| Some(*n) == value.as_str()).map(|(_, index)| json!(index))
                    } else {
                        Some(value.clone())
                    };
                }
            }
            // General's own kinds (layer, lineweight, transparency) aren't in the typed groups.
            _ => {
                value_box(ui, &shown, false, false);
            }
        }
    });
    if let Some(v) = picked.filter(|v| row.varies || *v != row.value) {
        *edit = Some(Edit { params: json!({ "handles": ids, key: v }), label: row.label });
    }
}
