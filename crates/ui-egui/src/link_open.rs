//! Opening an object's hyperlink. The drawing says where it leads, so a page or another drawing is
//! opened only once the user has seen the whole address and agreed; what the address may be is up
//! to [`cadcraft_engine::cmd::link_target_of`].

use std::path::{Path, PathBuf};

use cadcraft_engine::cmd::{LinkTarget, go_to_place, link_target_of};
use craft::ui::dialog::{DialogId, DialogResult, PromptChoice, StandardPrompt};
use serde_json::Value;

use crate::CadApp;

const ID: &str = "hyperlink.open";

#[derive(Default)]
pub(crate) struct State {
    /// The question on screen and what it asks about.
    asked: Option<(DialogId, LinkTarget)>,
    /// The drawings being opened, and the layout or view to show in each.
    places: Vec<(PathBuf, String)>,
}

/// Whether the selection has a link to open.
pub(crate) fn offered(app: &CadApp) -> bool {
    app.session.doc().is_ok_and(|d| app.session.selection().iter().filter_map(|h| d.entity(*h)).any(|e| e.common.hyperlink().is_some()))
}

/// Chosen from a menu or typed (no parameters): opens the link of the selection, or asks. A JSON
/// call goes to the engine, which opens no page or drawing.
pub(crate) fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != ID || !params.is_null() {
        return None;
    }
    let r = start(app);
    if let Err(why) = &r {
        // A menu or a typed name has no other way to say it.
        app.session.echo(why.clone());
    }
    Some(r.map(|()| Value::Null))
}

fn start(app: &mut CadApp) -> Result<(), String> {
    let target = link_target_of(&app.session, &app.session.selection()).map_err(|e| e.to_string())?;
    let target = match target {
        LinkTarget::Place(place) => return go_to_place(&mut app.session, &place).map_err(|e| e.to_string()),
        // The answer is for the question on the screen, not for one put in its place.
        _ if app.link.asked.is_some() => return Err(crate::tl!("Answer the question about the open hyperlink first.").into()),
        // The web build has no files to open a drawing from.
        LinkTarget::Drawing(path, _) if app.services.no_file_system => {
            LinkTarget::Other(path.to_string_lossy().into_owned(), crate::tl!("There is no file system here to open a drawing from.").into())
        }
        t => t,
    };
    // An address that isn't shown whole can't be agreed to.
    let target = match target {
        LinkTarget::Page(address) if is_cut(&address) => LinkTarget::Other(address, too_long()),
        LinkTarget::Drawing(path, _) if is_cut(&path.to_string_lossy()) => LinkTarget::Other(path.to_string_lossy().into_owned(), too_long()),
        t => t,
    };
    let (question, address, open) = match &target {
        LinkTarget::Page(address) if is_mail(address) => (crate::tl!("Write to this mail address?").to_string(), address.clone(), true),
        LinkTarget::Page(address) => (crate::tl!("Open this page in the web browser?").to_string(), address.clone(), true),
        LinkTarget::Drawing(path, _) => (crate::tl!("Open this drawing?").to_string(), path.to_string_lossy().into_owned(), true),
        LinkTarget::Other(address, why) => (why.clone(), address.clone(), false),
        LinkTarget::Place(_) => return Ok(()),
    };
    let mut prompt = StandardPrompt::custom(question).title(crate::tl!("Open Hyperlink")).paragraph(shown(&address)).instance(ID);
    if open {
        prompt = prompt.button(PromptChoice::Proceed, crate::tl!("Open"));
    }
    let close = if open { crate::tl!("Cancel") } else { crate::tl!("Close") };
    prompt = prompt.button(PromptChoice::Alternate, crate::tl!("Copy Address")).button(PromptChoice::Cancel, close);
    let id = app.framework_dialogs.open(prompt);
    app.link.asked = Some((id, target));
    Ok(())
}

fn too_long() -> String {
    crate::tl!("The address is too long to open.").into()
}

/// Whether [`shown`] leaves out the end of `address`.
fn is_cut(address: &str) -> bool {
    address.len() > cadcraft_engine::doc::MAX_WEB_ADDRESS
}

fn is_mail(address: &str) -> bool {
    address.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
}

/// `address` as the question shows it: characters that show nothing, or that turn the direction of
/// what follows, could make it look like another one, so they are written as their numbers. One too
/// long to be opened is cut, to leave the buttons on the screen.
fn shown(address: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    let end = address.floor_char_boundary(cadcraft_engine::doc::MAX_WEB_ADDRESS);
    let mut s: String = address[..end].chars().map(|c| if hidden(c) { format!("\\u{{{:x}}}", u32::from(c)) } else { c.to_string() }).collect();
    if is_cut(address) {
        s.push('…');
    }
    s
}

/// Takes the answer, before the dialog host runs.
pub(crate) fn show(app: &mut CadApp, ctx: &egui::Context) {
    let Some((id, _)) = &app.link.asked else { return };
    let Some(answer) = app.framework_dialogs.take_by_id::<StandardPrompt>(*id) else { return };
    let Some((_, target)) = app.link.asked.take() else { return };
    let choice = match answer {
        DialogResult::Ok(a) => a.choice,
        _ => PromptChoice::Cancel,
    };
    match (choice, target) {
        (PromptChoice::Proceed, LinkTarget::Page(address)) => ctx.open_url(egui::OpenUrl::new_tab(address)),
        (PromptChoice::Proceed, LinkTarget::Drawing(path, place)) => {
            // The last link followed to a drawing says what to show in it.
            app.link.places.retain(|(asked, _)| !crate::opening::same_path(asked, &path));
            if !place.is_empty() {
                app.link.places.push((path.clone(), place));
            }
            app.open_path(&path);
            // It may have been open already, even with a read of it still running.
            if on_screen(app, &path) || !app.opening.paths().iter().any(|p| crate::opening::same_path(p, &path)) {
                finished(app, &path);
            }
        }
        (PromptChoice::Alternate, LinkTarget::Page(address) | LinkTarget::Other(address, _)) => ctx.copy_text(address),
        (PromptChoice::Alternate, LinkTarget::Drawing(path, _)) => ctx.copy_text(path.to_string_lossy().into_owned()),
        _ => {}
    }
}

/// The read of the drawing at `path` is over. When a link asked for a place in it and it is the
/// drawing on screen now, the place is shown; when it didn't open, the place is forgotten.
pub(crate) fn finished(app: &mut CadApp, path: &Path) {
    let Some(i) = app.link.places.iter().position(|(asked, _)| crate::opening::same_path(asked, path)) else { return };
    let (_, place) = app.link.places.swap_remove(i);
    if on_screen(app, path)
        && let Err(e) = go_to_place(&mut app.session, &place)
    {
        app.session.echo(e.to_string());
    }
}

fn on_screen(app: &CadApp, path: &Path) -> bool {
    app.session.state().ok().and_then(|s| s.path.as_deref()).is_some_and(|p| crate::opening::same_path(Path::new(p), path))
}

impl State {
    /// The drawings being opened were given up, and the places in them.
    pub(crate) fn cancelled(&mut self) {
        self.places.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::shown;

    #[test]
    fn an_address_shows_what_would_hide_in_it() {
        let plain = "/plans/門 2/été (b).dwg";
        assert_eq!(shown(plain), plain);
        for c in ['\u{202e}', '\u{200b}', '\u{2066}', '\u{feff}', '\n'] {
            let s = shown(&format!("/plans/a{c}b.dwg"));
            assert!(!s.contains(c) && s.starts_with("/plans/a") && s.ends_with("b.dwg"), "{s}");
        }
        let long = "門".repeat(100_000);
        assert!(shown(&long).len() < long.len() / 10);
    }
}
