//! The shared session behind the `collab` feature: the flag, the driver, the participants and
//! the sync words.
//!
//! The feature is off by default, so a build without it has no session code and stays the
//! single-user editor it was. When the app enables it, [`Collab`] owns the transport-free
//! [`Driver`] and the participants the host publishes, and reports the state the cabinet's
//! `session-state.status` carries. The socket and the host bridge are added on top; this module
//! only fixes the seam and the words, so the front end never invents its own sync vocabulary.

use cadcraft_collab_client::{Driver, Event, Participant, Presence, Role, Status};
use cadcraft_doc::Drawing;
use egui::{Color32, Sense, pos2, vec2};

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

fn participant_colour(participant: &Participant) -> Color32 {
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

fn hex_colour(colour: &str) -> Option<Color32> {
    let hex = colour.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

/// The shared session as the front end holds it: off until the app enables it.
#[derive(Debug)]
pub struct Collab {
    driver: Option<Driver>,
    /// Who else is in the session, as the host last reported them.
    presence: Presence,
    /// What the local participant may do, as the server stamps it from the credential.
    role: Role,
    /// Whether the participants window is open.
    open: bool,
}

impl Collab {
    /// The feature is off: no driver, no requests, no participants beyond the local one, and no
    /// session words beyond `offline`.
    pub fn disabled() -> Self {
        Collab { driver: None, presence: Presence::default(), role: Role::Editor, open: false }
    }

    /// The session is on: a replica of `drawing` at `version`, waiting for its first answer.
    pub fn start(drawing: Drawing, version: u64) -> Self {
        Collab { driver: Some(Driver::connecting(drawing, version)), presence: Presence::default(), role: Role::Editor, open: false }
    }

    /// Whether the app turned the session on.
    pub fn is_enabled(&self) -> bool {
        self.driver.is_some()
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

    /// The sync word for the indicator.
    pub fn status(&self) -> SyncStatus {
        SyncStatus::of(self.driver.as_ref().map(Driver::status))
    }

    /// Whether the participants window is open.
    pub fn is_open(&self) -> bool {
        self.open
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

    /// Who else is in the session now, expired answers dropped.
    pub fn participants(&self, now_ms: u64) -> Vec<&Participant> {
        self.presence.visible(now_ms).collect()
    }

    /// Apply a change set the host delivered; no-op when the feature is off.
    pub fn apply(&mut self, version: u64, changes: &[cadcraft_collab_client::Change]) -> Option<Result<Event, cadcraft_collab_client::DriverError>> {
        self.driver.as_mut().map(|driver| driver.broadcast(version, changes))
    }

    /// Turn the session off again; a queued request and the participants are dropped with it.
    pub fn stop(&mut self) {
        self.driver = None;
        self.presence.clear();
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
