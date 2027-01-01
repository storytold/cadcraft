//! Dialogs: Drafting Settings, Drawing Units, About, command reference, blocks; dispatches the
//! Layer Properties Manager ([`crate::layers`]), Quick Select ([`crate::quick`]), Parameters
//! Manager ([`crate::parametric`]) and the style and settings managers ([`crate::managers`]).

use egui::{RichText, vec2};
use serde_json::json;

use crate::CadApp;
use crate::theme::Tokens;

static BUILD_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Records the version the running build reports (workspace version, plus `+<label>` for a
/// downstream build). Set once at startup; later calls are ignored.
pub fn set_build_version(version: &str) {
    let _ = BUILD_VERSION.set(version.to_string());
}

/// The version shown in About and on the start screen; the workspace version until the app sets it.
pub fn build_version() -> &'static str {
    BUILD_VERSION.get().map_or(env!("CARGO_PKG_VERSION"), String::as_str)
}

/// A request to close the open dialog from outside it (⌘W).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Close {
    #[default]
    No,
    /// Take the keyboard from the dialog's field first, as a click on × does: a field keeps what
    /// was typed in it when it loses the keyboard, which takes one more pass of the dialog.
    Asked,
    Now,
}

/// Draw the open dialog (`app.ui.dialog`), the MTEXT editor and Quick Properties for this frame; a
/// dialog closed by its own button is cleared.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    crate::mtext_editor::show(app, ctx);
    crate::attentry::show(app, ctx);
    crate::qleaderdlg::show(app, ctx);
    crate::line_editor::show(app, ctx);
    crate::quick::quick_properties(app, ctx);
    crate::laywalkdlg::end_without_window(app);
    let close = std::mem::take(&mut app.close_dialog);
    if close == Close::Asked {
        app.close_dialog = Close::Now;
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        ctx.request_repaint();
    }
    // A request to scroll Drafting Settings dies with the window it was for.
    // Plain DSETTINGS queued after OSNAP does not inherit the request.
    if app.ui.dialog.as_deref() != Some("dsettings:osnap") {
        app.scroll_to_osnap = false;
        app.osnap_announced = None;
    }
    // The Array window waits under Drafting Settings only while they are open.
    if !app.ui.dialog.as_deref().is_some_and(|d| d.starts_with("dsettings")) {
        app.array_under_settings = false;
    }
    let Some(d) = app.ui.dialog.clone() else { return };
    let mut open = close != Close::Now;
    match d.as_str() {
        "spacemouse" => crate::spacemouse::dialog(app, ctx, &mut open),
        "language" => language(app, ctx, &mut open),
        "layers" => crate::layers::dialog(app, ctx, &mut open),
        "qselect" => crate::quick::qselect_dialog(app, ctx, &mut open),
        "parameters" => crate::parametric::parameters_dialog(app, ctx, &mut open),
        "dsettings" | "dsettings:osnap" => dsettings(app, ctx, &mut open),
        "units" => units(app, ctx, &mut open),
        "saveas" => crate::saveas::dialog(app, ctx, &mut open),
        "hatch" => crate::hatchdlg::dialog(app, ctx, &mut open),
        "imageadjust" => crate::imagedlg::dialog(app, ctx, &mut open),
        "rename" => crate::renamedlg::dialog(app, ctx, &mut open),
        "array" => {
            crate::arraydlg::dialog(app, ctx, &mut open);
            // Hidden while a transparent command runs, it stays for when the array goes on.
            open |= app.array_dlg.is_some();
        }
        crate::laywalkdlg::DIALOG => crate::laywalkdlg::dialog(app, ctx, &mut open),
        "aliasedit" => crate::aliasdlg::dialog(app, ctx, &mut open),
        "find" => crate::finddlg::dialog(app, ctx, &mut open),
        crate::keys::DIALOG => crate::keys::dialog(app, ctx, &mut open),
        "about" => about(ctx, &mut open),
        "preview" => crate::exchange::dialog(app, ctx, &mut open),
        "publish" => crate::exchange::publish_dialog(app, ctx, &mut open),
        "pdfimport" => crate::exchange::pdf_dialog(app, ctx, &mut open),
        "exportsvg" => crate::exchange::svg_dialog(app, ctx, &mut open),
        "commands" => commands(app, ctx, &mut open),
        "attedit" => crate::attedit::dialog(app, ctx, &mut open),
        "bedit" => crate::bedit::dialog(app, ctx, &mut open),
        "attdef" => crate::attdefdlg::dialog(app, ctx, &mut open),
        "authoring" => crate::bedit::authoring_dialog(app, ctx, &mut open),
        "wblock" => crate::wblock::dialog(app, ctx, &mut open),
        o if o == "stylesmanager" || o.starts_with("stylesmanager:") => crate::plotstyles::dialog(app, ctx, o, &mut open),
        o if o == "options" || o.starts_with("options:") => crate::options::dialog(app, ctx, o, &mut open),
        o if o.starts_with("textedit:") => crate::textdlg::dialog(app, ctx, o, &mut open),
        other => crate::managers::dialog(app, ctx, other, &mut open),
    }
    // A dialog that closed by opening another (Plot Preview back to Plot) keeps the new one.
    if !open && app.ui.dialog.as_deref() == Some(d.as_str()) {
        // Drafting Settings opened over the Array window (`'OSNAP`): that window comes back.
        let back = d.starts_with("dsettings") && std::mem::take(&mut app.array_under_settings) && app.array_dlg.is_some();
        app.ui.dialog = back.then(|| "array".into());
    }
}

/// Drafting Settings window: snap/grid modes and spacing, isometric snap, polar tracking and object snaps, editing the session settings directly.
fn dsettings(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let settings = app.session.drafting_settings();
    let (mut snapunit, mut gridunit) = (settings.snapunit, settings.gridunit);
    let window_id = egui::Id::unique("Drafting Settings");
    // The window kept collapsed by its title bar shows no body, so a request for Object Snap
    // expands it first (the saved state egui's Window reads).
    if app.scroll_to_osnap {
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, window_id.with("collapsing"), true);
        if !state.is_open() {
            state.set_open(true);
            state.store(ctx);
        }
    }
    let window = egui::Window::new(crate::tl!("Drafting Settings")).id(window_id).open(open).resizable(false);
    // Taller than a short screen, so the options scroll to keep the window on screen and every one
    // reachable (#2339). Asking for the screen's height every frame (egui caps it to the screen)
    // gives the scroll area all of it, not the 420-point default or a height kept from a shorter
    // screen; the window still takes the height of its contents when they fit.
    let window = window.min_height(ctx.content_rect().height());
    window.show(ctx, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let s = &mut app.session.settings;
            ui.heading(crate::tl!("Snap and Grid"));
            ui.checkbox(&mut s.snapmode, crate::tl!("Snap On (F9)"));
            // SNAPSTYL: the isometric snap and grid (ISODRAFT).
            ui.horizontal(|ui| {
                ui.radio_value(&mut s.isodraft, false, crate::tl!("Rectangular snap"));
                ui.radio_value(&mut s.isodraft, true, crate::tl!("Isometric snap"));
            });
            ui.horizontal(|ui| {
                let x_label = ui.label(crate::tl!("Snap X spacing"));
                ui.add(egui::DragValue::new(&mut snapunit.x).speed(0.05).range(0.0001..=1e6).clamp_existing_to_range(false)).labelled_by(x_label.id);
                let y_label = ui.label(crate::tl!("Y"));
                ui.add(egui::DragValue::new(&mut snapunit.y).speed(0.05).range(0.0001..=1e6).clamp_existing_to_range(false)).labelled_by(y_label.id);
            });
            // SNAPTYPE and POLARDIST.
            ui.horizontal(|ui| {
                ui.label(crate::tl!("Snap type"));
                ui.radio_value(&mut s.polarsnap, false, crate::tl!("Grid snap"));
                ui.radio_value(&mut s.polarsnap, true, crate::tl!("PolarSnap"));
            });
            ui.add_enabled_ui(s.polarsnap, |ui| {
                ui.horizontal(|ui| {
                    let label = ui.label(crate::tl!("Polar distance"));
                    ui.add(egui::DragValue::new(&mut s.polardist).speed(0.05).range(0.0..=1e6)).labelled_by(label.id);
                });
            });
            ui.checkbox(&mut s.gridmode, crate::tl!("Grid On (F7)"));
            ui.horizontal(|ui| {
                let grid_label = ui.label(crate::tl!("Grid spacing"));
                ui.add(egui::DragValue::new(&mut gridunit.x).speed(0.05).range(0.0..=1e6).clamp_existing_to_range(false)).labelled_by(grid_label.id);
                let major_label = ui.label(crate::tl!("Major line every"));
                ui.add(egui::DragValue::new(&mut s.gridmajor).range(1..=100)).labelled_by(major_label.id);
            });
            ui.separator();
            ui.heading(crate::tl!("Polar Tracking"));
            ui.checkbox(&mut s.polarmode, crate::tl!("Polar Tracking On (F10)"));
            // POLARANG is held in radians and 15 or 30 come back as 14.999999999999998: round like
            // the additional angles, and write back only a newly picked angle.
            let current = (s.polarang.to_degrees() * 1e6).round() / 1e6;
            let mut deg = current;
            ui.horizontal(|ui| {
                let label = ui.label(crate::tl!("Increment angle"));
                let combo = egui::ComboBox::from_id_salt("polarang").selected_text(format!("{deg}")).show_ui(ui, |ui| {
                    for a in [90.0, 45.0, 30.0, 22.5, 18.0, 15.0, 10.0, 5.0] {
                        ui.selectable_value(&mut deg, a, format!("{a}"));
                    }
                });
                combo.response.labelled_by(label.id);
            });
            if deg != current {
                s.polarang = deg.to_radians();
            }
            tracking_options(ui, s);
            ui.separator();
            let heading = ui.heading(crate::tl!("Object Snap"));
            // Not while egui is still measuring the new window: the scroll would be lost.
            if app.scroll_to_osnap && !ui.is_sizing_pass() {
                heading.scroll_to_me(Some(egui::Align::TOP));
                app.scroll_to_osnap = false;
                app.osnap_announced = Some(ui.ctx().cumulative_pass_nr());
            }
            // Focus stays where it is (a running command keeps the keyboard): a screen reader is told
            // where the window went instead. A new request is a new node, so it is said again.
            if let Some(pass) = app.osnap_announced {
                ui.push_id(pass, |ui| {
                    let note = ui.label(RichText::new(crate::tl!("Showing Object Snap settings")).small().color(Tokens::get().text_faint));
                    ui.ctx().accesskit_node_builder(note.id, |node| node.set_live(egui::accesskit::Live::Polite));
                });
            }
            let mut on = s.osmode & cadcraft_engine::snap::mode::OFF == 0;
            if ui.checkbox(&mut on, crate::tl!("Object Snap On (F3)")).changed() {
                if on {
                    s.osmode &= !cadcraft_engine::snap::mode::OFF;
                } else {
                    s.osmode |= cadcraft_engine::snap::mode::OFF;
                }
            }
            egui::Grid::new("osnap_grid").num_columns(2).show(ui, |ui| {
                for (i, (bit, name)) in cadcraft_engine::snap::mode::ALL.iter().enumerate() {
                    let mut v = s.osmode & bit != 0;
                    if ui.checkbox(&mut v, crate::i18n::t(name)).changed() {
                        if v {
                            s.osmode |= bit;
                        } else {
                            s.osmode &= !bit;
                        }
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
            ui.separator();
            ui.checkbox(&mut s.dynmode, crate::tl!("Enable Dynamic Input (F12)"));
            // Pointer input format for second and next points (DYNPIFORMAT, DYNPICOORDS).
            ui.indent("dynpi", |ui| {
                ui.add_enabled_ui(s.dynmode, |ui| {
                    ui.label(crate::tl!("Second and next points:"));
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut s.dynpi_cartesian, false, crate::tl!("Polar (distance < angle)"));
                        ui.radio_value(&mut s.dynpi_cartesian, true, crate::tl!("Cartesian (x, y)"));
                    });
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut s.dynpi_absolute, false, crate::tl!("Relative"));
                        ui.radio_value(&mut s.dynpi_absolute, true, crate::tl!("Absolute"));
                    });
                    // DYNPROMPT: the prompt and its options (Down Arrow) beside the cursor.
                    ui.checkbox(&mut s.dynprompt, crate::tl!("Show command prompting near the crosshairs"));
                });
            });
            ui.checkbox(&mut s.orthomode, crate::tl!("Ortho (F8)"));
        })
    });
    // Drawing edits go through the same command as the CLI, including dirty state and undo.
    for (name, before, after) in [("SNAPUNIT", settings.snapunit, snapunit), ("GRIDUNIT", settings.gridunit, gridunit)] {
        if before != after {
            let _ = app.run("setvar", json!({ "name": name, "value": [after.x, after.y] }));
        }
    }
}

/// The polar and object snap tracking options of Drafting Settings: additional angles
/// (POLARMODE bit 4, POLARADDANG), tracking on every polar angle (bit 2) and angles relative to
/// the last segment (bit 1).
fn tracking_options(ui: &mut egui::Ui, s: &mut cadcraft_engine::Settings) {
    use cadcraft_engine::snap::tracking::polarmode;
    /// A radio button for POLARMODE `bit` being `on`.
    fn flag(ui: &mut egui::Ui, flags: &mut u32, bit: u32, on: bool, label: &str) {
        if ui.radio((*flags & bit != 0) == on, label).clicked() {
            *flags = if on { *flags | bit } else { *flags & !bit };
        }
    }
    let mut additional = s.polar_flags & polarmode::ADDITIONAL != 0;
    ui.horizontal(|ui| {
        let additional_label = ui.checkbox(&mut additional, crate::tl!("Additional angles"));
        if additional_label.changed() {
            s.polar_flags ^= polarmode::ADDITIONAL;
        }
        // The list as typed (degrees separated by `;`), kept while it doesn't parse yet.
        let id = ui.scope_id().with("polaraddang");
        let shown = cadcraft_engine::sysvars::format_angle_list(&s.polaraddang);
        let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.clone());
        let resp = ui.add_enabled(additional, egui::TextEdit::singleline(&mut text).desired_width(140.0)).labelled_by(additional_label.id);
        if resp.changed()
            && let Some(angles) = cadcraft_engine::sysvars::parse_angle_list(&text)
        {
            s.polaraddang = angles;
        }
        if resp.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, text));
        } else {
            ui.data_mut(|d| d.remove::<String>(id));
        }
    });
    ui.label(crate::tl!("Object Snap Tracking Settings"));
    ui.horizontal(|ui| {
        flag(ui, &mut s.polar_flags, polarmode::TRACK_POLAR, false, crate::tl!("Track orthogonally only"));
        flag(ui, &mut s.polar_flags, polarmode::TRACK_POLAR, true, crate::tl!("Track using all polar angle settings"));
    });
    ui.label(crate::tl!("Polar angle measurement"));
    ui.horizontal(|ui| {
        flag(ui, &mut s.polar_flags, polarmode::RELATIVE, false, crate::tl!("Absolute"));
        flag(ui, &mut s.polar_flags, polarmode::RELATIVE, true, crate::tl!("Relative to last segment"));
    });
}

/// LUNITS values in the order the Type list shows them.
const LENGTH_TYPES: [(i64, &str); 5] = [(4, "Architectural"), (2, "Decimal"), (3, "Engineering"), (5, "Fractional"), (1, "Scientific")];
/// AUNITS values.
const ANGLE_TYPES: [(i64, &str); 5] = [(0, "Decimal Degrees"), (1, "Deg/Min/Sec"), (2, "Grads"), (3, "Radians"), (4, "Surveyor's Units")];
/// INSUNITS names, indexed by value (DXF Reference, header group code 70).
const INSERTION_UNITS: [&str; 25] = [
    "Unitless",
    "Inches",
    "Feet",
    "Miles",
    "Millimeters",
    "Centimeters",
    "Meters",
    "Kilometers",
    "Microinches",
    "Mils",
    "Yards",
    "Angstroms",
    "Nanometers",
    "Microns",
    "Decimeters",
    "Decameters",
    "Hectometers",
    "Gigameters",
    "Astronomical Units",
    "Light Years",
    "Parsecs",
    "US Survey Feet",
    "US Survey Inch",
    "US Survey Yard",
    "US Survey Mile",
];

/// A combo box over `(value, label)` options.
fn pick(ui: &mut egui::Ui, salt: &str, value: &mut i64, options: &[(i64, String)]) {
    let current = options.iter().find(|o| o.0 == *value).map(|o| o.1.clone()).unwrap_or_default();
    egui::ComboBox::from_id_salt(salt).selected_text(current).width(180.0).show_ui(ui, |ui| {
        for (k, label) in options {
            ui.selectable_value(value, *k, label);
        }
    });
}

/// Length precision choices for a LUNITS format. Architectural (4) and Fractional (5) step through
/// binary fractions of an inch (LUPREC n is 1/2^n, 0 is whole inches); the other formats show a decimal sample.
fn length_precisions(lunits: i64) -> Vec<(i64, String)> {
    use cadcraft_engine::units::format_distance;
    if matches!(lunits, 4 | 5) {
        (0..=8).map(|p| (p, if p == 0 { "1\"".to_string() } else { format!("1/{}\"", 1i64 << p) })).collect()
    } else {
        (0..=8).map(|p| (p, format_distance(1.5, lunits, p))).collect()
    }
}

/// Drawing Units (UNITS): edits a copy of LUNITS/LUPREC/AUNITS/AUPREC/INSUNITS and applies it
/// through the `units` command on OK.
fn units(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    use cadcraft_engine::units::{format_angle, format_distance};
    let id = egui::Id::unique("units_dialog_values");
    let mut v = ctx.data_mut(|d| d.get_temp::<[i64; 5]>(id)).unwrap_or_else(|| {
        app.session
            .doc()
            .map(|d| {
                let h = &d.header;
                [h.i64("LUNITS", 2), h.i64("LUPREC", 4), h.i64("AUNITS", 0), h.i64("AUPREC", 0), h.i64("INSUNITS", 1)]
            })
            .unwrap_or([2, 4, 0, 0, 1])
    });
    let (mut apply, mut cancel) = (false, false);
    let title = crate::tl!("Drawing Units");
    egui::Window::new(title).id(egui::Id::unique("Drawing Units")).open(open).resizable(false).collapsible(false).show(ctx, |ui| {
        let [lu, lp, au, ap, ins] = &mut v;
        let types = |t: &[(i64, &str)]| t.iter().map(|(k, l)| (*k, crate::i18n::t(l).to_string())).collect::<Vec<_>>();
        egui::Grid::new("units_grid").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            ui.strong(crate::tl!("Length"));
            ui.end_row();
            ui.label(crate::tl!("Type"));
            pick(ui, "units_lunits", lu, &types(&LENGTH_TYPES));
            ui.end_row();
            ui.label(crate::tl!("Precision"));
            pick(ui, "units_luprec", lp, &length_precisions(*lu));
            ui.end_row();
            ui.strong(crate::tl!("Angle"));
            ui.end_row();
            ui.label(crate::tl!("Type"));
            pick(ui, "units_aunits", au, &types(&ANGLE_TYPES));
            ui.end_row();
            ui.label(crate::tl!("Precision"));
            pick(ui, "units_auprec", ap, &(0..=8).map(|p| (p, format_angle(45f64.to_radians(), *au, p))).collect::<Vec<_>>());
            ui.end_row();
            ui.strong(crate::tl!("Insertion scale"));
            ui.end_row();
            ui.label(crate::tl!("Units to scale inserted content"));
            let names = INSERTION_UNITS.iter().enumerate().map(|(k, l)| (k as i64, crate::i18n::t(l).to_string())).collect::<Vec<_>>();
            pick(ui, "units_insunits", ins, &names);
            ui.end_row();
            ui.strong(crate::tl!("Sample output"));
            ui.end_row();
            ui.label("");
            ui.label(format!("{},{},{}", format_distance(1.5, *lu, *lp), format_distance(2.0039, *lu, *lp), format_distance(0.0, *lu, *lp)));
            ui.end_row();
            ui.label("");
            ui.label(format_angle(45f64.to_radians(), *au, *ap));
            ui.end_row();
        });
        ui.separator();
        ui.horizontal(|ui| {
            apply = ui.button(crate::tl!("OK")).clicked();
            cancel = ui.button(crate::tl!("Cancel")).clicked();
        });
    });
    if apply {
        let [lu, lp, au, ap, ins] = v;
        let _ = app.run("units", json!({ "lunits": lu, "luprec": lp, "aunits": au, "auprec": ap, "insunits": ins }));
    }
    if apply || cancel || !*open {
        ctx.data_mut(|d| d.remove::<[i64; 5]>(id));
        *open = false;
    } else {
        ctx.data_mut(|d| d.insert_temp(id, v));
    }
}

/// About window with About, Contributors and Models tabs, version, licence and project links.
fn about(ctx: &egui::Context, open: &mut bool) {
    let t = Tokens::get();
    let tab_id = egui::Id::unique("about_tab");
    egui::Window::new(crate::tl!("About CADCraft"))
        .id(egui::Id::unique("About CADCraft"))
        .open(open)
        .default_size(vec2(820.0, 420.0))
        .collapsible(false)
        .show(ctx, |ui| {
            let mut tab = ui.data_mut(|d| d.get_temp::<u8>(tab_id)).unwrap_or(0);
            ui.horizontal(|ui| {
                for (i, l) in ["About", "Contributors", "Models"].iter().enumerate() {
                    if ui.selectable_label(tab == i as u8, crate::i18n::t(l)).clicked() {
                        tab = i as u8;
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(tab_id, tab));
            ui.separator();
            match tab {
                1 => crate::credits::contributors_ui(ui),
                2 => crate::credits::models_ui(ui),
                _ => {
                    // The channel name, so a Nightly bug report names the channel it came from.
                    ui.heading(crate::os_window::drawn_name());
                    ui.label(crate::tf!("Version {version}", version = build_version()));
                    ui.label(crate::tl!("Computer-aided design and drafting: an open-source, clean-room CAD application written in pure Rust."));
                    ui.add_space(6.0);
                    ui.label(RichText::new(crate::tl!("One of the Crafting Apps by the ArtCraft team and community.")).color(t.text_dim));
                    ui.hyperlink_to("getartcraft.com/apps/cadcraft", "https://getartcraft.com/apps/cadcraft");
                    ui.hyperlink_to(crate::tl!("Join us on Discord"), "https://discord.gg/artcraft");
                    ui.add_space(6.0);
                    ui.label(RichText::new(crate::tl!("MIT OR Apache-2.0. Not affiliated with Autodesk, Inc.")).small().color(t.text_faint));
                }
            }
        });
}

/// Command Reference window; filters commands by id or label (English or translated) and starts the clicked command after closing the dialog.
fn commands(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let mut start = None;
    egui::Window::new(crate::tl!("Command Reference")).id(egui::Id::unique("Command Reference")).open(open).default_size(vec2(640.0, 480.0)).show(
        ctx,
        |ui| {
            let id = ui.scope_id().with("cmdfilter");
            let mut filter = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            ui.horizontal(|ui| {
                let label = ui.label(crate::tl!("Filter"));
                ui.text_edit_singleline(&mut filter).labelled_by(label.id);
            });
            ui.data_mut(|d| d.insert_temp(id, filter.clone()));
            let f = filter.to_lowercase();
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("cmdref").striped(true).num_columns(3).show(ui, |ui| {
                    for c in cadcraft_engine::command_specs() {
                        if !f.is_empty()
                            && !c.id.contains(&f)
                            && !c.label.to_ascii_lowercase().contains(&f)
                            && !crate::i18n::t(c.label).to_lowercase().contains(&f)
                        {
                            continue;
                        }
                        if ui.link(c.id.to_ascii_uppercase()).clicked() {
                            start = Some(c.id);
                        }
                        ui.label(crate::i18n::t(c.label));
                        ui.label(RichText::new(if c.aliases.is_empty() { String::new() } else { c.aliases.join(", ").to_ascii_uppercase() }).small());
                        ui.end_row();
                    }
                });
            });
        },
    );
    if let Some(c) = start {
        app.ui.dialog = None;
        app.start(c);
    }
}

/// Interface Language combo; selecting a language runs `ui.language` with its code.
fn language(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    egui::Window::new(crate::tl!("Interface Language")).id(egui::Id::unique("interface_language")).open(open).resizable(false).show(ctx, |ui| {
        egui::ComboBox::from_id_salt("interface_language_choice").selected_text(app.ui.interface_language.name()).show_ui(ui, |ui| {
            for preference in crate::i18n::Preference::for_picker() {
                if ui.selectable_label(app.ui.interface_language == preference, preference.name()).clicked() {
                    let _ = app.run("ui.language", serde_json::json!({"lang": preference.code()}));
                    ui.ctx().request_repaint();
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn fractional_length_precisions_list_binary_fractions() {
        let labels = ["1\"", "1/2\"", "1/4\"", "1/8\"", "1/16\"", "1/32\"", "1/64\"", "1/128\"", "1/256\""];
        let want: Vec<(i64, String)> = labels.iter().enumerate().map(|(k, l)| (k as i64, l.to_string())).collect();
        assert_eq!(super::length_precisions(4), want);
        assert_eq!(super::length_precisions(5), want);
        assert_eq!(super::length_precisions(2).len(), 9);
    }
}
