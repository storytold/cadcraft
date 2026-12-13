//! What a relay deployment counts, in the form a Prometheus scrape reads.
//!
//! The endpoint answers `GET /metrics` with the snapshot below, before any WebSocket upgrade and
//! without a token: commands the room accepted and refused, the bytes the host's journal holds,
//! the sessions and peers present, the store refusals, the join tickets, the oversize frames and
//! the refused connections. Nothing here is drawing content and nothing is a token.
//!
//! A host wires the same [`Counters`] into the pieces that count: [`LiveRelay::metered`]
//! (crate::LiveRelay), [`FileJournal`] (crate::FileJournal), the [`Listener`] (crate::Listener)
//! and its [`Cabinet`] (crate::Cabinet), which returns the snapshot for `/metrics`.
//!
//! ```
//! use cadcraft_collab_server::Counters;
//!
//! let counters = Counters::new();
//! counters.command_accepted();
//! counters.frame_refused();
//! let text = counters.snapshot().render();
//! assert!(text.contains("cadcraft_relay_commands_accepted_total 1"));
//! assert!(text.contains("cadcraft_relay_frames_refused_total 1"));
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::store::StoreError;

/// The largest command frame the relay accepts. It matches the socket's message limit, so a frame
/// the transport lets through still meets a bound here; a larger payload is refused and counted
/// instead of entering the journal.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// One scrape of a relay: the values a Prometheus endpoint publishes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    /// Commands the room committed and the journal accepted.
    pub commands_accepted: u64,
    /// Commands a role, a lock, the store or the size limit refused.
    pub commands_refused: u64,
    /// Bytes the host's journal file holds, header included.
    pub journal_bytes: u64,
    /// Versions the host's journal still holds after the last compaction.
    pub journal_versions: u64,
    /// Compactions that rewrote the journal around a snapshot.
    pub compactions: u64,
    /// Sessions the relay has admitted and not seen leave.
    pub sessions: u64,
    /// Connections the listener is serving right now.
    pub peers: u64,
    /// Store opens and reads refused for a torn tail.
    pub store_torn_tail: u64,
    /// Store reads and appends refused because the file changed after it was validated.
    pub store_changed: u64,
    /// Join tickets the cabinet refused.
    pub tickets_refused: u64,
    /// Frames above [`MAX_FRAME_BYTES`], refused before the room saw them.
    pub frames_refused: u64,
    /// Connections the listener turned away at its limit.
    pub connections_refused: u64,
}

impl Metrics {
    /// The snapshot in the Prometheus text exposition format (version 0.0.4).
    pub fn render(&self) -> String {
        use std::fmt::Write;

        let mut text = String::new();
        let mut counter = |name: &str, value: u64| {
            let _ = writeln!(text, "# TYPE {name} counter");
            let _ = writeln!(text, "{name} {value}");
        };
        counter("cadcraft_relay_commands_accepted_total", self.commands_accepted);
        counter("cadcraft_relay_commands_refused_total", self.commands_refused);
        counter("cadcraft_relay_store_torn_tail_total", self.store_torn_tail);
        counter("cadcraft_relay_store_changed_total", self.store_changed);
        counter("cadcraft_relay_tickets_refused_total", self.tickets_refused);
        counter("cadcraft_relay_frames_refused_total", self.frames_refused);
        counter("cadcraft_relay_connections_refused_total", self.connections_refused);
        counter("cadcraft_relay_compactions_total", self.compactions);
        for (name, value) in [
            ("cadcraft_relay_journal_bytes", self.journal_bytes),
            ("cadcraft_relay_journal_versions", self.journal_versions),
            ("cadcraft_relay_sessions", self.sessions),
            ("cadcraft_relay_peers", self.peers),
        ] {
            let _ = writeln!(text, "# TYPE {name} gauge");
            let _ = writeln!(text, "{name} {value}");
        }
        text
    }
}

/// The atomics behind [`Metrics`]: cheap to clone into every piece that counts.
#[derive(Debug, Default)]
pub struct Counters {
    commands_accepted: AtomicU64,
    commands_refused: AtomicU64,
    journal_bytes: AtomicU64,
    journal_versions: AtomicU64,
    compactions: AtomicU64,
    sessions: AtomicU64,
    peers: AtomicU64,
    store_torn_tail: AtomicU64,
    store_changed: AtomicU64,
    tickets_refused: AtomicU64,
    frames_refused: AtomicU64,
    connections_refused: AtomicU64,
}

impl Counters {
    /// A fresh set at zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// A handle shared with the pieces that count.
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::new())
    }

    fn add(counter: &AtomicU64) {
        let _ = counter.fetch_add(1, Ordering::Relaxed);
    }

    /// One command reached the journal.
    pub fn command_accepted(&self) {
        Self::add(&self.commands_accepted);
    }

    /// One command was refused before it reached the room or the journal.
    pub fn command_refused(&self) {
        Self::add(&self.commands_refused);
    }

    /// A command frame was above [`MAX_FRAME_BYTES`].
    pub fn frame_refused(&self) {
        Self::add(&self.frames_refused);
    }

    /// The cabinet refused a join ticket.
    pub fn ticket_refused(&self) {
        Self::add(&self.tickets_refused);
    }

    /// The listener turned a connection away at its limit.
    pub fn connection_refused(&self) {
        Self::add(&self.connections_refused);
    }

    /// A session joined; a resume does not count twice.
    pub fn session_joined(&self) {
        Self::add(&self.sessions);
    }

    /// A session left.
    pub fn session_left(&self) {
        let _ = self.sessions.fetch_sub(1, Ordering::Relaxed);
    }

    /// The journal's durable length, as the store last reported it.
    pub fn journal_bytes(&self, bytes: u64) {
        self.journal_bytes.store(bytes, Ordering::Relaxed);
    }

    /// The versions the journal still holds, as the store last reported them.
    pub fn journal_versions(&self, versions: u64) {
        self.journal_versions.store(versions, Ordering::Relaxed);
    }

    /// A compaction rewrote the journal: its new size, its retained versions and one more run.
    pub fn compacted(&self, bytes: u64, versions: u64) {
        self.journal_bytes.store(bytes, Ordering::Relaxed);
        self.journal_versions.store(versions, Ordering::Relaxed);
        Self::add(&self.compactions);
    }

    /// A store operation was refused; the kind decides the counter.
    pub fn store_refused(&self, error: &StoreError) {
        match error {
            StoreError::TornTail { .. } => Self::add(&self.store_torn_tail),
            StoreError::Changed { .. } => Self::add(&self.store_changed),
            _ => {}
        }
    }

    /// A peer connection is open for as long as the guard lives.
    pub fn peer(&self) -> PeerGuard<'_> {
        let _ = self.peers.fetch_add(1, Ordering::Relaxed);
        PeerGuard(self)
    }

    /// Connections being served right now.
    pub fn live_peers(&self) -> u64 {
        self.peers.load(Ordering::Relaxed)
    }

    /// The current values.
    pub fn snapshot(&self) -> Metrics {
        Metrics {
            commands_accepted: self.commands_accepted.load(Ordering::Relaxed),
            commands_refused: self.commands_refused.load(Ordering::Relaxed),
            journal_bytes: self.journal_bytes.load(Ordering::Relaxed),
            journal_versions: self.journal_versions.load(Ordering::Relaxed),
            compactions: self.compactions.load(Ordering::Relaxed),
            sessions: self.sessions.load(Ordering::Relaxed),
            peers: self.peers.load(Ordering::Relaxed),
            store_torn_tail: self.store_torn_tail.load(Ordering::Relaxed),
            store_changed: self.store_changed.load(Ordering::Relaxed),
            tickets_refused: self.tickets_refused.load(Ordering::Relaxed),
            frames_refused: self.frames_refused.load(Ordering::Relaxed),
            connections_refused: self.connections_refused.load(Ordering::Relaxed),
        }
    }
}

/// Keeps [`Counters::live_peers`] honest for one connection.
pub struct PeerGuard<'a>(&'a Counters);

impl Drop for PeerGuard<'_> {
    fn drop(&mut self) {
        let _ = self.0.peers.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_publishes_counters_and_gauges_by_name() {
        let counters = Counters::new();
        counters.command_accepted();
        counters.command_accepted();
        counters.command_refused();
        counters.compacted(32, 0);
        counters.journal_bytes(64);
        counters.journal_versions(3);
        counters.session_joined();
        counters.ticket_refused();
        counters.store_refused(&StoreError::TornTail { path: "/j".into(), offset: 8, kept: 0 });
        counters.store_refused(&StoreError::Changed { path: "/j".into(), expected: 8, actual: 9 });
        {
            let _peer = counters.peer();
            assert_eq!(counters.snapshot().peers, 1);
        }
        let metrics = counters.snapshot();
        assert_eq!((metrics.commands_accepted, metrics.commands_refused), (2, 1));
        assert_eq!((metrics.store_torn_tail, metrics.store_changed), (1, 1));
        assert_eq!(metrics.peers, 0, "a closed connection is no peer");

        let text = metrics.render();
        assert!(text.contains("# TYPE cadcraft_relay_commands_accepted_total counter"));
        assert!(text.contains("cadcraft_relay_commands_accepted_total 2"));
        assert!(text.contains("cadcraft_relay_store_torn_tail_total 1"));
        assert!(text.contains("cadcraft_relay_store_changed_total 1"));
        assert!(text.contains("# TYPE cadcraft_relay_sessions gauge"));
        assert!(text.contains("cadcraft_relay_journal_bytes 64"));
        assert!(text.contains("cadcraft_relay_journal_versions 3"));
        assert!(text.contains("cadcraft_relay_compactions_total 1"));
        assert!(text.contains("cadcraft_relay_tickets_refused_total 1"));
        assert!(!text.contains("segments"), "no drawing bytes reach the scrape");
    }
}
