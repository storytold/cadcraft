//! The replica, the version order and the requests still waiting for an answer.

use cadcraft_collab::{Change, CollabError, apply};
use cadcraft_doc::Drawing;

/// Why an answer could not be applied.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DriverError {
    /// The answer is for a version this replica has not reached: a message was lost and only a
    /// snapshot can put the replica back in step.
    #[error("an answer arrived for version {got}, but this replica is at {expected}: resynchronise")]
    Gap { expected: u64, got: u64 },
    /// The change set does not fit the replica. The drawing may be partly changed; the caller
    /// must take a snapshot before using it again.
    #[error("the change set does not fit this replica: {0}")]
    Change(#[from] CollabError),
    /// An earlier change set left the replica half applied; it is not usable until resynchronised.
    #[error("the replica is behind a failed change set: resynchronise before applying more")]
    Poisoned,
}

/// The state of one participant's connection, in the cabinet's `session-state.status` words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Dialling, or waiting for the snapshot that starts the replica.
    Connecting,
    /// The replica is at the server's version and nothing is waiting for an answer.
    InSync,
    /// The connection is open but a request is unanswered, or the replica is catching up.
    Pending,
    /// The transport closed; a reconnect is scheduled.
    Offline,
    /// The replica cannot be used until it is replaced by a snapshot.
    Error,
}

/// What an answer did to the replica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The change set was applied and the replica moved to `version`.
    Applied { version: u64 },
    /// The answer named a version this replica already shows; it changed nothing.
    Repeated { version: u64 },
    /// A request was refused and left the outbox; it is not applied and is not resent.
    Rejected,
    /// A snapshot replaced the replica at `version`.
    Resynced { version: u64 },
}

/// One participant's replica and the requests waiting for the server's answer.
///
/// Requests are opaque identifiers here: what the application sends is the command layer's
/// business, while the driver only needs to know when an answer empties a request from the
/// outbox. An identifier is never sent twice by the driver itself; the caller retries through
/// [`Driver::resync`], and the server answers a repeated identifier from its window (ADR 0003).
#[derive(Debug)]
pub struct Driver {
    drawing: Drawing,
    version: u64,
    pending: Vec<String>,
    status: Status,
    poisoned: bool,
    /// A version was missed; only a snapshot can catch the replica up.
    behind: bool,
}

impl Driver {
    /// A replica of `drawing` at `version`, connected and with nothing waiting.
    pub fn new(drawing: Drawing, version: u64) -> Self {
        Driver { drawing, version, pending: Vec::new(), status: Status::InSync, poisoned: false, behind: false }
    }

    /// A replica that still waits for its first answer (or for a snapshot).
    pub fn connecting(drawing: Drawing, version: u64) -> Self {
        Driver { drawing, version, pending: Vec::new(), status: Status::Connecting, poisoned: false, behind: false }
    }

    /// The replica; equal to the server's drawing once every answer arrived.
    pub fn drawing(&self) -> &Drawing {
        &self.drawing
    }

    /// The replica, writable for a lock-free text the relay resolved: a text write moves no
    /// version and is not an answer the server sent.
    pub(crate) fn drawing_mut(&mut self) -> &mut Drawing {
        &mut self.drawing
    }

    /// The version this replica shows.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The state a sync indicator shows.
    pub fn status(&self) -> Status {
        self.status
    }

    /// Requests sent and not answered yet, in the order they were sent.
    pub fn outbox(&self) -> &[String] {
        &self.pending
    }

    /// Queue a request to send. It changes nothing locally until an answer arrives.
    pub fn enqueue(&mut self, request: impl Into<String>) {
        self.pending.push(request.into());
        self.refresh();
    }

    /// Apply an answer for `version` and, if the request it answers is given, empty it from the
    /// outbox. An answer for a version already shown is [`Event::Repeated`] and still empties its
    /// request: the server answered it, even if this replica saw the result through a broadcast.
    pub fn answer(&mut self, version: u64, changes: &[Change], request: Option<&str>) -> Result<Event, DriverError> {
        if self.poisoned {
            return Err(DriverError::Poisoned);
        }
        if version <= self.version {
            if let Some(request) = request {
                self.complete(request);
            } else {
                // The room answered, even though the version changed nothing.
                self.settle();
            }
            return Ok(Event::Repeated { version });
        }
        if version != self.version.saturating_add(1) {
            // The replica stays behind until a snapshot replaces it: emptying the outbox must not
            // report a caught-up replica that never caught up.
            self.behind = true;
            if self.status != Status::Offline {
                self.status = Status::Pending;
            }
            return Err(DriverError::Gap { expected: self.version.saturating_add(1), got: version });
        }
        if let Err(error) = apply(&mut self.drawing, changes) {
            // `apply` stops at the change that did not fit and leaves the drawing partly
            // changed; only a snapshot makes it safe to use again.
            self.poisoned = true;
            self.status = Status::Error;
            return Err(DriverError::Change(error));
        }
        self.version = version;
        // `behind` is not cleared here: a gap discards the version that skipped ahead, so only a
        // snapshot can fill it in. A delayed lower version must not make the replica look caught
        // up while the missed one is still absent.
        if let Some(request) = request {
            self.complete(request);
        } else {
            self.settle();
        }
        Ok(Event::Applied { version })
    }

    /// Apply a change set the server broadcast for another participant's operation.
    pub fn broadcast(&mut self, version: u64, changes: &[Change]) -> Result<Event, DriverError> {
        self.answer(version, changes, None)
    }

    /// Forget a request the server refused. It is never applied, and resending it after a
    /// reconnect would only be refused again.
    pub fn reject(&mut self, request: &str) -> Event {
        self.complete(request);
        Event::Rejected
    }

    /// Replace the replica with the room's drawing: the first join or a reconnect. The requests
    /// still waiting stay queued; the server answers a repeated identifier from its window.
    pub fn resync(&mut self, drawing: Drawing, version: u64) -> Event {
        self.drawing = drawing;
        self.version = version;
        self.poisoned = false;
        self.behind = false;
        self.status = Status::InSync;
        self.refresh();
        Event::Resynced { version }
    }

    /// The transport closed; requests stay queued for the reconnect. A poisoned replica keeps
    /// reporting the error: its link state is not what makes it usable.
    pub fn disconnected(&mut self) {
        self.status = if self.poisoned { Status::Error } else { Status::Offline };
    }

    /// A reconnect is being dialled. As with [`Driver::disconnected`], a poisoned replica keeps
    /// reporting `Error`.
    pub fn reconnecting(&mut self) {
        self.status = if self.poisoned { Status::Error } else { Status::Connecting };
    }

    /// A failure a reconnect will not fix by itself; the replica needs a snapshot.
    pub fn failed(&mut self) {
        self.poisoned = true;
        self.status = Status::Error;
    }

    /// Whether the replica cannot be used until [`Driver::resync`] replaces it.
    ///
    /// Independent of the connection state: a disconnect or reconnect changes `status` but does
    /// not make a poisoned replica usable.
    pub fn needs_snapshot(&self) -> bool {
        self.poisoned || self.status == Status::Error
    }

    fn complete(&mut self, request: &str) {
        if let Some(index) = self.pending.iter().position(|id| id == request) {
            self.pending.remove(index);
        }
        // A request left the outbox because the room answered it (applied or refused): that is a
        // connection event, unlike a queue change.
        self.settle();
    }

    /// Recompute the state after a queue change. Queueing is not a connection event: a session
    /// that is still dialling stays `Connecting` until the room answers.
    fn refresh(&mut self) {
        self.update_status(false);
    }

    /// Recompute the state after the room answered, including a repeated answer: the session is no
    /// longer merely dialling.
    fn settle(&mut self) {
        self.update_status(true);
    }

    fn update_status(&mut self, answered: bool) {
        // The indicator must not say "synced" for a replica every answer refuses: the outbox
        // emptying is a connection event, not a repair.
        if self.poisoned {
            self.status = Status::Error;
            return;
        }
        match self.status {
            Status::Offline | Status::Error => return,
            Status::Connecting if !answered => return,
            _ => {}
        }
        self.status = if self.pending.is_empty() && !self.behind { Status::InSync } else { Status::Pending };
    }
}
