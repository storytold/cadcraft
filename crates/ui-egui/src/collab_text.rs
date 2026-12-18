//! The live text window: one `MTEXT`'s contents, one single-line `TEXT`'s value, one `ATTDEF`'s
//! value or one block attribute's value, read and written through the contract's lock-free
//! [`Texts`](craft_live::Texts) surface.
//!
//! The address is the one RFC-0020 gives a CADCraft text: `cadcraft:mtext/<HANDLE>` for an mtext,
//! `cadcraft:text/<HANDLE>` for a single-line text, `cadcraft:attdef/<HANDLE>/<TAG>` for an
//! attribute definition and `cadcraft:attrib/<HANDLE>/<TAG>` for an attribute of a block
//! reference. The window derives those addresses from the selection, reads the relay's resolved
//! string through [`cadcraft_collab_client::LiveRoom::read_text`], writes this participant's own
//! run through `replace_text`, and pulls the resolved string into the drawing through
//! `adopt_text`. A text is not an ordered change: applying one moves no version and takes no
//! scope lock. Only an mtext is edited over several lines; the single-line kinds use a
//! one-line field. A viewer reads the shared text and cannot write it; the room and the relay
//! refuse a write as well.

use cadcraft_collab_client::{TextAddress, read_text as drawing_text};
use cadcraft_doc::{Drawing, EntityKind, Handle};
use egui::RichText;

use crate::CadApp;
use crate::theme::Tokens;

/// One address the window can edit, with the name the selection gives it.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    address: TextAddress,
    label: String,
}

/// The text addresses of the selected objects: every mtext, every single-line text, every
/// attribute definition and every attribute of every selected block reference. Other entities
/// name no lock-free text and are skipped.
fn targets(drawing: &Drawing, selection: &[Handle]) -> Vec<Target> {
    let mut out = Vec::new();
    for handle in selection {
        let Some(entity) = drawing.entity(*handle) else { continue };
        match &entity.kind {
            EntityKind::MText(_) => out.push(Target { address: TextAddress::MText { handle: *handle }, label: format!("MTEXT {}", handle.hex()) }),
            EntityKind::Text(_) => out.push(Target { address: TextAddress::Text { handle: *handle }, label: format!("TEXT {}", handle.hex()) }),
            EntityKind::AttDef(attrib) => out.push(Target {
                address: TextAddress::AttDef { handle: *handle, tag: attrib.tag.clone() },
                label: format!("ATTDEF {} · {}", handle.hex(), attrib.tag),
            }),
            EntityKind::Insert(insert) => {
                for attrib in &insert.attribs {
                    out.push(Target {
                        address: TextAddress::Attribute { handle: *handle, tag: attrib.tag.clone() },
                        label: format!("INSERT {} · {}", handle.hex(), attrib.tag),
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether the window edits this address over several lines: only an `MTEXT` does; a single-line
/// `TEXT`, an `ATTDEF` and an insert's attribute use a one-line field.
fn multiline(address: &TextAddress) -> bool {
    matches!(address, TextAddress::MText { .. })
}

#[derive(Clone, Default)]
struct State {
    address: Option<TextAddress>,
    /// What the relay or the drawing held when the window loaded the address.
    base: String,
    /// The field the user edits.
    draft: String,
    /// The relay holds a text at this address; otherwise the local drawing is the only source.
    relayed: bool,
    message: String,
    /// The drawing the state was loaded for: a handle means nothing after a drawing switch.
    uid: u64,
}

fn state_id() -> egui::Id {
    egui::Id::unique("collab_text_state")
}

fn load(app: &CadApp, address: &TextAddress) -> State {
    let uid = app.session.state().map(|state| state.uid).unwrap_or_default();
    let local = app.session.doc().ok().and_then(|drawing| drawing_text(drawing, address));
    let mut state = State { address: Some(address.clone()), uid, ..State::default() };
    match app.live_text_read(address) {
        Ok(Some(text)) => {
            state.base = text.clone();
            state.draft = text;
            state.relayed = true;
        }
        Ok(None) => {
            state.base = local.clone().unwrap_or_default();
            state.draft = state.base.clone();
            state.message = crate::tl!("This text is not in the shared session yet. Apply publishes it.").to_owned();
        }
        Err(error) => {
            state.base = local.clone().unwrap_or_default();
            state.draft = state.base.clone();
            state.message = error;
        }
    }
    state
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    None,
    Reload,
    Apply,
    Adopt,
}

/// Show the live text window while the Window menu or `ui.toggle.text` keeps it open.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    if !app.collab.is_text_open() {
        ctx.data_mut(|data| data.remove::<State>(state_id()));
        return;
    }
    let tokens = Tokens::get();
    let uid = app.session.state().map(|state| state.uid).unwrap_or_default();
    let selection = app.session.selection();
    let available = app.session.doc().map(|drawing| targets(drawing, &selection)).unwrap_or_default();
    let live = app.live_is_live();
    let can_write = app.live_can_edit_text();
    let version = app.live_version();

    let mut state = ctx.data_mut(|data| data.get_temp::<State>(state_id())).filter(|state| state.uid == uid).unwrap_or_default();
    // The selection chooses the first address, but an address already open stays open: selecting
    // another object while typing must not move the user's text to that object.
    let address = state.address.clone().or_else(|| available.first().map(|target| target.address.clone()));
    if let Some(address) = &address
        && state.address.as_ref() != Some(address)
    {
        state = load(app, address);
    }

    let mut keep = true;
    let mut close = false;
    let mut action = Action::None;
    egui::Window::new(crate::tl!("Shared Text")).id(egui::Id::unique("cc_collab_text")).open(&mut keep).default_width(420.0).resizable(true).show(
        ctx,
        |ui| {
            if !live {
                ui.weak(crate::tl!("No live session is connected."));
                return;
            }
            let Some(address) = state.address.clone() else {
                ui.weak(crate::tl!("Select an MTEXT, a TEXT, an ATTDEF or a block attribute to edit its shared text."));
                return;
            };
            let label = available
                .iter()
                .find(|target| target.address == address)
                .map(|target| target.label.clone())
                .unwrap_or_else(|| address.text_id().as_str().to_owned());
            let mut chosen = address.clone();
            egui::ComboBox::from_id_salt("cc_collab_text_address").width(300.0).selected_text(label).show_ui(ui, |ui| {
                for target in &available {
                    ui.selectable_value(&mut chosen, target.address.clone(), target.label.as_str());
                }
            });
            ui.label(RichText::new(address.text_id().as_str()).color(tokens.text_faint).small());
            if chosen != address {
                state = load(app, &chosen);
                action = Action::Reload;
            }

            ui.horizontal(|ui| {
                let source = if state.relayed { crate::tl!("Shared text") } else { crate::tl!("Local text, not shared yet") };
                ui.label(RichText::new(source).strong());
                if let Some(version) = version {
                    ui.weak(crate::tf!("Drawing version: {version}", version = version));
                }
            });
            ui.separator();

            let multiline = state.address.as_ref().is_some_and(multiline);
            let edit =
                if multiline { egui::TextEdit::multiline(&mut state.draft).desired_rows(4) } else { egui::TextEdit::singleline(&mut state.draft) };
            let response = ui.add_enabled(can_write, edit.desired_width(f32::INFINITY).hint_text(crate::tl!("Text")));
            let entered = response.has_focus() && ui.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::Enter));
            if entered && !multiline {
                action = Action::Apply;
            }

            ui.horizontal(|ui| {
                if ui.add_enabled(can_write && state.draft != state.base, egui::Button::new(crate::tl!("Apply"))).clicked() {
                    action = Action::Apply;
                }
                if ui.add_enabled(live, egui::Button::new(crate::tl!("Refresh"))).clicked() {
                    action = Action::Adopt;
                }
                if ui.button(crate::tl!("Close")).clicked() {
                    close = true;
                }
            });
            if !can_write {
                ui.weak(crate::tl!("A viewer can read the shared text but cannot change it."));
            }
            if !state.message.is_empty() {
                ui.label(RichText::new(state.message.as_str()).color(tokens.warn).small());
            }
        },
    );

    let address = state.address.clone();
    match action {
        Action::Reload => {}
        Action::Apply => {
            if let (Some(address), true) = (address.clone(), can_write)
                && state.draft != state.base
            {
                match app.live_text_replace(&address, &state.draft) {
                    Ok(()) => {
                        state = load(app, &address);
                        state.message = crate::tl!("The shared text took this participant's run.").to_owned();
                    }
                    Err(error) => state.message = error,
                }
            }
        }
        Action::Adopt => {
            if let Some(address) = &address {
                match app.live_text_adopt(address) {
                    Ok(true) => {
                        state = load(app, address);
                        state.message = crate::tl!("The shared text is now in the drawing.").to_owned();
                    }
                    Ok(false) => state.message = crate::tl!("The relay has no text at this address yet.").to_owned(),
                    Err(error) => state.message = error,
                }
            }
        }
        Action::None => {}
    }

    if close {
        keep = false;
    }
    if keep {
        ctx.data_mut(|data| data.insert_temp(state_id(), state));
    } else {
        ctx.data_mut(|data| data.remove::<State>(state_id()));
        app.live_text_toggle(Some(false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_collab_client::{LiveAnswer, LiveCall, LiveLink, LiveLinkError};
    use cadcraft_collab_client::{TextStore, mtext_text_id};
    use cadcraft_doc::geom::Vec3;
    use cadcraft_doc::{Attrib, Entity, Insert, MText, Space, Text};
    use craft_live::{DocumentId, Role, Texts};
    use std::sync::{Arc, Mutex};

    fn mtext(contents: &str) -> EntityKind {
        EntityKind::MText(MText {
            insert: Vec3::ZERO,
            height: 2.5,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: contents.into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        })
    }

    fn attrib(tag: &str, value: &str) -> Attrib {
        Attrib {
            tag: tag.into(),
            text: Text {
                insert: Vec3::ZERO,
                align_pt: None,
                height: 2.5,
                value: value.into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            },
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        }
    }

    fn single(value: &str) -> Text {
        Text {
            insert: Vec3::new(1.5, 2.5, 0.0),
            align_pt: None,
            height: 3.5,
            value: value.into(),
            rotation: 0.25,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Notes".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }
    }

    fn drawing() -> Drawing {
        let mut drawing = Drawing::new_metric();
        let model = drawing.space_mut(&Space::Model).expect("model space");
        model.push(Entity::new(Handle(0x2A), mtext("old")));
        model.push(Entity::new(
            Handle(0x41),
            EntityKind::Insert(Insert { block: "TITLE".into(), attribs: vec![attrib("PART_NO", "A-1")], ..Insert::default() }),
        ));
        model.push(Entity::new(Handle(0x51), EntityKind::Text(single("old"))));
        model.push(Entity::new(Handle(0x52), EntityKind::AttDef(attrib("DESC", "draft"))));
        drawing
    }

    #[test]
    fn the_selection_names_every_mtext_text_attdef_and_block_attribute_address() {
        let drawing = drawing();
        let found = targets(&drawing, &[Handle(0x2A), Handle(0x41), Handle(0x51), Handle(0x52), Handle(0x99)]);
        assert_eq!(found.len(), 4);
        assert_eq!(found[0].address, TextAddress::MText { handle: Handle(0x2A) });
        assert_eq!(found[0].label, "MTEXT 2A");
        assert_eq!(found[1].address, TextAddress::Attribute { handle: Handle(0x41), tag: "PART_NO".into() });
        assert_eq!(found[1].label, "INSERT 41 · PART_NO");
        assert_eq!(found[1].address.text_id().as_str(), "cadcraft:attrib/41/PART_NO");
        assert_eq!(found[2].address, TextAddress::Text { handle: Handle(0x51) });
        assert_eq!(found[2].label, "TEXT 51");
        assert_eq!(found[2].address.text_id().as_str(), "cadcraft:text/51");
        assert_eq!(found[3].address, TextAddress::AttDef { handle: Handle(0x52), tag: "DESC".into() });
        assert_eq!(found[3].label, "ATTDEF 52 · DESC");
        assert_eq!(found[3].address.text_id().as_str(), "cadcraft:attdef/52/DESC");
    }

    #[test]
    fn only_an_mtext_takes_the_multiline_field() {
        assert!(multiline(&TextAddress::MText { handle: Handle(0x2A) }));
        assert!(!multiline(&TextAddress::Text { handle: Handle(0x51) }));
        assert!(!multiline(&TextAddress::AttDef { handle: Handle(0x52), tag: "DESC".into() }));
        assert!(!multiline(&TextAddress::Attribute { handle: Handle(0x41), tag: "PART_NO".into() }));
    }

    /// A relay enough for the text surface: one `TextStore` per document and a stable session.
    /// Join, presence and text calls are all the room asks of it; the set below exercises the same
    /// `LiveRoom` path the window uses.
    #[derive(Clone)]
    struct TextRelay {
        texts: Arc<Mutex<TextStore>>,
        replicas: Arc<std::sync::atomic::AtomicU64>,
        document: DocumentId,
        session: String,
        role: Role,
    }

    impl TextRelay {
        fn new(role: Role) -> Self {
            let document = DocumentId::new("plan.dxf");
            TextRelay {
                texts: Arc::new(Mutex::new(TextStore::new(document.clone()))),
                replicas: Arc::new(std::sync::atomic::AtomicU64::new(1)),
                document,
                session: format!("session-{role:?}"),
                role,
            }
        }
    }

    impl LiveLink for TextRelay {
        fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
            match call {
                LiveCall::Join { .. } => Ok(LiveAnswer::Joined {
                    session: self.session.clone(),
                    peer: cadcraft_collab_client::LivePeer { id: self.session.clone(), display: "ann".into(), role: self.role.into(), at: None },
                    relay: "test".into(),
                    sequence: 0,
                    replica: self.replicas.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
                    resumed: false,
                    tail: Vec::new(),
                    locks: Vec::new(),
                }),
                LiveCall::Presence { .. } => Ok(LiveAnswer::Presence { peers: Vec::new() }),
                LiveCall::CreateText { text, .. } => {
                    let store = self.texts.lock().expect("the text store");
                    store.create(&self.document, &craft_live::TextId::new(text)).expect("the relay creates the text");
                    Ok(LiveAnswer::Done)
                }
                LiveCall::ApplyText { text, operation, .. } => {
                    let store = self.texts.lock().expect("the text store");
                    let text = craft_live::TextId::new(text);
                    let op = operation.to_op().expect("a wire operation");
                    store.apply(&self.document, &text, &op).expect("the relay merges the operation");
                    let resolved = store.text(&self.document, &text).expect("the relay reads the text");
                    Ok(LiveAnswer::Text { text: resolved })
                }
                LiveCall::ReadText { text, .. } => {
                    let store = self.texts.lock().expect("the text store");
                    let text = craft_live::TextId::new(text);
                    match store.text(&self.document, &text) {
                        Ok(resolved) => Ok(LiveAnswer::Text { text: resolved }),
                        Err(_) => Ok(LiveAnswer::Refused { error: cadcraft_collab_client::LiveError::Invalid { message: "unknown text".into() } }),
                    }
                }
                LiveCall::Leave { .. } => Ok(LiveAnswer::Done),
                other => Err(LiveLinkError(format!("unexpected call: {other:?}"))),
            }
        }
    }

    fn window(base: Drawing) -> cadcraft_collab_client::Window {
        cadcraft_collab_client::Window { base, local: Vec::new(), renames: cadcraft_collab::TableRenames::default() }
    }

    fn live(role: Role, base: Drawing) -> crate::collab::Collab {
        let mut collab = crate::collab::Collab::disabled();
        collab.start_live(Box::new(TextRelay::new(role)), DocumentId::new("plan.dxf"), "ann".into(), role, window(base), 0).expect("the room joins");
        collab
    }

    #[test]
    fn the_window_parity_is_the_relays_resolved_string_and_the_drawing() {
        let handle = Handle(0x2A);
        let address = TextAddress::MText { handle };
        let base = drawing();
        let mut collab = live(Role::Edit, base);
        assert_eq!(collab.live_text(&address).expect("read"), None);

        let adopted = collab.live_replace_text(&address, "Hello").expect("write").expect("the mirror");
        assert_eq!(drawing_text(&adopted, &address).as_deref(), Some("Hello"), "the drawing mirrors the relay's string");
        assert_eq!(collab.live_text(&address).expect("read").as_deref(), Some("Hello"));
        assert_eq!(collab.live_version(), Some(0), "a text moves no drawing version");

        let adopted = collab.live_adopt_text(&address).expect("adopt").expect("the relay has the text");
        assert_eq!(drawing_text(&adopted, &address).as_deref(), Some("Hello"), "the window and the replica agree");
    }

    #[test]
    fn two_windows_writing_the_same_text_converge_on_the_relays_reading() {
        let base = drawing();
        for address in [
            TextAddress::MText { handle: Handle(0x2A) },
            TextAddress::Text { handle: Handle(0x51) },
            TextAddress::AttDef { handle: Handle(0x52), tag: "DESC".into() },
            TextAddress::Attribute { handle: Handle(0x41), tag: "PART_NO".into() },
        ] {
            let relay = TextRelay::new(Role::Edit);
            let mut ann = crate::collab::Collab::disabled();
            ann.start_live(Box::new(relay.clone()), DocumentId::new("plan.dxf"), "ann".into(), Role::Edit, window(base.clone()), 0)
                .expect("ann joins");
            let mut bob = crate::collab::Collab::disabled();
            bob.start_live(Box::new(relay), DocumentId::new("plan.dxf"), "bob".into(), Role::Edit, window(base.clone()), 0).expect("bob joins");

            ann.live_replace_text(&address, "Ann").expect("ann writes").expect("the mirror");
            bob.live_replace_text(&address, "Bob").expect("bob writes").expect("the mirror");
            assert_eq!(ann.live_version(), Some(0), "a text moves no drawing version");
            let resolved = ann.live_text(&address).expect("read").expect("the relay's text");
            assert_eq!(resolved, bob.live_text(&address).expect("read").expect("the relay's text"), "both windows converge at {address:?}");
            assert!(resolved.contains("Ann") && resolved.contains("Bob"), "each participant's run is kept at {address:?}: {resolved}");
            let ann_drawing = ann.live_adopt_text(&address).expect("adopt").expect("the text");
            let bob_drawing = bob.live_adopt_text(&address).expect("adopt").expect("the text");
            assert_eq!(drawing_text(&ann_drawing, &address).as_deref(), Some(resolved.as_str()), "ann's drawing is the relay's string");
            assert_eq!(drawing_text(&bob_drawing, &address).as_deref(), Some(resolved.as_str()), "bob's drawing is the relay's string");
        }
    }

    #[test]
    fn a_viewer_reads_the_shared_text_and_is_refused_a_write() {
        for address in [
            TextAddress::MText { handle: Handle(0x2A) },
            TextAddress::Text { handle: Handle(0x51) },
            TextAddress::AttDef { handle: Handle(0x52), tag: "DESC".into() },
            TextAddress::Attribute { handle: Handle(0x41), tag: "PART_NO".into() },
        ] {
            let mut collab = live(Role::View, drawing());
            assert_eq!(collab.live_text(&address).expect("a viewer reads"), None, "the relay holds no text yet");
            assert!(collab.live_replace_text(&address, "no").is_err(), "a viewer cannot write {address:?}");
            assert_eq!(collab.live_text(&address).expect("read"), None, "the refusal wrote nothing");
        }
    }

    #[test]
    fn the_address_of_a_text_is_the_contract_id() {
        assert_eq!(mtext_text_id(Handle(0x2A)).as_str(), "cadcraft:mtext/2A");
        assert_eq!(TextAddress::Text { handle: Handle(0x51) }.text_id().as_str(), "cadcraft:text/51");
        assert_eq!(TextAddress::AttDef { handle: Handle(0x52), tag: "DESC".into() }.text_id().as_str(), "cadcraft:attdef/52/DESC");
        assert_eq!(TextAddress::Attribute { handle: Handle(0x41), tag: "PART_NO".into() }.text_id().as_str(), "cadcraft:attrib/41/PART_NO");
    }
}
