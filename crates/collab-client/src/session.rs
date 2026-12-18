//! A session: the driver, the link under it and the requests that survive a reconnect.
//!
//! [`Driver`](crate::Driver) keeps the replica in step and holds the ids it waits for. This layer
//! owns what the driver deliberately does not: the payloads, the resend after a reconnect or a
//! gap, and the link itself. The room answers a repeated id from its window (ADR 0003), so a
//! resend is safe; the session never invents an id or changes a payload.

use cadcraft_doc::Drawing;

use crate::driver::{Driver, DriverError, Event};
use crate::transport::{Transport, TransportError};

/// What an answer did, or why it could not be applied.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The replica moved, repeated a version, or the request was refused.
    Event(Event),
    /// The answer is ahead of the replica: take a snapshot and call [`Session::resync`].
    Resync { expected: u64, got: u64 },
    /// The answer did not fit: the replica needs a snapshot before it is used again.
    Failed(DriverError),
}

/// A request waiting for its answer, with the payload a reconnect sends again.
#[derive(Debug)]
struct Queued {
    id: String,
    payload: String,
    /// Whether the current link has already taken it; a reconnect clears this.
    sent: bool,
}

/// One participant's session: a replica, the link that carries its requests and the resend queue.
#[derive(Debug)]
pub struct Session<T: Transport> {
    driver: Driver,
    transport: T,
    queue: Vec<Queued>,
}

impl<T: Transport> Session<T> {
    /// A session over `driver` and `transport`.
    pub fn new(driver: Driver, transport: T) -> Self {
        Session { driver, transport, queue: Vec::new() }
    }

    /// The replica and the state a sync indicator shows.
    pub fn driver(&self) -> &Driver {
        &self.driver
    }

    /// The link, for the room's end of a loopback.
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// The link, for the room's end of a loopback.
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Queue a request and send it. It changes nothing locally until the room answers, and it
    /// stays queued until then, so a closed link loses nothing.
    pub fn submit(&mut self, id: impl Into<String>, payload: impl Into<String>) -> Result<(), TransportError> {
        let id = id.into();
        self.driver.enqueue(id.clone());
        self.queue.push(Queued { id, payload: payload.into(), sent: false });
        self.flush()
    }

    /// Send everything the current link has not taken yet, in send order. The first failure
    /// marks the session offline and leaves the rest queued.
    pub fn flush(&mut self) -> Result<(), TransportError> {
        let mut index = 0;
        while index < self.queue.len() {
            if !self.queue[index].sent {
                let id = &self.queue[index].id;
                let payload = &self.queue[index].payload;
                match self.transport.send(id, payload) {
                    Ok(()) => self.queue[index].sent = true,
                    Err(error) => {
                        self.driver.disconnected();
                        return Err(error);
                    }
                }
            }
            index += 1;
        }
        Ok(())
    }

    /// Apply the answers the link delivered since the last call.
    pub fn poll(&mut self) -> Vec<Outcome> {
        let answers = self.transport.take();
        let mut outcomes = Vec::with_capacity(answers.len());
        for answer in answers {
            let applied = self.driver.answer(answer.version, &answer.changes, answer.request.as_deref());
            if applied.is_ok()
                && let Some(request) = &answer.request
            {
                self.forget(request);
            }
            outcomes.push(match applied {
                Ok(event) => Outcome::Event(event),
                Err(DriverError::Gap { expected, got }) => Outcome::Resync { expected, got },
                Err(error) => Outcome::Failed(error),
            });
        }
        outcomes
    }

    /// The room refused `id`: drop it from the outbox and never resend it.
    pub fn refuse(&mut self, id: &str) -> Event {
        self.forget(id);
        self.driver.reject(id)
    }

    /// The link closed; requests stay queued for [`Session::reconnect`].
    pub fn disconnect(&mut self) {
        self.driver.disconnected();
    }

    /// Dial again over `transport` and resend every unanswered request in send order.
    pub fn reconnect(&mut self, transport: T) -> Result<(), TransportError> {
        self.driver.reconnecting();
        self.transport = transport;
        self.retry();
        self.flush()
    }

    /// Replace the replica with the room's snapshot after joining, a gap or a poisoned replica,
    /// then resend the requests still unanswered.
    pub fn resync(&mut self, drawing: Drawing, version: u64) -> Result<(), TransportError> {
        self.driver.resync(drawing, version);
        self.retry();
        self.flush()
    }

    /// Whether the replica cannot be used until [`Session::resync`] replaces it.
    ///
    /// A version gap is not included: it arrives as [`Outcome::Resync`], which the caller handles
    /// before the replica is poisoned.
    pub fn needs_snapshot(&self) -> bool {
        self.driver.needs_snapshot()
    }

    fn retry(&mut self) {
        for queued in &mut self.queue {
            queued.sent = false;
        }
    }

    fn forget(&mut self, id: &str) {
        if let Some(index) = self.queue.iter().position(|queued| queued.id == id) {
            self.queue.remove(index);
        }
    }
}
