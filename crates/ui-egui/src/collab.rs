//! The shared session behind the `collab` feature: the flag, the driver and the sync words.
//!
//! The feature is off by default, so a build without it has no session code and stays the
//! single-user editor it was. When the app enables it, [`Collab`] owns the transport-free
//! [`Driver`] and reports the state the cabinet's `session-state.status` carries. The socket,
//! the host bridge and the participant list are added on top; this module only fixes the seam
//! and the words, so the front end never invents its own sync vocabulary.

use cadcraft_collab_client::{Driver, Event, Status};
use cadcraft_doc::Drawing;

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

/// The shared session as the front end holds it: off until the app enables it.
#[derive(Debug)]
pub struct Collab {
    driver: Option<Driver>,
}

impl Collab {
    /// The feature is off: no driver, no requests, no session words beyond `offline`.
    pub fn disabled() -> Self {
        Collab { driver: None }
    }

    /// The session is on: a replica of `drawing` at `version`, waiting for its first answer.
    pub fn start(drawing: Drawing, version: u64) -> Self {
        Collab { driver: Some(Driver::connecting(drawing, version)) }
    }

    /// Whether the app turned the session on.
    pub fn is_enabled(&self) -> bool {
        self.driver.is_some()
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

    /// Apply a change set the host delivered; no-op when the feature is off.
    pub fn apply(&mut self, version: u64, changes: &[cadcraft_collab_client::Change]) -> Option<Result<Event, cadcraft_collab_client::DriverError>> {
        self.driver.as_mut().map(|driver| driver.broadcast(version, changes))
    }

    /// Turn the session off again; a queued request is dropped with the session.
    pub fn stop(&mut self) {
        self.driver = None;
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
}
