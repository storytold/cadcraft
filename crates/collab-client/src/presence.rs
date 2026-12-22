//! Who else is in the session and where they are.
//!
//! Presence is ephemeral: publishing it moves a clock, not the drawing, so it never enters a
//! version, the journal or a snapshot. The server stamps each participant's role from the session
//! credential before forwarding it; this type only keeps the latest answer per participant and
//! drops the ones that stopped talking, so a closed window disappears without an explicit leave.
//!
//! Two contract kinds carry the app's view: [`craft_live::CURSOR`] with this window's [`Place`]
//! (the tab, the layer and the pointer in world coordinates) and [`craft_live::SELECTION`] with
//! the objects it has picked, by the drawing table's handles ([`Selection`]). A leave or a lost
//! window drops both, so a peer's cursor and highlight never outlive its presence.

use std::collections::BTreeMap;
use std::time::Duration;

use cadcraft_doc::Handle;
use craft_live::PeerPresence;
use serde::{Deserialize, Serialize};

/// What a participant may do in the session, as the server stamps it from the credential.
///
/// The serde words are the contract's (`editor`, `viewer`), so a role crosses the wire without a
/// second name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// May change the drawing.
    Editor,
    /// Sees the drawing and the other participants, and may not change it.
    Viewer,
}

impl Role {
    /// The contract's word for this role.
    pub fn word(self) -> &'static str {
        match self {
            Role::Editor => "editor",
            Role::Viewer => "viewer",
        }
    }

    /// Whether the role may change the drawing. The room checks the same rule before it runs a
    /// command, so a client that bypasses its own gate is still refused.
    pub fn may_write(self) -> bool {
        matches!(self, Role::Editor)
    }
}

/// One participant's view of the drawing: a window, not a person.
///
/// One person with two windows is two participants with the same `actor` and a different
/// `window`, so both cursors show and closing one does not hide the other (RFC §13.6).
#[derive(Clone, Debug, PartialEq)]
pub struct Participant {
    /// Who is behind the window.
    pub actor: String,
    /// Which window of that person.
    pub window: String,
    /// The name the cabinet shows for the actor.
    pub name: String,
    /// The colour the cabinet assigned to the actor, in any CSS form; the UI picks a stable one
    /// when the host names none.
    pub colour: Option<String>,
    /// What the role allows, as the server stamped it.
    pub role: Role,
    /// Model space or the layout name, in the drawing's own words.
    pub space: String,
    /// Where the cursor is in world coordinates, when it is over the drawing.
    pub cursor: Option<[f64; 2]>,
    /// The objects this window has selected, by the drawing table's handles.
    pub selection: Vec<Handle>,
    /// The layer the participant is drawing on.
    pub layer: String,
}

impl Participant {
    /// A participant in model space with nothing selected, for a window that just joined.
    pub fn new(actor: impl Into<String>, window: impl Into<String>) -> Self {
        let actor = actor.into();
        Participant {
            name: actor.clone(),
            actor,
            window: window.into(),
            colour: None,
            role: Role::Editor,
            space: "Model".into(),
            cursor: None,
            selection: Vec::new(),
            layer: "0".into(),
        }
    }

    /// The key presence is kept under: a person's window.
    fn key(&self) -> (String, String) {
        (self.actor.clone(), self.window.clone())
    }
}

/// One participant and when the last answer about this window arrived.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    participant: Participant,
    at: u64,
}

/// The latest answer per participant, with the ones that stopped talking dropped.
///
/// A participant is kept while the last answer about its window is younger than the time to
/// live; the server sends a fresh answer on a shorter beat, so the entry disappears when the
/// window closes, the network drops or the participant leaves.
#[derive(Clone, Debug)]
pub struct Presence {
    ttl_ms: u64,
    entries: BTreeMap<(String, String), Entry>,
}

impl Default for Presence {
    fn default() -> Self {
        Presence::new(Presence::DEFAULT_TTL)
    }
}

impl Presence {
    /// The beat the server sends presence on, and how long an answer stays usable.
    pub const DEFAULT_TTL: Duration = Duration::from_secs(30);

    /// Empty presence whose entries stay usable for `ttl`.
    pub fn new(ttl: Duration) -> Self {
        Presence { ttl_ms: u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX), entries: BTreeMap::new() }
    }

    /// How long an answer stays usable.
    pub fn ttl(&self) -> Duration {
        Duration::from_millis(self.ttl_ms)
    }

    /// Take the latest answer about a window, replacing the one before it; latest wins.
    ///
    /// Returns the answer it replaced, if any, so a caller can tell a join from a move.
    pub fn publish(&mut self, participant: Participant, now_ms: u64) -> Option<Participant> {
        let key = participant.key();
        self.entries.insert(key, Entry { participant, at: now_ms }).map(|entry| entry.participant)
    }

    /// Replace the whole table with one answer, for a session that reports presence as a
    /// snapshot: a window the snapshot leaves out is gone now, not after the time to live.
    pub fn replace(&mut self, participants: impl IntoIterator<Item = Participant>, now_ms: u64) {
        self.entries.clear();
        for participant in participants {
            self.publish(participant, now_ms);
        }
    }

    /// A window left on purpose; an expired one is dropped by [`Presence::expire`] instead.
    pub fn remove(&mut self, actor: &str, window: &str) -> Option<Participant> {
        self.entries.remove(&(actor.to_owned(), window.to_owned())).map(|entry| entry.participant)
    }

    /// The latest answer about a window, even one that has expired.
    pub fn get(&self, actor: &str, window: &str) -> Option<&Participant> {
        self.entries.get(&(actor.to_owned(), window.to_owned())).map(|entry| &entry.participant)
    }

    /// The participants whose last answer is younger than the time to live, in a stable order.
    pub fn visible(&self, now_ms: u64) -> impl Iterator<Item = &Participant> + '_ {
        self.entries.values().filter(move |entry| self.alive(entry, now_ms)).map(|entry| &entry.participant)
    }

    /// Drop the entries that stopped talking; returns how many went.
    pub fn expire(&mut self, now_ms: u64) -> usize {
        let before = self.entries.len();
        let ttl = self.ttl_ms;
        let now = now_ms;
        self.entries.retain(|_, entry| now.saturating_sub(entry.at) < ttl);
        before - self.entries.len()
    }

    /// How many answers are kept, expired ones included.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no answer is kept at all.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drop every participant, for a session that ended.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn alive(&self, entry: &Entry, now_ms: u64) -> bool {
        now_ms.saturating_sub(entry.at) < self.ttl_ms
    }
}

/// The place a window publishes under [`craft_live::CURSOR`]: the tab it shows, the layer it
/// draws on and where its pointer is, in the drawing's world coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// Model space or the layout name, in the drawing's own words.
    pub space: String,
    /// The layer the participant draws on.
    pub layer: String,
    /// Where the pointer is over the drawing, when it is over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<[f64; 2]>,
}

/// The objects a window has selected, published under [`craft_live::SELECTION`].
///
/// The handles are the drawing table's, so a peer highlights the same objects whatever slots its
/// replica happens to hold them in (ADR 0002). Presence moves no version and takes no lock.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    /// The tab the selection belongs to.
    pub space: String,
    /// The selected objects, by handle, in the drawing table's order.
    pub handles: Vec<u64>,
}

/// Encode a place for [`LiveRoom::announce_place`](crate::LiveRoom::announce_place).
pub fn place_payload(place: &Place) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(place)
}

/// Encode a selection for [`LiveRoom::announce_selection`](crate::LiveRoom::announce_selection).
///
/// Handles are sorted and made unique first, so the same set always encodes the same bytes and a
/// repeated selection is not put on the wire again.
pub fn selection_payload(selection: &Selection) -> Result<Vec<u8>, serde_json::Error> {
    let mut handles = selection.handles.clone();
    handles.sort_unstable();
    handles.dedup();
    serde_json::to_vec(&Selection { space: selection.space.clone(), handles })
}

/// Decode the relay's latest values into one row per window.
///
/// Each window may publish either or both kinds; a kind that does not decode is left out instead
/// of failing the whole table, and a peer that published only a selection still appears. The
/// place is applied after the selection, so the tab and layer a row shows are the ones its cursor
/// named.
pub fn participants(presence: &[PeerPresence]) -> Vec<Participant> {
    let mut rows: BTreeMap<String, Participant> = BTreeMap::new();
    for entry in presence {
        if entry.kind != craft_live::CURSOR && entry.kind != craft_live::SELECTION {
            continue;
        }
        let id = entry.peer.id.as_str().to_owned();
        let row = rows.entry(id.clone()).or_insert_with(|| {
            let mut participant = Participant::new(entry.peer.id.as_str(), entry.peer.id.as_str());
            participant.name = entry.peer.display.clone();
            participant.role = match entry.peer.role {
                craft_live::Role::View => Role::Viewer,
                craft_live::Role::Edit | craft_live::Role::Comment => Role::Editor,
            };
            participant
        });
        if entry.kind == craft_live::SELECTION
            && let Ok(selection) = serde_json::from_slice::<Selection>(&entry.payload)
        {
            row.selection = selection.handles.into_iter().map(Handle).collect();
        }
    }
    for entry in presence {
        if entry.kind == craft_live::CURSOR
            && let Some(row) = rows.get_mut(entry.peer.id.as_str())
            && let Ok(place) = serde_json::from_slice::<Place>(&entry.payload)
        {
            row.space = place.space;
            row.layer = place.layer;
            row.cursor = place.cursor;
        }
    }
    rows.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_live::{Peer, PeerId, Role as LiveRole};

    fn entry(id: &str, kind: &str, payload: Vec<u8>) -> PeerPresence {
        PeerPresence { peer: Peer { id: PeerId::new(id), display: format!("{id} name"), role: LiveRole::Edit, at: None }, kind: kind.into(), payload }
    }

    /// The two kinds make one row per window; a selection-only peer still appears, and a kind
    /// this app does not know is left out instead of failing the table.
    #[test]
    fn both_kinds_make_one_row_and_a_selection_alone_is_a_peer() {
        let place = place_payload(&Place { space: "Sheet A".into(), layer: "Walls".into(), cursor: Some([1.0, 2.0]) }).unwrap();
        let selection = selection_payload(&Selection { space: "Sheet A".into(), handles: vec![9, 4, 9] }).unwrap();
        let rows = participants(&[
            entry("ann", craft_live::CURSOR, place),
            entry("ann", craft_live::SELECTION, selection),
            entry("vic", craft_live::SELECTION, selection_payload(&Selection { space: "Model".into(), handles: vec![2] }).unwrap()),
            entry("eve", "camera", b"{}".to_vec()),
        ]);
        assert_eq!(rows.len(), 2, "a window that published only an unknown kind has no place to show");
        let ann = rows.iter().find(|row| row.actor == "ann").expect("ann's row");
        assert_eq!((ann.space.as_str(), ann.layer.as_str()), ("Sheet A", "Walls"));
        assert_eq!(ann.cursor, Some([1.0, 2.0]));
        assert_eq!(ann.selection, vec![Handle(4), Handle(9)], "sorted and unique");
        let vic = rows.iter().find(|row| row.actor == "vic").expect("a selection-only peer");
        assert_eq!(vic.cursor, None);
        assert_eq!(vic.selection, vec![Handle(2)]);
        assert!(rows.iter().all(|row| row.actor != "eve"), "an unknown kind names no place worth showing");
    }

    /// The same set always encodes the same bytes, so a repeated selection is not sent again.
    #[test]
    fn a_selection_encodes_in_table_order() {
        let one = selection_payload(&Selection { space: "Model".into(), handles: vec![5, 1, 5] }).unwrap();
        let two = selection_payload(&Selection { space: "Model".into(), handles: vec![1, 5] }).unwrap();
        assert_eq!(one, two);
    }
}
