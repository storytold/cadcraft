//! The answers a repeated request is served from, bounded by count (ADR 0003).
//!
//! The room deduplicates a request by its identifier, never by its payload: a reconnect resends
//! the same identifier with the same bytes, and the room answers it with the version and change
//! set of the first execution instead of running the command again. ADR 0003 asks for at least
//! 24 hours or 10 000 operations; this window keeps the last
//! [`DEFAULT_RETRY_WINDOW`] answers, so memory stays bounded while a reconnect that arrives
//! quickly is always answered.

use std::collections::VecDeque;

use cadcraft_collab::Change;

/// How many answers the default window keeps: the ADR 0003 lower bound in operations.
pub const DEFAULT_RETRY_WINDOW: usize = 10_000;

/// One answer the room still holds: the request's owner and identifier, and what it produced.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    actor: String,
    request: String,
    version: u64,
    changes: Vec<Change>,
}

/// The answers a repeated request can still be served from, oldest first.
#[derive(Clone, Debug)]
pub struct RetryWindow {
    capacity: usize,
    entries: VecDeque<Held>,
}

impl Default for RetryWindow {
    fn default() -> Self {
        RetryWindow::with_capacity(DEFAULT_RETRY_WINDOW)
    }
}

impl RetryWindow {
    /// A window holding at most `capacity` answers; a capacity of zero still holds the last one,
    /// so an answer that is being delivered is never immediately unknown to its own retry.
    pub fn with_capacity(capacity: usize) -> Self {
        RetryWindow { capacity: capacity.max(1), entries: VecDeque::new() }
    }

    /// How many answers are held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no answer is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The answer held for `actor`'s `request`, when the window still has it.
    pub fn held(&self, actor: &str, request: &str) -> Option<(u64, Vec<Change>)> {
        self.entries.iter().find(|held| held.actor == actor && held.request == request).map(|held| (held.version, held.changes.clone()))
    }

    /// Keep the answer `request` produced. The oldest answer is forgotten when the window is full;
    /// identifiers are unique per actor for the life of a session, so no live answer is replaced.
    pub fn remember(&mut self, actor: &str, request: &str, version: u64, changes: &[Change]) {
        self.entries.push_back(Held { actor: actor.to_owned(), request: request.to_owned(), version, changes: changes.to_vec() });
        while self.entries.len() > self.capacity {
            self.entries.pop_front();
        }
    }

    /// Drop every answer, as a room restart without a journal does.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_answer_leaves_when_the_window_is_full() {
        let mut window = RetryWindow::with_capacity(2);
        window.remember("ann", "a1", 1, &[]);
        window.remember("ann", "a2", 2, &[]);
        window.remember("ann", "a3", 3, &[]);

        assert_eq!(window.len(), 2);
        assert!(window.held("ann", "a1").is_none(), "the oldest answer is gone");
        assert_eq!(window.held("ann", "a2").map(|held| held.0), Some(2));
        assert_eq!(window.held("ann", "a3").map(|held| held.0), Some(3));
    }

    #[test]
    fn one_actor_does_not_answer_another_actors_request() {
        let mut window = RetryWindow::default();
        window.remember("ann", "a1", 4, &[]);

        assert_eq!(window.held("ann", "a1").map(|held| held.0), Some(4));
        assert!(window.held("bob", "a1").is_none(), "a request id is unique per participant, not globally");
    }
}
