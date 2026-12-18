//! The shared session behind the `collab` feature: the flag, the driver, the participants and
//! the sync words.
//!
//! The feature is off by default, so a build without it has no session code and stays the
//! single-user editor it was. When the app enables it, [`Collab`] owns the transport-free
//! [`Driver`] and the participants the host publishes, and reports the state the cabinet's
//! `session-state.status` carries. The socket and the host bridge are added on top; this module
//! only fixes the seam and the words, so the front end never invents its own sync vocabulary.

use cadcraft_collab::TableRenames;
use cadcraft_collab_client::{
    Driver, Event, LiveLink, LiveRoom, Participant, Place, Presence, Resume, Role, RoomError, Selection, Status, TextAddress, Window,
};
use cadcraft_doc::{Drawing, Handle};
use craft_live::{DocumentId, Role as LiveRole, SessionId};
use egui::{Color32, Sense, pos2, vec2};

/// How often a moving pointer is put on the wire: the presence beat. The tick repaints about
/// four times a second when nothing happens, so this changes little while idle and keeps a
/// dragged view from flooding the relay.
const PRESENCE_BEAT_MS: f64 = 200.0;

/// The word a build with the session seam enabled shows for a state, in the cabinet contract's
/// vocabulary: `synced`, `pending`, `offline` or `error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncStatus {
    /// The replica is at the server's version and nothing is waiting.
    Synced,
    /// Dialling, catching up, or a request is unanswered.
    Pending,
    /// The transport closed; a reconnect is scheduled, or the feature is off.
    Offline,
    /// The replica needs a snapshot before it can be used again.
    Error,
}

impl SyncStatus {
    /// The host contract's word for this state.
    pub fn word(self) -> &'static str {
        match self {
            SyncStatus::Synced => "synced",
            SyncStatus::Pending => "pending",
            SyncStatus::Offline => "offline",
            SyncStatus::Error => "error",
        }
    }

    /// The state of a driver, or `Offline` before a session exists.
    pub fn of(status: Option<Status>) -> Self {
        match status {
            None | Some(Status::Offline) => SyncStatus::Offline,
            Some(Status::Connecting | Status::Pending) => SyncStatus::Pending,
            Some(Status::InSync) => SyncStatus::Synced,
            Some(Status::Error) => SyncStatus::Error,
        }
    }
}

/// A stable colour per actor, so the same person keeps it for the whole session. The host's own
/// colour wins when it names a `#rrggbb`; anything else falls back to the palette rather than
/// guessing a colour format.
fn colour_for(actor: &str) -> Color32 {
    const PALETTE: [Color32; 8] = [
        Color32::from_rgb(0x1E, 0x88, 0xE5),
        Color32::from_rgb(0xE5, 0x39, 0x35),
        Color32::from_rgb(0x43, 0xA0, 0x47),
        Color32::from_rgb(0xFB, 0x8C, 0x00),
        Color32::from_rgb(0x8E, 0x24, 0xAA),
        Color32::from_rgb(0x00, 0xAC, 0xC1),
        Color32::from_rgb(0xD8, 0x1B, 0x60),
        Color32::from_rgb(0x6D, 0x4C, 0x41),
    ];
    let mut hash = 0u32;
    for byte in actor.as_bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(u32::from(*byte));
    }
    PALETTE[(hash as usize) % PALETTE.len()]
}

pub(crate) fn participant_colour(participant: &Participant) -> Color32 {
    participant.colour.as_deref().and_then(hex_colour).unwrap_or_else(|| colour_for(&participant.actor))
}

/// Whether a command changes the drawing (or its undo history).
///
/// The registry's `undoable` flag is exactly "this changes what a file round-trip would carry":
/// drawing, layers, layouts, block definitions, properties. Undo and redo are not undoable
/// themselves, so a viewer naming them is refused separately. An unknown name is not refused
/// here: it may be an interface command, and the server rejects a write either way.
fn mutates(command: &str) -> bool {
    let name = command.trim().to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "u" | "undo"
            | "redo"
            | "mredo"
            | "erase.selection"
            | "layerstate.restore"
            | "layout.rename"
            | "layout.copy"
            | "layout.saveas"
            | "constraints.dof"
            | "dimstyle.dimension"
    ) {
        return true;
    }
    cadcraft_engine::command_specs()
        .iter()
        .find(|spec| spec.id == name.as_str() || spec.aliases.contains(&name.as_str()))
        .is_some_and(|spec| spec.undoable)
}

/// The cabinet's two roles for the contract's three. `comment` cannot change a CADCraft drawing,
/// so it is a viewer here, as the relay narrows it.
fn adapter_role(role: LiveRole) -> Role {
    match role {
        LiveRole::Edit => Role::Editor,
        LiveRole::Comment | LiveRole::View => Role::Viewer,
    }
}

/// The status-bar word for a difference the tick could not send yet.
fn waiting_word(waiting: cadcraft_collab_client::Waiting) -> &'static str {
    match waiting {
        cadcraft_collab_client::Waiting::Locked => "Another participant is editing the drawing.",
    }
}

/// Rebuild the participants window from the relay's presence snapshot: the place and selection
/// the client decodes, with a peer's location left empty when it published none.
fn refresh_from_live(presence: &mut Presence, live: &LiveSession, now: u64) {
    presence.replace(cadcraft_collab_client::participants(live.room.presence()), now);
}

fn hex_colour(colour: &str) -> Option<Color32> {
    let hex = colour.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

/// The app's live session over the contract: one room, one link and the place this window
/// publishes. The room does the protocol; this only keeps what a resume repeats.
struct LiveSession {
    room: LiveRoom<Box<dyn LiveLink>>,
    document: DocumentId,
    actor: String,
    /// The role the join requested; a resume repeats it and the relay stamps the real one again.
    role: LiveRole,
}

/// The shared session as the front end holds it: off until the app enables it.
pub struct Collab {
    driver: Option<Driver>,
    /// The app's live session over `craft-live`, when the app started one.
    live: Option<LiveSession>,
    /// The live session's word, which wins over the transport-free driver's while it exists.
    live_word: Option<SyncStatus>,
    /// Why the live session last refused or stopped, for the status bar.
    live_error: Option<String>,
    /// The live link is gone or the relay forgot the session; the app dials again.
    resume_needed: bool,
    /// The host wrote the last join and is waiting for its answer: the app retries the join on
    /// its next beat instead of treating the wait as a failed link.
    join_pending: bool,
    /// Who else is in the session, as the host last reported them.
    presence: Presence,
    /// What the live replica holds that CADCraft does not model (TASK.md §6), refreshed when the
    /// replica moves so the panel costs no drawing scan per frame.
    unsupported: cadcraft_doc::Unsupported,
    /// What the local participant may do, as the server stamps it from the credential.
    role: Role,
    /// Whether the participants window is open.
    open: bool,
    /// Whether the live text window is open.
    text_open: bool,
    /// The place this window last put on the wire, so a resting pointer publishes nothing.
    last_place: Option<Place>,
    /// When it did, in milliseconds: the presence beat keeps cursor moves off every frame.
    last_place_at: Option<f64>,
    /// The selection this window last put on the wire, by tab and handles.
    last_selection: Option<Selection>,
}

impl Collab {
    /// The feature is off: no driver, no requests, no participants beyond the local one, and no
    /// session words beyond `offline`.
    pub fn disabled() -> Self {
        Collab {
            driver: None,
            live: None,
            live_word: None,
            live_error: None,
            resume_needed: false,
            join_pending: false,
            presence: Presence::default(),
            unsupported: cadcraft_doc::Unsupported::default(),
            role: Role::Editor,
            open: false,
            text_open: false,
            last_place: None,
            last_place_at: None,
            last_selection: None,
        }
    }

    /// The session is on: a replica of `drawing` at `version`, waiting for its first answer.
    pub fn start(drawing: Drawing, version: u64) -> Self {
        Collab { driver: Some(Driver::connecting(drawing, version)), ..Collab::disabled() }
    }

    /// Start the app's live session over a link the host dialled.
    ///
    /// The role is only the join's hint: the relay stamps the real one and this takes it. The
    /// second value is the room's drawing when the join carried history the window should adopt.
    pub fn start_live(
        &mut self,
        link: Box<dyn LiveLink>,
        document: DocumentId,
        actor: String,
        role: LiveRole,
        window: Window,
        version: u64,
    ) -> Result<Option<Drawing>, String> {
        match LiveRoom::open(link, document.clone(), actor.clone(), role, window, version) {
            Ok((room, adopted)) => {
                self.role = adapter_role(room.role());
                self.unsupported = room.unsupported();
                self.live = Some(LiveSession { room, document, actor, role });
                self.last_place = None;
                self.last_place_at = None;
                self.last_selection = None;
                self.live_word = Some(SyncStatus::Pending);
                self.live_error = None;
                self.resume_needed = false;
                self.join_pending = false;
                Ok(adopted)
            }
            Err(error) => {
                // A browser host answers on a later event: the join is written and the app retries
                // the same join next beat, so the wait is not an error word.
                self.join_pending = error == RoomError::Pending;
                self.live_word = Some(if self.join_pending { SyncStatus::Pending } else { SyncStatus::Error });
                self.live_error = Some(error.to_string());
                Err(error.to_string())
            }
        }
    }

    /// Whether a join written by the host is still waiting for the relay's answer. The app retries
    /// the join while this holds, instead of dialling again or reporting an offline session.
    pub fn join_pending(&self) -> bool {
        self.join_pending
    }

    /// Whether the app turned the session on.
    pub fn is_enabled(&self) -> bool {
        self.driver.is_some() || self.live.is_some()
    }

    /// What this participant may do. The host sets it from the session credential; the engine
    /// and the server still refuse a viewer's writes, so this only keeps the UI honest.
    pub fn role(&self) -> Role {
        self.role
    }

    /// Take the role the host stamped for this participant.
    pub fn set_role(&mut self, role: Role) {
        self.role = role;
    }

    /// Whether this participant may change the drawing. A build without a shared session keeps
    /// the single-user editor's rights.
    pub fn can_edit(&self) -> bool {
        !self.is_enabled() || self.role == Role::Editor
    }

    /// Whether `command` may run in this session. An editor runs everything; a viewer runs only
    /// commands that do not change the drawing (zoom, selection, inquiry, interface). The server
    /// is still the authority: this is the polite gate, not the security boundary.
    pub fn allows(&self, command: &str) -> bool {
        self.can_edit() || !mutates(command)
    }

    /// The driver, when the feature is on.
    pub fn driver(&self) -> Option<&Driver> {
        self.driver.as_ref()
    }

    /// The driver, when the feature is on and the caller wants to apply an answer.
    pub fn driver_mut(&mut self) -> Option<&mut Driver> {
        self.driver.as_mut()
    }

    /// The sync word for the indicator: the app's live session when there is one, the
    /// transport-free driver otherwise.
    pub fn status(&self) -> SyncStatus {
        self.live_word.unwrap_or_else(|| SyncStatus::of(self.driver.as_ref().map(Driver::status)))
    }

    /// Why the live session last refused or stopped, for the status bar.
    pub fn live_error(&self) -> Option<&str> {
        self.live_error.as_deref()
    }

    /// Whether the live link is gone and the app should dial again and resume.
    pub fn live_link_down(&self) -> bool {
        self.live.is_some() && self.resume_needed
    }

    /// The version the live replica shows.
    pub fn live_version(&self) -> Option<u64> {
        self.live.as_ref().map(|live| live.room.version())
    }

    /// The drawing the live replica shows, for a resume.
    pub fn live_drawing(&self) -> Option<Drawing> {
        self.live.as_ref().map(|live| live.room.drawing())
    }

    /// What the replica holds that CADCraft does not model: raw records of unknown types
    /// (proxies among them), records a damaged file lost and what the reader left coarse.
    ///
    /// It is refreshed at a join and whenever an answer moves the replica, so reading it costs no
    /// drawing scan. Empty while no live session is on, and for a drawing of modeled objects only.
    pub fn unsupported(&self) -> &cadcraft_doc::Unsupported {
        &self.unsupported
    }

    /// The line the status bar and the participants window show about [`Collab::unsupported`],
    /// or `None` when there is nothing the user must know. It is advice, not a lock: the objects
    /// are drawn and round-trip, so editing goes on (TASK.md §6).
    pub fn unsupported_message(&self) -> Option<String> {
        self.unsupported.message()
    }

    /// Whether the replica waits for a snapshot from the cabinet.
    pub fn live_needs_snapshot(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.room.needs_snapshot())
    }

    /// Publish the tab, the layer and (when known) the cursor, if the place changed.
    ///
    /// A resting pointer publishes nothing, and a moving one is held to the presence beat: the
    /// room would dedupe only an identical payload, so a frame-rate stream of coordinates is
    /// throttled here and the last place goes out on the next beat. The window's selection rides
    /// beside the place under its own contract kind ([`Collab::publish_selection`]).
    pub fn publish_place(&mut self, space: &str, layer: &str, cursor: Option<[f64; 2]>) {
        if self.live.is_none() {
            return;
        }
        let place = Place { space: space.to_owned(), layer: layer.to_owned(), cursor };
        if self.last_place.as_ref() == Some(&place) {
            return;
        }
        let now = crate::now_ms();
        if self.last_place_at.is_some_and(|at| now - at < PRESENCE_BEAT_MS) {
            return;
        }
        self.last_place = Some(place.clone());
        self.last_place_at = Some(now);
        let Some(live) = &mut self.live else { return };
        match live.room.announce_place(&place.space, &place.layer, place.cursor) {
            Ok(_) => self.live_error = None,
            Err(error) => {
                self.last_place = None;
                self.live_error = Some(error.to_string());
            }
        }
    }

    /// Publish the objects this window has selected, by the drawing table's handles, beside the
    /// tab they belong to. The same set is not sent again; a viewer publishes it like an editor.
    pub fn publish_selection(&mut self, space: &str, handles: &[Handle]) {
        if self.live.is_none() {
            return;
        }
        let selection = Selection { space: space.to_owned(), handles: handles.iter().map(|handle| handle.0).collect() };
        if self.last_selection.as_ref() == Some(&selection) {
            return;
        }
        self.last_selection = Some(selection.clone());
        let Some(live) = &mut self.live else { return };
        match live.room.announce_selection(&selection.space, handles) {
            Ok(_) => self.live_error = None,
            Err(error) => {
                self.last_selection = None;
                self.live_error = Some(error.to_string());
            }
        }
    }

    /// One app beat: catch up, publish this window's place, feed the difference and take the
    /// replica's answer. Returns the drawing the window should adopt.
    pub fn pump(&mut self, drawing: &Drawing, renames: &TableRenames) -> Option<Drawing> {
        let now = crate::now_ms().max(0.0) as u64;
        let live = self.live.as_mut()?;
        let outcome = live.room.tick(drawing, renames);
        match outcome {
            Ok(tick) => {
                let status = live.room.status();
                self.live_word = Some(match status {
                    Status::InSync if tick.waiting.is_none() => SyncStatus::Synced,
                    Status::Error => SyncStatus::Error,
                    Status::Offline => SyncStatus::Offline,
                    _ => SyncStatus::Pending,
                });
                self.live_error = tick.waiting.map(|waiting| waiting_word(waiting).to_owned());
                self.resume_needed = false;
                refresh_from_live(&mut self.presence, live, now);
                if let Some(applied) = &tick.applied {
                    self.unsupported = applied.unsupported();
                }
                tick.applied
            }
            Err(error) => {
                self.live_word = Some(match error {
                    RoomError::Pending => SyncStatus::Pending,
                    RoomError::Link(_) | RoomError::SessionGone => {
                        self.resume_needed = true;
                        SyncStatus::Offline
                    }
                    RoomError::Snapshot
                    | RoomError::Contract(_)
                    | RoomError::Diff(_)
                    | RoomError::Merge(_)
                    | RoomError::Text(_)
                    | RoomError::Presence(_) => SyncStatus::Error,
                });
                self.live_error = Some(error.to_string());
                refresh_from_live(&mut self.presence, live, now);
                None
            }
        }
    }

    /// Take this participant's own newest change back on `drawing`: the peer's changes stay, and
    /// the window should adopt the result. Only the steps this window published are here; a
    /// viewer has none.
    pub fn undo(&mut self, drawing: &Drawing) -> Result<Option<Drawing>, String> {
        let Some(live) = &mut self.live else { return Ok(None) };
        live.room.undo(drawing).map_err(|error| error.to_string())
    }

    /// Bring this participant's own newest undone change again, on `drawing`.
    pub fn redo(&mut self, drawing: &Drawing) -> Result<Option<Drawing>, String> {
        let Some(live) = &mut self.live else { return Ok(None) };
        live.room.redo(drawing).map_err(|error| error.to_string())
    }

    /// Resume the live session over a freshly dialled link, under the session the relay minted.
    pub fn resume_live(&mut self, link: Box<dyn LiveLink>) -> Result<Option<Drawing>, String> {
        let Some(live) = &mut self.live else {
            return Err("no live session is running".into());
        };
        let document = live.document.clone();
        let actor = live.actor.clone();
        let role = live.role;
        let drawing = live.room.drawing();
        let version = live.room.version();
        let session = SessionId::new(live.room.session().as_str());
        // This participant's own steps and text drafts travel to the resumed room: a reconnect
        // does not take back its undo and only continues each draft's element counter under the
        // replica the relay grants again. They are cloned, so a refused resume leaves the old
        // room's history and drafts as they were.
        let history = live.room.history().clone();
        let drafts = live.room.drafts().clone();
        let resume = Resume { drawing, version, session, history, drafts };
        match LiveRoom::resume(link, document.clone(), actor.clone(), role, resume) {
            Ok((room, adopted)) => {
                self.role = adapter_role(room.role());
                self.unsupported = room.unsupported();
                self.live = Some(LiveSession { room, document, actor, role });
                self.live_word = Some(SyncStatus::Pending);
                self.live_error = None;
                self.resume_needed = false;
                Ok(adopted)
            }
            Err(error) => {
                self.join_pending = error == RoomError::Pending;
                self.live_word = Some(if self.join_pending { SyncStatus::Pending } else { SyncStatus::Offline });
                self.live_error = Some(error.to_string());
                // A wait for the answer is not a dead link: the app retries this resume over the
                // same link rather than dialling a new one.
                self.resume_needed = !self.join_pending;
                Err(error.to_string())
            }
        }
    }

    /// Replace the replica after the relay's journal no longer reaches it.
    pub fn resync_live(&mut self, drawing: Drawing, version: u64) -> Result<Option<Drawing>, String> {
        let Some(live) = &mut self.live else {
            return Err("no live session is running".into());
        };
        match live.room.resync(drawing, version) {
            Ok(adopted) => {
                self.unsupported = live.room.unsupported();
                self.live_word = Some(SyncStatus::Pending);
                self.live_error = None;
                self.resume_needed = false;
                Ok(adopted)
            }
            Err(error) => {
                self.live_word = Some(SyncStatus::Error);
                self.live_error = Some(error.to_string());
                Err(error.to_string())
            }
        }
    }

    /// Whether the participants window is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether a live room is joined, so the text window has a relay to read and write.
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// Whether the live text window is open.
    pub fn is_text_open(&self) -> bool {
        self.text_open
    }

    /// Open or close the live text window; `on` is the command's `on` parameter, if any.
    pub fn toggle_text(&mut self, on: Option<bool>) -> bool {
        self.text_open = on.unwrap_or(!self.text_open);
        self.text_open
    }

    /// Open or close the participants window; `on` is the command's `on` parameter, if any.
    pub fn toggle(&mut self, on: Option<bool>) -> bool {
        self.open = on.unwrap_or(!self.open);
        self.open
    }

    /// Take the host's latest answer about one participant's window, replacing the one before it.
    pub fn publish(&mut self, participant: Participant, now_ms: u64) -> Option<Participant> {
        self.presence.publish(participant, now_ms)
    }

    /// Read the relay's resolved string at a text address. `None` means the room has no text
    /// there yet, not that the entity is empty.
    pub fn live_text(&self, address: &TextAddress) -> Result<Option<String>, String> {
        let live = self.live.as_ref().ok_or_else(|| "no live session is connected".to_owned())?;
        live.room.read_text(address).map_err(|error| error.to_string())
    }

    /// Pull the relay's resolved string into the replica's addressed field and report the
    /// drawing the window should adopt. A text never moves the drawing's version or takes its
    /// lock.
    pub fn live_adopt_text(&mut self, address: &TextAddress) -> Result<Option<Drawing>, String> {
        let live = self.live.as_mut().ok_or_else(|| "no live session is connected".to_owned())?;
        live.room.adopt_text(address).map_err(|error| error.to_string())
    }

    /// Replace this room's own run at `address` and mirror the resolved string. A viewer is
    /// refused here as the engine and the relay refuse it. Text is the lock-free surface: the
    /// drawing's version does not move.
    pub fn live_replace_text(&mut self, address: &TextAddress, text: &str) -> Result<Option<Drawing>, String> {
        if !self.can_edit() {
            return Err("a viewer cannot change the shared text".to_owned());
        }
        let live = self.live.as_mut().ok_or_else(|| "no live session is connected".to_owned())?;
        let adopted = live.room.replace_text(address, text).map_err(|error| error.to_string())?;
        self.live_word = Some(SyncStatus::Pending);
        self.live_error = None;
        Ok(adopted)
    }

    /// Who else is in the session now, expired answers dropped.
    pub fn participants(&self, now_ms: u64) -> Vec<&Participant> {
        self.presence.visible(now_ms).collect()
    }

    /// Apply a change set the host delivered; no-op when the feature is off.
    pub fn apply(&mut self, version: u64, changes: &[cadcraft_collab_client::Change]) -> Option<Result<Event, cadcraft_collab_client::DriverError>> {
        self.driver.as_mut().map(|driver| driver.broadcast(version, changes))
    }

    /// Turn the session off again; a queued request, the live link and the participants are
    /// dropped with it.
    pub fn stop(&mut self) {
        // Leaving tells the relay to forget this window's place and selection, so peers stop
        // drawing its cursor at once instead of keeping the last answer forever.
        if let Some(live) = &mut self.live {
            let _ = live.room.leave();
        }
        self.driver = None;
        self.live = None;
        self.last_place = None;
        self.last_place_at = None;
        self.last_selection = None;
        self.live_word = None;
        self.live_error = None;
        self.resume_needed = false;
        self.presence.clear();
        self.unsupported = cadcraft_doc::Unsupported::default();
    }

    /// Draw the participants window when it is open, and drop the answers that stopped coming.
    pub fn show(&mut self, ctx: &egui::Context) {
        let now = crate::now_ms().max(0.0) as u64;
        self.presence.expire(now);
        if !self.open {
            return;
        }
        let mut open = self.open;
        let status = self.status();
        let participants = self.participants(now);
        let warning = self.unsupported.lines();
        let warn = crate::theme::Tokens::get().warn;
        egui::Window::new(crate::i18n::t("Participants"))
            .id(egui::Id::unique("cc_collab_presence"))
            .open(&mut open)
            .default_width(260.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("Shared session:"));
                    ui.label(egui::RichText::new(status.word()).strong());
                });
                if !self.is_enabled() {
                    ui.weak(crate::i18n::t("No shared session is connected."));
                }
                if !warning.is_empty() {
                    ui.separator();
                    for line in &warning {
                        ui.label(egui::RichText::new(line).color(warn));
                    }
                }
                ui.separator();
                if participants.is_empty() {
                    ui.weak(crate::i18n::t("No one else is in this drawing."));
                    return;
                }
                for participant in &participants {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(pos2(rect.center().x, rect.center().y), 4.0, participant_colour(participant));
                        ui.label(egui::RichText::new(&participant.name).strong());
                        ui.weak(crate::i18n::t(match participant.role {
                            Role::Editor => "Editor",
                            Role::Viewer => "Viewer",
                        }));
                    });
                    let mut where_they_are = format!("{} · {}", participant.space, participant.layer);
                    if let Some([x, y]) = participant.cursor {
                        where_they_are.push_str(&format!(" · {x:.2}, {y:.2}"));
                    }
                    ui.indent(("cc_collab_participant", &participant.actor, &participant.window), |ui| {
                        ui.weak(where_they_are);
                    });
                    ui.add_space(4.0);
                }
            });
        self.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_collab_client::{LiveAnswer, LiveCall, LiveLinkError};
    use cadcraft_doc::{Common, EntityKind, Space, Unknown};

    #[test]
    fn the_feature_is_off_until_the_app_starts_a_session() {
        let collab = Collab::disabled();
        assert!(!collab.is_enabled());
        assert!(collab.driver().is_none());
        assert_eq!(collab.status().word(), "offline");
        assert!(collab.participants(0).is_empty());
    }

    #[test]
    fn a_started_session_is_pending_until_the_first_answer() {
        let mut collab = Collab::start(Drawing::new_metric(), 0);
        assert!(collab.is_enabled());
        assert_eq!(collab.status().word(), "pending");

        let drawing = Drawing::new_metric();
        collab.driver_mut().expect("a started session").resync(drawing, 0);
        assert_eq!(collab.status().word(), "synced");
    }

    #[test]
    fn the_sync_words_are_the_cabinets() {
        assert_eq!(SyncStatus::of(None).word(), "offline");
        assert_eq!(SyncStatus::of(Some(Status::Connecting)).word(), "pending");
        assert_eq!(SyncStatus::of(Some(Status::InSync)).word(), "synced");
        assert_eq!(SyncStatus::of(Some(Status::Pending)).word(), "pending");
        assert_eq!(SyncStatus::of(Some(Status::Offline)).word(), "offline");
        assert_eq!(SyncStatus::of(Some(Status::Error)).word(), "error");
    }

    #[test]
    fn stopping_a_session_returns_the_editor_to_single_user() {
        let mut collab = Collab::start(Drawing::new_metric(), 0);
        collab.stop();
        assert!(!collab.is_enabled());
        assert_eq!(collab.status().word(), "offline");
    }

    #[test]
    fn the_participants_window_opens_and_closes_with_the_command() {
        let mut collab = Collab::disabled();
        assert!(!collab.is_open());
        assert!(collab.toggle(None), "no parameter flips the window");
        assert!(!collab.toggle(None));
        assert!(collab.toggle(Some(true)), "an explicit on opens it");
        assert!(!collab.toggle(Some(false)), "and an explicit off closes it");
    }

    #[test]
    fn participants_are_the_latest_answer_per_window() {
        let mut collab = Collab::disabled();
        collab.publish(Participant::new("ann", "w1"), 1_000);
        let mut moved = Participant::new("ann", "w1");
        moved.space = "Sheet".into();
        collab.publish(moved, 1_500);
        collab.publish(Participant::new("bob", "w1"), 1_600);

        let participants = collab.participants(1_700);
        assert_eq!(participants.len(), 2, "two actors, one window each");
        assert_eq!(participants[0].actor, "ann");
        assert_eq!(participants[0].space, "Sheet", "the later answer replaced the earlier one");
        assert_eq!(participants[1].actor, "bob");
    }

    #[test]
    fn a_participant_that_stopped_talking_disappears() {
        let mut collab = Collab::disabled();
        collab.publish(Participant::new("ann", "w1"), 0);
        assert_eq!(collab.participants(1_000).len(), 1);
        assert!(collab.participants(60_000).is_empty(), "presence expires without a leave message");
    }

    /// A link that cannot reach the relay fails even the join: the window stays usable and says
    /// why, instead of pretending to be in a session.
    #[test]
    fn a_dead_link_reports_an_error_word() {
        struct DeadLink;
        impl LiveLink for DeadLink {
            fn call(&mut self, _call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
                Err(LiveLinkError("the relay did not answer".into()))
            }
        }

        let mut collab = Collab::disabled();
        let error = collab.start_live(
            Box::new(DeadLink),
            DocumentId::new("plan.dxf"),
            "ann".into(),
            LiveRole::Edit,
            Window { base: Drawing::new_metric(), local: Vec::new(), renames: TableRenames::default() },
            0,
        );
        assert!(error.is_err());
        assert_eq!(collab.status().word(), "error");
        assert!(collab.live_error().is_some());
        assert!(!collab.live_link_down(), "there is no room to resume");
    }

    /// A browser host writes a call now and its answer arrives on a later event. The app must
    /// retry the join instead of calling the link dead, and a beat held at its first call is a
    /// wait, not a reconnect: without that the window drops the room on its first frame.
    #[test]
    fn a_browser_join_and_beat_wait_for_an_answer_that_has_not_arrived_yet() {
        use std::cell::Cell;
        use std::rc::Rc;

        struct BrowserQuiet {
            joined: Rc<Cell<bool>>,
            hold_next: Rc<Cell<usize>>,
        }
        impl LiveLink for BrowserQuiet {
            fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
                if self.hold_next.get() > 0 {
                    self.hold_next.set(self.hold_next.get() - 1);
                    return Err(LiveLinkError::pending());
                }
                match call {
                    LiveCall::Join { .. } => {
                        // The join the page wrote first is answered now, so the retry completes.
                        self.joined.set(true);
                        Ok(LiveAnswer::Joined {
                            session: "s1".into(),
                            peer: cadcraft_collab_client::LivePeer { id: "p1".into(), display: "ann".into(), role: LiveRole::Edit.into(), at: None },
                            relay: "test".into(),
                            sequence: 0,
                            replica: 1,
                            resumed: true,
                            tail: Vec::new(),
                            locks: Vec::new(),
                        })
                    }
                    LiveCall::Presence { .. } => Ok(LiveAnswer::Presence { peers: Vec::new() }),
                    LiveCall::Acquire { scope, session, .. } => Ok(LiveAnswer::Lock { scope, session, expires_in_ms: 60_000 }),
                    LiveCall::Submit { .. } => Ok(LiveAnswer::Sequence { sequence: 0 }),
                    other => Err(LiveLinkError(format!("unexpected call: {other:?}"))),
                }
            }
        }

        let joined = Rc::new(Cell::new(false));
        let hold_next = Rc::new(Cell::new(1));
        let window = || Window { base: Drawing::new_metric(), local: Vec::new(), renames: TableRenames::default() };
        let mut collab = Collab::disabled();
        let first = collab.start_live(
            Box::new(BrowserQuiet { joined: joined.clone(), hold_next: hold_next.clone() }),
            DocumentId::new("plan.dxf"),
            "ann".into(),
            LiveRole::Edit,
            window(),
            0,
        );
        assert!(first.is_err(), "the first join is only written");
        assert!(collab.join_pending(), "the wait is a pending join, not a failed link");
        assert_eq!(collab.status().word(), "pending");
        assert!(!collab.live_link_down());

        collab
            .start_live(
                Box::new(BrowserQuiet { joined: joined.clone(), hold_next: hold_next.clone() }),
                DocumentId::new("plan.dxf"),
                "ann".into(),
                LiveRole::Edit,
                window(),
                0,
            )
            .expect("the retried join completes");
        assert!(!collab.join_pending());
        assert!(collab.is_enabled());

        // The next beat's first call is held: the room survives it, and the retry publishes.
        hold_next.set(1);
        let mut engine = Drawing::new_metric();
        engine
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Point(cadcraft_doc::Point { p: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0), angle: 0.0 }),
            )
            .expect("a point");
        assert!(collab.pump(&engine, &TableRenames::default()).is_none(), "the beat waits");
        assert!(!collab.live_link_down(), "waiting for an answer is not a dropped link");
        assert_eq!(collab.status().word(), "pending");
        assert!(collab.pump(&engine, &TableRenames::default()).is_some(), "the retried beat publishes");
    }

    /// A join names the objects CADCraft does not model and keeps the session editable: the
    /// warning is advice, not a lock (TASK.md §6).
    #[test]
    fn a_join_names_the_objects_cadcraft_does_not_model() {
        struct QuietLink;
        impl LiveLink for QuietLink {
            fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
                match call {
                    LiveCall::Join { .. } => Ok(LiveAnswer::Joined {
                        session: "s1".into(),
                        peer: cadcraft_collab_client::LivePeer { id: "p1".into(), display: "ann".into(), role: LiveRole::Edit.into(), at: None },
                        relay: "test".into(),
                        sequence: 0,
                        replica: 1,
                        resumed: false,
                        tail: Vec::new(),
                        locks: Vec::new(),
                    }),
                    LiveCall::Presence { .. } => Ok(LiveAnswer::Presence { peers: Vec::new() }),
                    other => Err(LiveLinkError(format!("unexpected call: {other:?}"))),
                }
            }
        }

        let mut base = Drawing::new_metric();
        base.add(
            &Space::Model,
            Common::default(),
            EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: Vec::new() }),
        )
        .expect("a raw record");
        let mut collab = Collab::disabled();
        collab
            .start_live(
                Box::new(QuietLink),
                DocumentId::new("plan.dxf"),
                "ann".into(),
                LiveRole::Edit,
                Window { base, local: Vec::new(), renames: TableRenames::default() },
                0,
            )
            .expect("the room joins");

        assert_eq!(collab.unsupported().types.get("ACAD_PROXY_ENTITY").copied(), Some(1));
        let message = collab.unsupported_message().expect("the status line is warned");
        assert!(message.contains("ACAD_PROXY_ENTITY"), "{message}");
        assert!(collab.can_edit(), "the warning does not take the editing rights");
        collab.stop();
        assert_eq!(collab.unsupported_message(), None, "single-user mode has nothing to warn about");
    }

    /// The app's live word wins over the transport-free driver, and stopping forgets both.
    #[test]
    fn the_live_word_wins_and_stopping_returns_to_single_user() {
        let mut collab = Collab::start(Drawing::new_metric(), 0);
        assert_eq!(collab.status().word(), "pending");
        collab.live_word = Some(SyncStatus::Synced);
        assert_eq!(collab.status().word(), "synced");

        collab.stop();
        assert_eq!(collab.status().word(), "offline");
        assert!(!collab.is_enabled());
    }

    #[test]
    fn the_place_payload_round_trips_for_presence() {
        let place = Place { space: "Sheet A".into(), layer: "Walls".into(), cursor: Some([1.0, 2.5]) };
        let bytes = serde_json::to_vec(&place).expect("a place encodes");
        assert_eq!(serde_json::from_slice::<Place>(&bytes).expect("a place decodes"), place);
    }

    #[test]
    fn a_host_colour_wins_and_an_unknown_form_falls_back_to_the_palette() {
        let mut participant = Participant::new("ann", "w1");
        assert_eq!(participant_colour(&participant), colour_for("ann"));
        participant.colour = Some("#112233".into());
        assert_eq!(participant_colour(&participant), Color32::from_rgb(0x11, 0x22, 0x33));
        participant.colour = Some("rebeccapurple".into());
        assert_eq!(participant_colour(&participant), colour_for("ann"));
    }
}

#[cfg(test)]
mod viewer_tests {
    use super::*;

    #[test]
    fn a_viewer_may_not_change_the_drawing() {
        let mut collab = Collab::start(Drawing::new_metric(), 0);
        collab.set_role(Role::Viewer);
        assert!(!collab.can_edit());
        assert!(!collab.allows("line"), "a drawing command is refused");
        assert!(!collab.allows("l"), "and so is its alias");
        assert!(!collab.allows("u"), "undo changes the drawing");
        assert!(!collab.allows("redo"));
        assert!(!collab.allows("erase.selection"), "a primitive that deletes is refused too");
        assert!(collab.allows("zoom"), "viewing stays available");
        assert!(collab.allows("dist"), "an inquiry stays available");
        assert!(collab.allows("ui.toggle.presence"), "interface commands stay available");
        assert_eq!(collab.role().word(), "viewer");
    }

    #[test]
    fn an_editor_may_change_the_drawing() {
        let mut collab = Collab::start(Drawing::new_metric(), 0);
        collab.set_role(Role::Editor);
        assert!(collab.can_edit());
        assert!(collab.allows("line"));
        assert!(collab.allows("undo"));
    }

    #[test]
    fn ending_the_shared_session_returns_the_editing_rights() {
        let mut collab = Collab::start(Drawing::new_metric(), 0);
        collab.set_role(Role::Viewer);
        assert!(!collab.allows("line"));

        collab.stop();
        assert!(collab.can_edit(), "a single-user editor is not a viewer");
        assert!(collab.allows("line"));
    }
}
