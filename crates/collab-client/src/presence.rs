//! Who else is in the session and where they are.
//!
//! Presence is ephemeral: publishing it moves a clock, not the drawing, so it never enters a
//! version, the journal or a snapshot. The server stamps each participant's role from the session
//! credential before forwarding it; this type only keeps the latest answer per participant and
//! drops the ones that stopped talking, so a closed window disappears without an explicit leave.

use std::collections::BTreeMap;
use std::time::Duration;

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
