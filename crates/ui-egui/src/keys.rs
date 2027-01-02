//! The user's keyboard shortcuts (Tools ▸ Customize ▸ Keyboard Shortcuts...): any command can get
//! one, and a shortcut the user gives wins over CADCraft's own; the command that had it loses it,
//! and the dialog says so. They are kept with the other preferences (`shortcuts`).
//!
//! A command defined in LISP (`(defun c:NAME …)`) is kept as `c:name`. It belongs to a drawing, not
//! to the app, so its shortcut is kept whether or not the drawing open now defines it.
//!
//! Recording a shortcut (click, press the keys, Esc to cancel) and the conflict rules come from
//! the storey shortcuts of #1703 (@Alex-BB44).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use craft::theme::variant::Tone;
use craft::ui::style::TypeRole;

use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::contract::{Bind, Props as _, Show};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::text::TextField;
use egui::{Key, KeyboardShortcut, Modifiers, vec2};
use serde_json::{Value, json};

use crate::CadApp;

/// The user's shortcuts: command id → registry shortcut ("Cmd+Shift+K"). Empty: the command has
/// none (its built-in one is removed).
pub type UserKeys = BTreeMap<String, String>;

/// At most this many user shortcuts are kept; longer shortcut strings are refused (preferences
/// and JSON calls are hostile input).
pub const MAX_KEYS: usize = 1000;
const MAX_LEN: usize = 64;

/// Commands whose built-in key is handled outside the shortcut table and stays as it is: the
/// clipboard keys, Shift ones included, arrive as clipboard events, Delete belongs to the command
/// line, Cmd+Q to the macOS app menu, and Cmd+Shift+F12 always restores the interface.
const FIXED: &[&str] = &["copyclip", "cutclip", "pasteclip", "copybase", "pasteblock", "pastespec", "erase.selection", "ui.quit", "restoreinterface"];

/// The dialog name in `UiState::dialog`.
pub const DIALOG: &str = "shortcuts";

/// Whether two shortcuts are one key press. Outside macOS Ctrl is the command key, and one Ctrl
/// press runs a Ctrl and a Cmd shortcut alike, so they are compared as Cmd.
fn same(a: &KeyboardShortcut, b: &KeyboardShortcut) -> bool {
    let pressed = |m: Modifiers| {
        if !cfg!(target_os = "macos") && (m.ctrl || m.command || m.mac_cmd) {
            Modifiers { ctrl: false, command: true, mac_cmd: false, ..m }
        } else {
            m
        }
    };
    a.logical_key == b.logical_key && pressed(a.modifiers) == pressed(b.modifiers)
}

/// A registry shortcut string ("Cmd+Shift+G", "Alt+4", "F3") as a shortcut; `None` when empty or
/// not understood. Cmd is the command key (Ctrl on Windows and Linux); Ctrl alone is the Control
/// key of macOS, and Cmd+Ctrl both macOS keys.
pub fn parse(s: &str) -> Option<KeyboardShortcut> {
    let mut m = Modifiers::NONE;
    let mut key = None;
    for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" => m |= Modifiers::COMMAND,
            // Control on macOS (on Windows and Linux, Ctrl is written Cmd: it is the command key).
            "ctrl" => m |= Modifiers::CTRL,
            "shift" => m |= Modifiers::SHIFT,
            "alt" | "option" => m |= Modifiers::ALT,
            _ if key.is_none() => key = Some(Key::from_name(part)?),
            _ => return None,
        }
    }
    if m.command && m.ctrl {
        m.mac_cmd = true;
    }
    key.map(|k| KeyboardShortcut::new(m, k))
}

/// A shortcut as a registry string ("Cmd+Shift+G"), the same on every platform: Cmd for the
/// command key, Ctrl for a Control that isn't it (macOS), so [`parse`] gives it back.
pub fn format(m: Modifiers, k: Key) -> String {
    let mut s = String::new();
    if m.command || m.mac_cmd {
        s.push_str("Cmd+");
    }
    if m.ctrl && (m.mac_cmd || !m.command) {
        s.push_str("Ctrl+");
    }
    if m.shift {
        s.push_str("Shift+");
    }
    if m.alt {
        s.push_str("Alt+");
    }
    // "+" and "-" would read as separators.
    s.push_str(match k {
        Key::Plus => "Plus",
        Key::Minus => "Minus",
        k => k.name(),
    });
    s
}

/// Whether `s` can be a user shortcut: with Cmd, Ctrl or Alt, or a function or paging key alone.
/// The keys the drawing area and the command line live on (letters as typing, Space, Enter, Tab,
/// Esc, Delete, Backspace, the arrows), the clipboard keys, Cmd+Q and Cmd+Shift+F12 (restore the
/// interface) never are.
pub fn allowed(s: &KeyboardShortcut) -> bool {
    allowed_on(s, cfg!(target_os = "macos"))
}

fn allowed_on(s: &KeyboardShortcut, mac: bool) -> bool {
    let k = s.logical_key;
    let never =
        [Key::Space, Key::Enter, Key::Tab, Key::Escape, Key::Delete, Key::Backspace, Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight];
    if never.contains(&k) || is_modifier(k) {
        return false;
    }
    let m = s.modifiers;
    let command = m.command || m.ctrl || m.mac_cmd;
    // Cmd+C, X and V arrive as clipboard events whatever else is held (Shift+Cmd+C is Copy with
    // Base Point, Shift+Cmd+V Paste as Block).
    let reserved = command && ([Key::C, Key::X, Key::V].contains(&k) || k == Key::Q && !m.shift && !m.alt) || reserved_for_restore(s, mac);
    let alone_ok = matches!(k, Key::PageUp | Key::PageDown | Key::Home | Key::End) || k.name().starts_with('F') && k.name().len() > 1;
    !reserved && (command || m.alt || alone_ok)
}

fn reserved_for_restore(s: &KeyboardShortcut, mac: bool) -> bool {
    // The restore chord needs the command modifier, which on macOS is Cmd and not Control.
    let m = s.modifiers;
    s.logical_key == crate::menus::restore_shortcut().logical_key && m.shift && !m.alt && (m.command || m.mac_cmd || m.ctrl && !mac)
}

/// Shortcuts are tried most specific first (egui lets a shortcut match with Shift or Alt held on
/// top), so Cmd+Shift+G reaches its own command before Cmd+G does.
pub fn by_specificity<T>(pairs: &mut [(KeyboardShortcut, T)]) {
    let weight = |s: &KeyboardShortcut| {
        let m = s.modifiers;
        u8::from(m.shift) + u8::from(m.alt) + u8::from(m.ctrl && (m.mac_cmd || !m.command)) + u8::from(m.command || m.mac_cmd)
    };
    pairs.sort_by_key(|(s, _)| std::cmp::Reverse(weight(s)));
}

/// CADCraft's own shortcuts: the shortcut table, plus Cmd+8 (QuickCalc), which the shortcut
/// handler reads before a focused text field can take it.
fn defaults() -> Vec<(KeyboardShortcut, &'static str)> {
    let mut v = crate::menus::builtin_shortcuts();
    v.push((KeyboardShortcut::new(Modifiers::COMMAND, Key::Num8), "ui.toggle.quickcalc"));
    v
}

/// The command a built-in shortcut belongs to in the editor: the table runs some commands' UI
/// form (`ui.open` for OPEN), which is the same command for the user.
fn owner(id: &str) -> &str {
    id.strip_prefix("ui.").filter(|c| cadcraft_engine::find_command(c).is_some()).unwrap_or(id)
}

/// The command name in the id of a LISP command (`c:name`, lower case), if `id` is one. The name is
/// one LISP can define; whether a drawing does is asked when the shortcut is pressed.
pub(crate) fn lisp_name(id: &str) -> Option<&str> {
    let bad = |c: char| c.is_whitespace() || c.is_control() || c.is_ascii_uppercase() || "()'\";".contains(c);
    id.strip_prefix("c:").filter(|n| !n.is_empty() && id.len() <= MAX_LEN && !n.contains(bad))
}

fn known(id: &str) -> bool {
    lisp_name(id).is_some() || cadcraft_engine::find_command(id).is_some() || crate::menus::is_ui_command(id)
}

/// The shortcuts in force: the user's first, then CADCraft's own unless the user gave that
/// command another shortcut or gave the key to another command. Most specific first.
pub fn effective(user: &UserKeys) -> Vec<(KeyboardShortcut, String)> {
    let mut out: Vec<(KeyboardShortcut, String)> = Vec::new();
    for (id, key) in user {
        if let Some(s) = parse(key).filter(allowed)
            && !out.iter().any(|(o, _)| same(o, &s))
        {
            out.push((s, id.clone()));
        }
    }
    for (s, id) in defaults() {
        if !user.contains_key(owner(id)) && !out.iter().any(|(o, _)| same(o, &s)) {
            out.push((s, id.to_string()));
        }
    }
    by_specificity(&mut out);
    out
}

/// [`effective`], worked out again only when the user's shortcuts change (the shortcut handler
/// asks every frame).
pub fn effective_cached(ctx: &egui::Context, user: &UserKeys) -> Vec<(KeyboardShortcut, String)> {
    let id = egui::Id::unique("user_keys_effective");
    if let Some((k, v)) = ctx.data(|m| m.get_temp::<(UserKeys, Vec<(KeyboardShortcut, String)>)>(id))
        && k == *user
    {
        return v;
    }
    let v = effective(user);
    ctx.data_mut(|m| m.insert_temp(id, (user.clone(), v.clone())));
    v
}

/// The shortcut a menu or the editor shows for `id`, whose built-in one is `default`: the user's,
/// or the built-in one unless the user gave that key to another command.
pub fn shown(user: &UserKeys, id: &str, default: Option<&str>) -> Option<String> {
    if let Some(k) = user.get(id) {
        return (!k.is_empty()).then(|| k.clone());
    }
    let d = default?;
    let s = parse(d);
    let taken = s.is_some_and(|s| user.iter().any(|(o, k)| o != id && parse(k).is_some_and(|u| same(&u, &s))));
    (!taken).then(|| d.to_string())
}

/// The built-in shortcut a command shows (its registry `key`, or a UI command's).
pub fn default_key(id: &str) -> Option<&'static str> {
    cadcraft_engine::find_command(id).and_then(|c| c.shortcut).or_else(|| crate::menus::UI_COMMANDS.iter().find(|c| c.0 == id).and_then(|c| c.3))
}

/// Give `id` the shortcut `key` ("" removes its shortcut). The commands that had the key, built
/// in or the user's, lose it; they are returned so the caller can say so.
pub fn assign(user: &mut UserKeys, id: &str, key: &str) -> Result<Vec<String>, String> {
    if !known(id) {
        return Err(format!("{id}: unknown command"));
    }
    if FIXED.contains(&id) {
        return Err(format!("{id}: this shortcut can't be changed"));
    }
    let key = key.trim();
    if key.len() > MAX_LEN {
        return Err("shortcut too long".into());
    }
    if user.len() >= MAX_KEYS && !user.contains_key(id) {
        return Err(format!("more than {MAX_KEYS} shortcuts"));
    }
    if key.is_empty() {
        // A LISP command has no built-in shortcut to switch off, so nothing is kept for it.
        if lisp_name(id).is_some() {
            user.remove(id);
        } else {
            user.insert(id.to_string(), String::new());
        }
        return Ok(Vec::new());
    }
    let s = parse(key).ok_or_else(|| format!("{key}: not a shortcut"))?;
    if !allowed(&s) {
        return Err(format!("{key}: needs Ctrl, Alt or a function key"));
    }
    let mut replaced = Vec::new();
    for (other, k) in user.iter_mut() {
        if other != id && parse(k).is_some_and(|o| same(&o, &s)) {
            k.clear();
            replaced.push(other.clone());
        }
    }
    user.retain(|other, k| !k.is_empty() || lisp_name(other).is_none());
    // A built-in owner already lost the key to the user command that had it.
    let held = !replaced.is_empty();
    for (o, other) in defaults() {
        let other = owner(other);
        if !held && other != id && same(&o, &s) && !user.contains_key(other) && !replaced.iter().any(|r| r == other) {
            replaced.push(other.to_string());
        }
    }
    user.insert(id.to_string(), format(s.modifiers, s.logical_key));
    Ok(replaced)
}

/// The user's shortcuts from saved preferences: unknown commands, bad or reserved shortcuts,
/// a shortcut an earlier command already has, and anything past [`MAX_KEYS`] are dropped.
pub fn from_prefs(v: &Value) -> UserKeys {
    from_prefs_reporting(v, |_, _| {})
}

/// Check shortcuts from preferences or a UI state patch and report the first binding lost per reserved chord.
pub(crate) fn load(app: &mut CadApp, v: &Value) -> UserKeys {
    from_prefs_reporting(v, |id, s| {
        if let Some((_, command)) = app.last_restore_shortcut_notices.iter_mut().find(|(previous, _)| same(previous, &s)) {
            if command == id {
                return;
            }
            id.clone_into(command);
        } else {
            app.last_restore_shortcut_notices.push((s, id.to_owned()));
        }
        // Keep the stored modifiers on the web, where the compile target cannot tell us the host OS.
        let modifiers = if cfg!(any(target_os = "macos", target_arch = "wasm32")) { s.modifiers } else { Modifiers::CTRL | Modifiers::SHIFT };
        let shortcut = format(modifiers, s.logical_key);
        let message = crate::i18n::with_language(app.language(), || {
            crate::tf!(
                "{shortcut} is reserved for Restore Interface. Your shortcut for {command} was removed.",
                shortcut = shortcut,
                command = id.to_ascii_uppercase()
            )
        });
        app.session.echo(message);
    })
}

fn from_prefs_reporting(v: &Value, mut removed: impl FnMut(&str, KeyboardShortcut)) -> UserKeys {
    let Some(m) = v.as_object() else { return UserKeys::new() };
    let mac = cfg!(target_os = "macos");
    let mut out = UserKeys::new();
    let mut taken: Vec<KeyboardShortcut> = Vec::new();
    for (id, k) in m.iter().filter_map(|(id, k)| Some((id, k.as_str()?))) {
        if out.len() >= MAX_KEYS {
            break;
        }
        if id.len() > MAX_LEN || k.len() > MAX_LEN || !known(id) || FIXED.contains(&id.as_str()) {
            continue;
        }
        if k.is_empty() {
            if lisp_name(id).is_some() {
                continue;
            }
        } else {
            let Some(s) = parse(k) else { continue };
            let allowed = allowed_on(&s, mac);
            if (!allowed && !reserved_for_restore(&s, mac)) || taken.iter().any(|o| same(o, &s)) {
                continue;
            }
            // A reserved chord can displace only the first command that would have kept it.
            taken.push(s);
            if !allowed {
                removed(id, s);
                continue;
            }
        }
        out.insert(id.clone(), k.to_string());
    }
    out
}

/// `ui.shortcuts`: from a menu or typed, the Keyboard Shortcuts dialog; with parameters
/// `{set?: {command: shortcut or ""}, reset?: bool}` the JSON form, which answers the user's
/// shortcuts and the commands that lost theirs. A command defined in LISP is named `c:name`.
pub fn command(app: &mut CadApp, params: &Value) -> Result<Value, String> {
    if params.is_null() {
        app.ui.dialog = Some(DIALOG.into());
        return Ok(Value::Null);
    }
    let mut keys = app.ui.shortcuts.clone();
    if params.get("reset").and_then(Value::as_bool) == Some(true) {
        keys.clear();
    }
    let mut replaced = Vec::new();
    if let Some(set) = params.get("set") {
        let set = set.as_object().ok_or("`set` must be an object of command: shortcut")?;
        if set.len() > MAX_KEYS {
            return Err(format!("more than {MAX_KEYS} shortcuts"));
        }
        for (id, key) in set {
            let key = key.as_str().ok_or_else(|| format!("{id}: the shortcut must be a string"))?;
            replaced.extend(assign(&mut keys, &id.to_ascii_lowercase(), key)?);
        }
    }
    app.ui.shortcuts = keys;
    Ok(json!({ "shortcuts": app.ui.shortcuts, "replaced": replaced }))
}

const RECORDING: &str = "user_keys_recording";
/// The key whose press ended the recording, until it is released (see `settle_recording`).
const ENDED_BY: &str = "user_keys_recording_ended_by";

/// Whether a shortcut is being recorded, or the key that ended the recording is still down and the
/// user hasn't moved on (see `settle_recording`): every key, and the text a key types (which can
/// come a frame after its press), is the recorder's, and every shortcut stays quiet meanwhile.
pub fn recording(ctx: &egui::Context) -> bool {
    ctx.data(|m| m.get_temp::<String>(egui::Id::unique(RECORDING)).is_some() || m.get_temp::<Key>(egui::Id::unique(ENDED_BY)).is_some())
}

/// Ends a recording in progress. The wait for the release of the key that ended one goes on (see
/// `settle_recording`): if that key is still held when the dialog closes, its autorepeat must not run
/// the shortcut just bound to it.
pub fn stop_recording(ctx: &egui::Context) {
    ctx.data_mut(|m| m.remove::<String>(egui::Id::unique(RECORDING)));
}

/// Once per frame, before anything reads keys: forgets the key that ended the recording once it is
/// no longer down, or when the user moves on (a release and a new press of it in one frame is a
/// fresh press). Repeats that came before that release or move in the frame, such as the held key's
/// last one, are still the recorder's, so they are dropped (a shortcut counts repeats). So is text
/// before the key's own release: it is that key's, come late, or another key's (a held key's repeat,
/// or a key egui has no `Key` for), which is lost once. Before anything else that moves on, and
/// when the key is simply up, text is kept: on the web a key's text comes before its press, so a held
/// letter's repeated text before a fresh key reaches the command line. The main window can
/// miss the release: a key typed in a floating panel's own window is forwarded to it, but not once a
/// field in that window has the keyboard.
///
/// `elsewhere`: a floating panel's own window ran a Copy, Cut or Paste as its command for this
/// frame. The user has moved on there, but this window's events say nothing of when, so unless
/// something in the frame ends the wait first, it ends at the frame's end: a stale repeat in the
/// frame still runs nothing.
pub fn settle_recording(ctx: &egui::Context, elsewhere: bool) {
    let id = egui::Id::unique(ENDED_BY);
    let Some(k) = ctx.data(|m| m.get_temp::<Key>(id)) else { return };
    let ended = ctx.input_mut(|i| {
        let ends = |e: &egui::Event| moves_on(e) || matches!(e, egui::Event::Key { key, pressed: false, .. } if *key == k);
        // With neither in the frame, the key can still be up: the window lost focus, its release came
        // in the frame that ended the recording (whose events the recorder clears), or it never went
        // down in egui (an Escape taken as the window's cancel). Then the whole frame was the wait's.
        let end = i.events.iter().position(ends).or_else(|| (elsewhere || !i.key_down(k)).then_some(i.events.len()));
        let Some(at) = end else { return false };
        let own_release = matches!(i.events.get(at), Some(egui::Event::Key { key, pressed: false, .. }) if *key == k);
        let mut n = 0;
        i.events.retain(|e| {
            n += 1;
            let late_text = own_release && matches!(e, egui::Event::Text(_));
            n > at || !(late_text || matches!(e, egui::Event::Key { pressed: true, repeat: true, .. }))
        });
        true
    });
    if ended {
        ctx.data_mut(|m| m.remove::<Key>(id));
    }
}

/// Whether `event` shows the user has moved on from the key that ended the recording: a key goes
/// down afresh, or a clipboard chord or input method text, which come without a key press. Repeats
/// don't count: neither the held ending key's (egui marks a press of a key it still thinks is down as
/// a repeat) nor those of a key that was already held when the recording ended.
fn moves_on(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key { pressed: true, repeat: false, .. }
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Paste(_)
            | egui::Event::Ime(egui::ImeEvent::Preedit { .. } | egui::ImeEvent::Commit(_))
    )
}

/// Start recording a shortcut for command `id`, as a click on its row in the dialog does.
#[cfg(test)]
pub(crate) fn start_recording(ctx: &egui::Context, id: &str) {
    ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), id.to_string()));
}

/// The commands the editor lists, sorted by the label shown: (id, label, what tells same labels
/// apart: the command name to type, or the menu an interface command sits in). The commands the
/// drawing's LISP defines are among them, and those with a shortcut that this drawing doesn't define.
fn rows(app: &CadApp) -> Vec<(Cow<'static, str>, String, String)> {
    let mut v: Vec<(Cow<'static, str>, String, String)> = Vec::new();
    for c in cadcraft_engine::command_specs() {
        if !c.label.is_empty() && !v.iter().any(|(id, ..)| *id == c.id) {
            v.push((c.id.into(), crate::i18n::t(c.label).to_string(), c.id.to_ascii_uppercase()));
        }
    }
    for (id, label, menu, _) in crate::menus::UI_COMMANDS {
        if !label.is_empty() && !menu.is_empty() && owner(id) == *id && !v.iter().any(|(i, ..)| i == id) {
            let path: Vec<&str> = menu.iter().take(menu.len().saturating_sub(1)).map(|m| crate::i18n::menu(m)).collect();
            v.push(((*id).into(), crate::i18n::t(label).to_string(), path.join(" ▸ ")));
        }
    }
    let defined: BTreeSet<String> = app.session.lisp_commands().iter().map(|n| format!("c:{}", n.to_ascii_lowercase())).collect();
    for id in defined.iter().filter(|id| lisp_name(id).is_some()) {
        v.push((id.clone().into(), label_of(id), crate::tl!("LISP command").to_string()));
    }
    for id in app.ui.shortcuts.keys().filter(|id| lisp_name(id).is_some() && !defined.contains(*id)) {
        v.push((id.clone().into(), label_of(id), crate::tl!("Not in this drawing").to_string()));
    }
    v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
    v
}

fn label_of(id: &str) -> String {
    if let Some(name) = lisp_name(id) {
        return name.to_ascii_uppercase();
    }
    cadcraft_engine::find_command(id)
        .map(|c| crate::i18n::t(c.label).to_string())
        .or_else(|| crate::menus::UI_COMMANDS.iter().find(|c| c.0 == id).map(|c| crate::i18n::t(c.1).to_string()))
        .unwrap_or_else(|| id.to_string())
}

/// Ctrl, Shift, Alt or Super (either side), held with a key, or Caps Lock, Num Lock, Scroll Lock
/// or Fn, which change what keys do: never a shortcut's key.
fn is_modifier(k: Key) -> bool {
    matches!(
        k,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
            | Key::CapsLock
            | Key::NumLock
            | Key::ScrollLock
            | Key::Fn
    )
}

/// The Keyboard Shortcuts dialog: every command with its shortcut, a filter, a click to record a
/// new one. Changes apply at once.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let mac = ctx.os().is_mac();
    let rec_id = egui::Id::unique(RECORDING);
    let filter_id = egui::Id::unique("user_keys_filter");
    let note_id = egui::Id::unique("user_keys_note");
    let mut recording: Option<String> = ctx.data(|m| m.get_temp(rec_id));
    let mut filter: String = ctx.data(|m| m.get_temp(filter_id)).unwrap_or_default();
    let mut note: Option<(String, bool)> = ctx.data(|m| m.get_temp(note_id));
    // A key pressed while recording becomes that command's shortcut; Esc stops recording. Ctrl,
    // Shift, Alt, Super and the lock keys come as keys of their own when pressed: they wait for the
    // key they go with.
    if let Some(id) = recording.clone() {
        let pressed = ctx.input(|inp| {
            inp.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } if !is_modifier(*key) => Some((*key, *modifiers)),
                _ => None,
            })
        });
        // An Escape with nothing focused is the window's cancel, which the runtime keeps out of egui's events.
        let pressed = pressed.or_else(|| crate::framework::window_cancel_pending(ctx).then_some((Key::Escape, egui::Modifiers::NONE)));
        if let Some((k, m)) = pressed {
            if k != Key::Escape {
                note = Some(match assign(&mut app.ui.shortcuts, &id, &format(m, k)) {
                    Ok(lost) if lost.is_empty() => (String::new(), false),
                    Ok(lost) => {
                        let names: Vec<String> = lost.iter().map(|l| label_of(l)).collect();
                        (crate::tf!("Replaces the shortcut of {commands}", commands = names.join(", ")), false)
                    }
                    Err(_) => (crate::tl!("Needs Ctrl, Alt or a function key").to_string(), true),
                });
            }
            recording = None;
            ctx.input_mut(|inp| inp.events.clear());
            ctx.data_mut(|m| m.insert_temp(egui::Id::unique(ENDED_BY), k));
        }
    }
    let mut reset_all = false;
    // Recording must leave the drawing available for selection and in-place editing.
    crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique("shortcuts_dialog"),
        Dialog::new(crate::tl!("Keyboard Shortcuts"))
            .opened(Bind::bound(open))
            .resizable(true)
            .first_place(ctx.content_rect().right_top(), egui::Align2::RIGHT_TOP)
            .overlay(|layer| layer.size(vec2(600.0, 488.0))),
        |ui| {
            ui.horizontal(|ui| {
                let label = Text::new(crate::tl!("Filter")).show(ui);
                TextField::new(crate::tl!("Filter"), Bind::bound(&mut filter))
                    .limit(None)
                    .width_chars(34)
                    .keeps_on_escape()
                    .show(ui)
                    .response
                    .labelled_by(label.id);
            });
            let f = filter.trim().to_lowercase();
            let rows: Vec<(Cow<'static, str>, String, String)> = rows(app)
                .into_iter()
                .filter(|(_, label, detail)| f.is_empty() || label.to_lowercase().contains(&f) || detail.to_lowercase().contains(&f))
                .collect();
            let row_h = ui.spacing().interact_size.y.max(24.0) + 4.0;
            egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show_rows(ui, row_h, rows.len(), |ui, range| {
                for (id, label, detail) in rows.get(range).unwrap_or_default() {
                    let id = id.as_ref();
                    ui.horizontal(|ui| {
                        let cell = |ui: &mut egui::Ui, w: f32, text: Text| {
                            ui.allocate_ui_with_layout(vec2(w, row_h - 4.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_width(w);
                                text.elide(craft::ui::display::Elide::End).show(ui);
                            });
                        };
                        cell(ui, 190.0, Text::new(label.clone()));
                        cell(ui, 140.0, Text::new(detail.clone()).shade(Shade::Muted).role(TypeRole::Caption));
                        let fixed = FIXED.contains(&id);
                        let key = shown(&app.ui.shortcuts, id, default_key(id));
                        let text = if recording.as_deref() == Some(id) {
                            crate::tl!("Press the keys").to_string()
                        } else {
                            key.as_deref().map_or_else(|| crate::tl!("None").to_string(), |k| crate::menus::shortcut_label(k, mac))
                        };
                        let (rect, _) = ui.allocate_exact_size(vec2(120.0, row_h - 4.0), egui::Sense::hover());
                        // Keep the editable shortcut distinct from the two columns of plain text.
                        let recorder = craft::ui::runtime::env::with_env(
                            ui,
                            |overrides| {
                                overrides.values.set(craft::ui::buttons::TextToggleLook::new(craft::ui::buttons::ActiveLook::Solid));
                            },
                            |ui| ToggleButton::new(text, Bind::given(recording.as_deref() == Some(id))).id_salt(id).enabled(!fixed).show_at(ui, rect),
                        );
                        if recorder.clicks > 0 {
                            // The next key belongs to the recorder, even if the filter was editing.
                            ctx.memory_mut(|memory| memory.stop_text_input());
                            recording = Some(id.to_string());
                            note = None;
                        }
                        if !fixed && key.is_some() && Button::new(crate::tl!("Clear")).size(craft::theme::ControlSize::Sm).show(ui).clicked() {
                            let _ = assign(&mut app.ui.shortcuts, id, "");
                        }
                        if app.ui.shortcuts.contains_key(id)
                            && lisp_name(id).is_none()
                            && Button::new(crate::tl!("Default"))
                                .size(craft::theme::ControlSize::Sm)
                                .show(ui)
                                .response
                                .on_hover_text(crate::tl!("Back to CADCraft's shortcut"))
                                .clicked()
                        {
                            app.ui.shortcuts.remove(id);
                        }
                    });
                }
            });
            match &note {
                Some((n, true)) => {
                    Text::new(n.as_str().to_string()).tone(Tone::Warn).show(ui);
                }
                Some((n, false)) if !n.is_empty() => {
                    Text::new(n.as_str().to_string()).shade(Shade::Muted).show(ui);
                }
                _ => {}
            }
            crate::dialogs::rule(ui);
            ui.horizontal(|ui| {
                reset_all = Button::new(crate::tl!("Reset to Defaults")).show(ui).clicked();
            });
            Text::new(crate::tl!("A shortcut you give wins over CADCraft's own. Changes apply at once and are kept for next time."))
                .shade(Shade::Muted)
                .role(TypeRole::Caption)
                .show(ui);
        },
    );
    if reset_all {
        app.ui.shortcuts.clear();
        note = None;
    }
    if !*open {
        recording = None;
        note = None;
    }
    ctx.data_mut(|m| {
        match &recording {
            Some(r) => {
                m.insert_temp(rec_id, r.clone());
            }
            None => {
                m.remove::<String>(rec_id);
            }
        }
        m.insert_temp(filter_id, filter);
        match note {
            Some(n) => {
                m.insert_temp(note_id, n);
            }
            None => {
                m.remove::<(String, bool)>(note_id);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;

    fn app() -> CadApp {
        CadApp::new(Session::new(), crate::Services::default())
    }

    fn key(s: &str) -> KeyboardShortcut {
        parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    fn runs(user: &UserKeys, s: &str) -> Option<String> {
        effective(user).into_iter().find(|(o, _)| same(o, &key(s))).map(|(_, id)| id)
    }

    #[test]
    fn shortcut_strings_round_trip() {
        for s in ["Cmd+Shift+G", "Cmd+4", "F3", "Alt+PageUp", "Cmd+Plus", "Cmd+Minus", "Ctrl+K", "Cmd+Ctrl+K"] {
            let k = key(s);
            assert_eq!(format(k.modifiers, k.logical_key), s);
        }
        // Keys as egui reports them: Ctrl on Linux and Windows is the command key; macOS Control
        // and Command+Control keep their Control.
        let linux_ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let mac_ctrl = Modifiers { ctrl: true, ..Modifiers::NONE };
        let mac_cmd_ctrl = Modifiers { ctrl: true, command: true, mac_cmd: true, ..Modifiers::NONE };
        assert_eq!(format(linux_ctrl, Key::K), "Cmd+K");
        assert_eq!(format(mac_ctrl, Key::K), "Ctrl+K");
        assert_eq!(format(mac_cmd_ctrl, Key::K), "Cmd+Ctrl+K");
        assert!(parse("").is_none() && parse("Cmd+").is_none() && parse("Cmd+G+H").is_none() && parse("Hyper+G").is_none());
    }

    #[test]
    fn typing_keys_clipboard_keys_and_quit_are_never_user_shortcuts() {
        for s in [
            "L",
            "Shift+L",
            "Space",
            "Enter",
            "Escape",
            "Cmd+C",
            "Cmd+V",
            "Cmd+X",
            "Cmd+Shift+C",
            "Cmd+Shift+V",
            "Cmd+Alt+C",
            "Cmd+Alt+X",
            "Cmd+Alt+V",
            "Cmd+Q",
            "ArrowUp",
            "Delete",
        ] {
            assert!(!allowed(&key(s)), "{s}");
        }
        for s in ["Cmd+ControlLeft", "Cmd+CapsLock", "Alt+NumLock", "Cmd+Fn"] {
            assert!(!allowed(&key(s)), "{s}");
        }
        for s in ["Cmd+L", "Alt+L", "F4", "PageDown", "Cmd+Shift+Q", "Ctrl+K"] {
            assert!(allowed(&key(s)), "{s}");
        }
    }

    #[test]
    fn any_command_gets_a_shortcut_and_it_runs_it() {
        let mut user = UserKeys::new();
        assert_eq!(assign(&mut user, "line", "Cmd+L"), Ok(vec![]));
        assert_eq!(runs(&user, "Cmd+L").as_deref(), Some("line"));
        // The built-in ones are untouched.
        assert_eq!(runs(&user, "Cmd+S").as_deref(), Some("qsave"));
        assert_eq!(runs(&UserKeys::new(), "Cmd+L"), None);
    }

    #[test]
    fn control_and_command_control_shortcuts_keep_their_control() {
        let mut user = UserKeys::new();
        assert_eq!(assign(&mut user, "line", "Ctrl+J"), Ok(vec![]));
        // Outside macOS both are one Ctrl press, so Circle takes it from Line.
        let lost = if cfg!(target_os = "macos") { vec![] } else { vec!["line".to_string()] };
        assert_eq!(assign(&mut user, "circle", "Cmd+Ctrl+J"), Ok(lost));
        assert_eq!(user.get("circle").map(String::as_str), Some("Cmd+Ctrl+J"));
        let eff = effective(&user);
        let of = |id: &str| eff.iter().find(|(_, i)| i == id).map(|(s, _)| s.modifiers);
        assert_eq!(of("circle"), Some(Modifiers { ctrl: true, command: true, mac_cmd: true, ..Modifiers::NONE }));
        if cfg!(target_os = "macos") {
            assert_eq!(user.get("line").map(String::as_str), Some("Ctrl+J"));
            assert_eq!(of("line"), Some(Modifiers::CTRL));
            // Command+Control+J is tried before Control+J, which it holds too.
            let at = |id: &str| eff.iter().position(|(_, i)| i == id);
            assert!(at("circle") < at("line"));
        }
    }

    #[test]
    fn a_user_shortcut_wins_over_a_built_in_one_and_says_which() {
        let mut user = UserKeys::new();
        assert_eq!(assign(&mut user, "line", "Cmd+P"), Ok(vec!["plot".to_string()]));
        assert_eq!(runs(&user, "Cmd+P").as_deref(), Some("line"));
        assert_eq!(shown(&user, "plot", default_key("plot")), None, "Plot no longer shows Cmd+P");
        assert_eq!(shown(&user, "line", default_key("line")).as_deref(), Some("Cmd+P"));
        // Given to a third command, the first user one loses it too.
        assert_eq!(assign(&mut user, "circle", "Cmd+P"), Ok(vec!["line".to_string()]));
        assert_eq!(runs(&user, "Cmd+P").as_deref(), Some("circle"));
        assert_eq!(shown(&user, "line", default_key("line")), None);
        // A table entry that runs a command's UI form belongs to that command (Cmd+O, OPEN).
        assert_eq!(assign(&mut user, "line", "Cmd+O"), Ok(vec!["open".to_string()]));
        assert_eq!(assign(&mut user, "line", "Cmd+8"), Ok(vec!["ui.toggle.quickcalc".to_string()]));
    }

    /// On Windows and Linux one Ctrl press runs a Ctrl and a Cmd shortcut alike, so they are one
    /// key: giving it takes it from the command that had it, and preferences keep it once.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn ctrl_and_cmd_are_one_key_outside_macos() {
        let mut user = UserKeys::new();
        assert_eq!(assign(&mut user, "line", "Ctrl+P"), Ok(vec!["plot".to_string()]));
        assert_eq!(runs(&user, "Cmd+P").as_deref(), Some("line"));
        assert_eq!(assign(&mut user, "circle", "Cmd+P"), Ok(vec!["line".to_string()]));
        let user = from_prefs(&json!({"circle": "Cmd+K", "line": "Ctrl+K"}));
        assert_eq!(user.values().filter(|k| !k.is_empty()).count(), 1, "{user:?}");
    }

    #[test]
    fn a_new_shortcut_replaces_the_commands_own_and_clear_removes_it() {
        let mut user = UserKeys::new();
        assert_eq!(assign(&mut user, "qsave", "Cmd+Shift+K"), Ok(vec![]));
        assert_eq!(runs(&user, "Cmd+S"), None, "Save's own Cmd+S is replaced");
        assert_eq!(runs(&user, "Cmd+Shift+K").as_deref(), Some("qsave"));
        assert_eq!(assign(&mut user, "plot", ""), Ok(vec![]));
        assert_eq!(runs(&user, "Cmd+P"), None);
        assert_eq!(shown(&user, "plot", default_key("plot")), None);
        // OPEN through its UI form: its Cmd+O goes when OPEN gets another key.
        assert_eq!(assign(&mut user, "open", "F4"), Ok(vec![]));
        assert_eq!(runs(&user, "Cmd+O"), None);
    }

    #[test]
    fn bad_shortcuts_and_commands_are_refused() {
        let mut user = UserKeys::new();
        assert!(assign(&mut user, "nosuchcommand", "Cmd+L").is_err());
        assert!(assign(&mut user, "line", "L").is_err());
        assert!(assign(&mut user, "line", "Cmd+Nothing").is_err());
        assert!(assign(&mut user, "line", &"Cmd+".repeat(1000)).is_err());
        assert!(assign(&mut user, "copyclip", "Cmd+K").is_err(), "the clipboard keys stay");
        assert!(assign(&mut user, "pasteblock", "Cmd+K").is_err(), "Shift+Cmd+V is a clipboard event too");
        assert!(user.is_empty());
    }

    #[test]
    fn a_lisp_command_that_loses_its_key_leaves_nothing_and_bad_names_are_refused() {
        let mut user = UserKeys::new();
        assert_eq!(assign(&mut user, "c:grab", "F4"), Ok(vec![]));
        assert_eq!(assign(&mut user, "line", "F4"), Ok(vec!["c:grab".to_string()]));
        assert_eq!(user, UserKeys::from([("line".to_string(), "F4".to_string())]));
        let long = format!("c:{}", "x".repeat(5000));
        for id in ["c:", "c:a b", "c:(quit)", "c:a\nb", long.as_str()] {
            assert!(assign(&mut user, id, "F6").is_err(), "{id}");
            assert!(from_prefs(&json!({ id: "F6" })).is_empty(), "{id}");
        }
    }

    #[test]
    fn the_json_form_sets_resets_and_never_opens_the_dialog() {
        let mut app = app();
        let v = app.run("ui.shortcuts", json!({"set": {"LINE": "Cmd+P"}})).unwrap();
        assert_eq!(v["shortcuts"], json!({"line": "Cmd+P"}));
        assert_eq!(v["replaced"], json!(["plot"]));
        assert_eq!(app.ui.dialog, None);
        assert!(app.run("ui.shortcuts", json!({"set": {"line": 3}})).is_err());
        assert!(app.run("ui.shortcuts", json!({"set": "Cmd+P"})).is_err());
        assert_eq!(app.ui.shortcuts.get("line").map(String::as_str), Some("Cmd+P"), "a refused call changes nothing");
        let v = app.run("ui.shortcuts", json!({"reset": true})).unwrap();
        assert_eq!(v["shortcuts"], json!({}));
        app.start("ui.shortcuts");
        assert_eq!(app.ui.dialog.as_deref(), Some(DIALOG));
    }

    #[test]
    fn shortcuts_are_kept_with_the_preferences_and_hostile_ones_dropped() {
        let mut a = app();
        let _ = a.run("ui.shortcuts", json!({"set": {"line": "Cmd+L", "plot": ""}}));
        let mut b = app();
        b.load_prefs(&a.prefs_json());
        assert_eq!(b.ui.shortcuts, a.ui.shortcuts);
        let hostile =
            json!({"shortcuts": {"line": "L", "nosuch": "Cmd+K", "copyclip": "Cmd+K", "circle": 5, "arc": "Cmd+K", "x".repeat(5000): "Cmd+J"}});
        let mut c = app();
        c.load_prefs(&hostile.to_string());
        assert_eq!(c.ui.shortcuts, UserKeys::from([("arc".to_string(), "Cmd+K".to_string())]));
        let many: serde_json::Map<String, Value> = (0..5000).map(|i| (format!("c{i}"), json!("Cmd+K"))).collect();
        c.load_prefs(&json!({ "shortcuts": many }).to_string());
        assert!(c.ui.shortcuts.len() <= MAX_KEYS);
        c.load_prefs(r#"{"shortcuts": "Cmd+K"}"#);
        // One key for two commands (an edited file): the first keeps it, the other is dropped.
        c.load_prefs(r#"{"shortcuts": {"arc": "Cmd+K", "line": "Cmd+K", "circle": "Cmd+J"}}"#);
        assert_eq!(c.ui.shortcuts, UserKeys::from([("arc".to_string(), "Cmd+K".to_string()), ("circle".to_string(), "Cmd+J".to_string())]));
    }

    #[test]
    fn the_restore_key_is_reserved() {
        for mac in [false, true] {
            assert!(!allowed_on(&key("Cmd+Shift+F12"), mac), "mac: {mac}");
            assert!(!allowed_on(&key("Cmd+Ctrl+Shift+F12"), mac), "mac: {mac}");
        }
        // Outside macOS Ctrl is the command key; on macOS Control+Shift+F12 is another key press,
        // which restores nothing and stays the user's.
        assert!(!allowed_on(&key("Ctrl+Shift+F12"), false));
        assert!(allowed_on(&key("Ctrl+Shift+F12"), true));
        assert_eq!(allowed(&key("Ctrl+Shift+F12")), cfg!(target_os = "macos"));
        for free in ["Cmd+F12", "Shift+Cmd+F11", "Alt+F12"] {
            assert!(allowed(&key(free)), "{free}");
        }
        // No other built-in shortcut is the same key press on this platform.
        let restore = crate::menus::restore_shortcut();
        let same_key: Vec<_> = defaults().into_iter().filter(|(s, _)| same(s, &restore)).map(|(_, id)| id).collect();
        assert_eq!(same_key, ["restoreinterface"]);
    }

    /// Window ▸ Reset Palettes puts the palettes back, not the user's shortcuts.
    #[test]
    fn reset_palettes_keeps_the_users_shortcuts() {
        let mut app = app();
        let _ = app.run("ui.shortcuts", json!({"set": {"line": "Cmd+L"}}));
        app.run("ui.resetpalettes", json!({})).unwrap();
        assert_eq!(app.ui.shortcuts, UserKeys::from([("line".to_string(), "Cmd+L".to_string())]));
    }

    #[test]
    fn the_menus_show_the_shortcut_in_force() {
        let mut app = app();
        let _ = app.run("ui.shortcuts", json!({"set": {"line": "Cmd+P"}}));
        let mut found = (None, None);
        fn walk(es: &[crate::menus::Entry], found: &mut (Option<Option<String>>, Option<Option<String>>)) {
            for e in es {
                match e {
                    crate::menus::Entry::Item { id, shortcut, .. } if id == "line" => found.0 = Some(shortcut.clone()),
                    crate::menus::Entry::Item { id, shortcut, .. } if id == "plot" => found.1 = Some(shortcut.clone()),
                    crate::menus::Entry::Sub { children, .. } => walk(children, found),
                    _ => {}
                }
            }
        }
        for (_, es) in crate::menus::tree(&app) {
            walk(&es, &mut found);
        }
        assert_eq!(found, (Some(Some("Cmd+P".into())), Some(None)));
    }

    #[test]
    fn a_recorded_key_runs_its_command_and_quiets_shortcuts_while_recording() {
        let ctx = egui::Context::default();
        let mut app = app();
        let _ = app.run("ui.shortcuts", json!({"set": {"line": "F4"}}));
        let press = |key: Key| egui::RawInput {
            events: vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(press(Key::F4), |ui| crate::menus::shortcuts(&mut app, ui.ctx()));
        out.textures_delta.clear();
        assert_eq!(app.session.summary()["running"], json!("line"));
        app.session.cancel();
        // Recording in the dialog: F4 becomes the recorded key, nothing runs.
        app.ui.dialog = Some(DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
        let mut out = ctx.run_ui(press(Key::F6), |ui| {
            crate::menus::shortcuts(&mut app, ui.ctx());
            let mut open = true;
            dialog(&mut app, ui.ctx(), &mut open);
        });
        out.textures_delta.clear();
        assert_eq!(app.session.summary()["running"], Value::Null);
        assert_eq!(app.ui.shortcuts.get("circle").map(String::as_str), Some("F6"));
        // F6 stays the recorder's until it is released.
        assert!(recording(&ctx));
        let release = egui::RawInput {
            events: vec![egui::Event::Key { key: Key::F6, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(release, |ui| crate::menus::shortcuts(&mut app, ui.ctx()));
        out.textures_delta.clear();
        assert!(!recording(&ctx));
        assert_eq!(app.session.summary()["running"], Value::Null, "the release runs nothing");
    }

    /// The key that ended a recording stays the recorder's while it is held, and is forgotten on
    /// its release, also when the same key goes down again in that frame.
    #[test]
    fn the_key_that_ended_a_recording_is_forgotten_on_its_release() {
        let ctx = egui::Context::default();
        let a = |pressed| egui::Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let frame = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| settle_recording(ui.ctx(), false));
            out.textures_delta.clear();
        };
        frame(vec![a(true)]);
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(ENDED_BY), Key::A));
        frame(vec![]);
        assert!(recording(&ctx), "held: still the recorder's");
        frame(vec![a(false), a(true)]);
        assert!(!recording(&ctx), "released and pressed again: the new press is the user's");
    }

    /// A release the main window never gets (the key ended the recording from a floating panel's
    /// own window, which then gave the keyboard to one of its fields) keeps the ending key down
    /// there. The next key, clipboard chord or input method text hands the keys back; closing the
    /// dialog doesn't.
    #[test]
    fn a_lost_release_of_the_ending_key_does_not_keep_the_keys() {
        let key = |key: Key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let ended_by_f6 = |app: &mut CadApp| {
            let ctx = egui::Context::default();
            app.ui.dialog = Some(DIALOG.into());
            ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
            let mut out = ctx.run_ui(egui::RawInput { events: vec![key(Key::F6)], ..Default::default() }, |ui| {
                crate::menus::shortcuts(app, ui.ctx());
                let mut open = true;
                dialog(app, ui.ctx(), &mut open);
            });
            out.textures_delta.clear();
            assert_eq!(app.ui.shortcuts.get("circle").map(String::as_str), Some("F6"));
            ctx
        };
        let frame = |app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| crate::menus::shortcuts(app, ui.ctx()));
            out.textures_delta.clear();
        };
        // Another key: the user has moved on, and that key is theirs at once.
        let mut one = app();
        let _ = one.run("ui.shortcuts", json!({"set": {"line": "F4"}}));
        let ctx = ended_by_f6(&mut one);
        frame(&mut one, &ctx, vec![]);
        assert!(recording(&ctx), "F6 still down, no release came");
        frame(&mut one, &ctx, vec![egui::Event::Key { key: Key::F6, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE }]);
        assert!(recording(&ctx), "F6's own repeat is not moving on");
        assert_eq!(one.session.summary()["running"], Value::Null, "and runs nothing");
        frame(&mut one, &ctx, vec![key(Key::F4)]);
        assert!(!recording(&ctx), "another key ends the wait for F6's release");
        assert_eq!(one.session.summary()["running"], json!("line"), "and runs its command");
        // F6's repeat and a fresh key in one frame: the repeat came while the keys were still the
        // recorder's, so it runs nothing; the fresh key ends the wait. Its text comes first, as on the web.
        let mut five = app();
        let ctx = ended_by_f6(&mut five);
        let f6_repeat_of = || egui::Event::Key { key: Key::F6, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE };
        let events = vec![f6_repeat_of(), egui::Event::Text("a".into()), key(Key::A)];
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            crate::menus::shortcuts(&mut five, ui.ctx());
            crate::cmdline::keyboard(&mut five, ui.ctx());
        });
        out.textures_delta.clear();
        assert!(!recording(&ctx), "the fresh key ends the wait");
        assert_eq!(five.session.summary()["running"], Value::Null, "F6's repeat before it runs nothing");
        assert_eq!(five.cmd.buffer, "a", "and the fresh key's text is typed");
        // F6's last repeat and its release in one frame: the repeat is still the recorder's.
        let mut six = app();
        let ctx = ended_by_f6(&mut six);
        let f6_up = egui::Event::Key { key: Key::F6, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        frame(&mut six, &ctx, vec![f6_repeat_of(), f6_up]);
        assert!(!recording(&ctx), "the release ends the wait");
        assert_eq!(six.session.summary()["running"], Value::Null, "F6's repeat before it runs nothing");
        // F4, held since before F6 ended the recording, repeats after F6's release in the same frame:
        // that repeat comes after the wait ended, so it is the user's and runs F4's command.
        let mut seven = app();
        let ctx = egui::Context::default();
        frame(&mut seven, &ctx, vec![key(Key::F4)]);
        let _ = seven.run("ui.shortcuts", json!({"set": {"line": "F4"}}));
        seven.ui.dialog = Some(DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
        let mut out = ctx.run_ui(egui::RawInput { events: vec![key(Key::F6)], ..Default::default() }, |ui| {
            crate::menus::shortcuts(&mut seven, ui.ctx());
            let mut open = true;
            dialog(&mut seven, ui.ctx(), &mut open);
        });
        out.textures_delta.clear();
        assert_eq!(seven.session.summary()["running"], Value::Null, "F4 went down before it was bound");
        let f6_up = egui::Event::Key { key: Key::F6, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        frame(&mut seven, &ctx, vec![f6_up, key(Key::F4)]);
        assert!(!recording(&ctx), "F6's release ends the wait");
        assert_eq!(seven.session.summary()["running"], json!("line"), "F4's repeat after F6's release runs its command");
        // The window losing focus, which forgets every key down without a release; F6's repeat before
        // it is still the recorder's.
        let mut eight = app();
        let ctx = ended_by_f6(&mut eight);
        frame(&mut eight, &ctx, vec![f6_repeat_of(), egui::Event::WindowFocused(false)]);
        assert!(!recording(&ctx), "losing focus ends the wait");
        assert_eq!(eight.session.summary()["running"], Value::Null, "F6's repeat before it runs nothing");
        // A tap whose press and release come in one frame: the recorder clears that frame's events,
        // release included, so no release ever reaches the wait; F6 is no longer down, which ends it.
        let mut nine = app();
        let ctx = egui::Context::default();
        nine.ui.dialog = Some(DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
        let f6_up = egui::Event::Key { key: Key::F6, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        let mut out = ctx.run_ui(egui::RawInput { events: vec![key(Key::F6), f6_up], ..Default::default() }, |ui| {
            crate::menus::shortcuts(&mut nine, ui.ctx());
            let mut open = true;
            dialog(&mut nine, ui.ctx(), &mut open);
        });
        out.textures_delta.clear();
        assert_eq!(nine.ui.shortcuts.get("circle").map(String::as_str), Some("F6"));
        frame(&mut nine, &ctx, vec![]);
        assert!(!recording(&ctx), "F6 is up, so the wait ends without a release event");
        // An Escape taken as the window's cancel never goes down in egui (the recorder then waits for
        // Escape, as it does here), so it is never down to begin with.
        let mut ten = app();
        let ctx = egui::Context::default();
        ten.ui.dialog = Some(DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(ENDED_BY), Key::Escape));
        frame(&mut ten, &ctx, vec![]);
        assert!(!recording(&ctx), "an Escape that was never down ends the wait at once");
        // A clipboard chord, which comes without a key press.
        let mut two = app();
        let ctx = ended_by_f6(&mut two);
        frame(&mut two, &ctx, vec![egui::Event::Copy]);
        assert!(!recording(&ctx), "a clipboard chord ends the wait");
        // Typing through an input method, whose key presses the platform keeps to itself.
        let mut four = app();
        let ctx = ended_by_f6(&mut four);
        frame(&mut four, &ctx, vec![egui::Event::Ime(egui::ImeEvent::Commit("中".into()))]);
        assert!(!recording(&ctx), "input method text ends the wait");
        // Closing the dialog: the key may still be held, so the wait goes on until the next key.
        let mut three = app();
        let _ = three.run("ui.shortcuts", json!({"set": {"line": "F4"}}));
        let ctx = ended_by_f6(&mut three);
        three.ui.dialog = None;
        frame(&mut three, &ctx, vec![]);
        assert!(recording(&ctx), "closing the dialog keeps the wait for F6's release");
        frame(&mut three, &ctx, vec![key(Key::F4)]);
        assert!(!recording(&ctx), "another key still ends it");
        assert_eq!(three.session.summary()["running"], json!("line"), "and runs its command");
    }

    /// Closing the dialog with the mouse while the key that was just recorded is still held: its
    /// autorepeat must not run the command it was bound to. Once it is released, a fresh press does.
    /// Closing it before any key ends the recording.
    #[test]
    fn closing_the_dialog_while_the_recorded_key_is_held_keeps_its_repeat_quiet() {
        let f6 = |pressed, repeat| egui::Event::Key { key: Key::F6, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE };
        let mut app = app();
        let ctx = egui::Context::default();
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::menus::shortcuts(&mut app, ui.ctx()));
        out.textures_delta.clear();
        assert!(!recording(&ctx), "closing the dialog before any key ends the recording");
        app.ui.dialog = Some(DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
        let mut out = ctx.run_ui(egui::RawInput { events: vec![f6(true, false)], ..Default::default() }, |ui| {
            crate::menus::shortcuts(&mut app, ui.ctx());
            let mut open = true;
            dialog(&mut app, ui.ctx(), &mut open);
        });
        out.textures_delta.clear();
        assert_eq!(app.ui.shortcuts.get("circle").map(String::as_str), Some("F6"));
        let frame = |app: &mut CadApp, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| crate::menus::shortcuts(app, ui.ctx()));
            out.textures_delta.clear();
        };
        app.ui.dialog = None;
        frame(&mut app, vec![]);
        frame(&mut app, vec![f6(true, true)]);
        assert_eq!(app.session.summary()["running"], Value::Null, "the held key's repeat after the dialog closed runs nothing");
        frame(&mut app, vec![f6(false, false)]);
        assert!(!recording(&ctx), "its release hands the keys back");
        frame(&mut app, vec![f6(true, false)]);
        assert_eq!(app.session.summary()["running"], json!("circle"), "a fresh press runs the new shortcut");
    }

    /// Copy, Cut and Paste that a floating panel's own window ran as its commands come as queued
    /// edits, not as this window's input. One that comes while the recorder still waits for the key
    /// that ended it (its release missed, or the key still held) is the user moving on, as the same
    /// chord in this window is: it runs, while a stale repeat of that key in the same frame runs nothing.
    #[test]
    fn a_floating_window_s_copy_during_the_wait_runs_and_the_stale_repeat_does_not() {
        let f6 = |pressed, repeat| egui::Event::Key { key: Key::F6, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE };
        let mut app = app();
        app.run("circle", json!({"center": [0, 0], "radius": 1})).unwrap();
        let all: Vec<_> = app.session.doc().unwrap().model.iter().map(|e| e.handle).collect();
        app.session.set_selection(all);
        let ctx = egui::Context::default();
        app.ui.dialog = Some(DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
        let mut out = ctx.run_ui(egui::RawInput { events: vec![f6(true, false)], ..Default::default() }, |ui| {
            crate::menus::shortcuts(&mut app, ui.ctx());
            let mut open = true;
            dialog(&mut app, ui.ctx(), &mut open);
        });
        out.textures_delta.clear();
        assert_eq!(app.ui.shortcuts.get("circle").map(String::as_str), Some("F6"));
        let frame = |app: &mut CadApp, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| crate::menus::shortcuts(app, ui.ctx()));
            out.textures_delta.clear();
        };
        app.ui.dialog = None;
        frame(&mut app, vec![]);
        assert!(recording(&ctx), "F6 is still down, so the wait goes on once the dialog is closed");
        assert!(app.session.clipboard.is_empty());
        app.fired_edits.push(egui::Event::Copy);
        frame(&mut app, vec![f6(true, true)]);
        assert!(!app.session.clipboard.is_empty(), "the floating window's Copy runs");
        assert_ne!(app.session.summary()["running"], json!("circle"), "F6's stale repeat in that frame runs nothing");
        assert!(!recording(&ctx), "and the keys are the user's again");
    }

    /// A letter ends the recording (it is refused as a shortcut). If its text comes a frame later,
    /// together with its release, the text is still the recorder's. A fresh key's text, which on the
    /// web comes just before its press, is the user's.
    #[test]
    fn the_ending_key_s_text_with_its_release_stays_the_recorder_s() {
        let key = |key: Key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let ended_by_a = |app: &mut CadApp| {
            let ctx = egui::Context::default();
            app.ui.dialog = Some(DIALOG.into());
            ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
            let mut out = ctx.run_ui(egui::RawInput { events: vec![key(Key::A, true)], ..Default::default() }, |ui| {
                crate::menus::shortcuts(app, ui.ctx());
                let mut open = true;
                dialog(app, ui.ctx(), &mut open);
            });
            out.textures_delta.clear();
            assert!(recording(&ctx), "A is held");
            ctx
        };
        let frame = |app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                crate::menus::shortcuts(app, ui.ctx());
                crate::cmdline::keyboard(app, ui.ctx());
            });
            out.textures_delta.clear();
        };
        let mut late = app();
        let ctx = ended_by_a(&mut late);
        frame(&mut late, &ctx, vec![egui::Event::Text("a".into()), key(Key::A, false)]);
        assert!(!recording(&ctx), "the release ends the wait");
        assert_eq!(late.cmd.buffer, "", "A's text before its release is not typed");
        frame(&mut late, &ctx, vec![egui::Event::Text("b".into())]);
        assert_eq!(late.cmd.buffer, "b", "typing after the release reaches the command line");
        let mut fresh = app();
        let ctx = ended_by_a(&mut fresh);
        frame(&mut fresh, &ctx, vec![egui::Event::Text("b".into()), key(Key::B, true)]);
        assert!(!recording(&ctx), "a fresh key ends the wait");
        assert_eq!(fresh.cmd.buffer, "b", "and its text before its press is typed");
    }

    /// Ctrl+Shift+L recorded: Ctrl, Shift and Caps Lock come as keys of their own before L, and the
    /// shortcut is Ctrl+Shift+L, not the Ctrl key alone ("Cmd+ControlLeft") nor "Cmd+CapsLock".
    #[test]
    fn a_modifier_pressed_first_waits_for_its_key() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.ui.dialog = Some(DIALOG.into());
        ctx.data_mut(|m| m.insert_temp(egui::Id::unique(RECORDING), "circle".to_string()));
        let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let ctrl_shift = Modifiers { shift: true, ..ctrl };
        let key = |key: Key, modifiers: Modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut frame = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                let mut open = true;
                dialog(&mut app, ui.ctx(), &mut open);
            });
            out.textures_delta.clear();
        };
        frame(vec![key(Key::ControlLeft, ctrl)]);
        frame(vec![key(Key::ShiftLeft, ctrl_shift)]);
        frame(vec![key(Key::CapsLock, ctrl_shift)]);
        assert!(recording(&ctx), "still waiting for the key");
        frame(vec![key(Key::L, ctrl_shift)]);
        assert_eq!(app.ui.shortcuts.get("circle").map(String::as_str), Some("Cmd+Shift+L"));
        assert!(!recording(&ctx));
    }
}
