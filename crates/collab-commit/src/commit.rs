//! The page's commit to the cabinet: a Save waits for the cabinet's answer.
//!
//! A browser's `fetch` cannot answer inside the click, so the save job a page builds at Save is
//! queued here and sent when the shell polls it. The engine keeps the drawing unsaved while the
//! job waits: only a `200`/`201` with `{version, etag}` marks the snapshot saved, and the etag
//! becomes the next commit's `expectedVersion`. A `409` is a conflict and any other `4xx` a
//! refusal — both drop the job and leave the drawing unsaved. A transport failure or a `5xx` is
//! not a decision: the same job stays queued (same bytes, same version, same identity) and is
//! sent again after [`RETRY_MS`], so a lost answer or a dropped connection never loses the save.

use craft_cloud::Error as CloudError;
use craft_cloud_ui::cloud::Fault;
use serde_json::Value;

use crate::cabinet::{Answer, Publication};

/// How long a retryable failure waits before the same save job is sent again.
pub const RETRY_MS: u64 = 1_000;

/// What the cabinet answered one save job, before the job's loss lists are attached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// `200`/`201` with `{version, etag}`: the cabinet took the job as the new version.
    Saved {
        /// The version the cabinet numbered it, when it named one.
        version: Option<u64>,
        /// The etag the next commit names as `expectedVersion`.
        etag: String,
    },
    /// `409`: the cabinet holds another copy. The previous version stays and the job is dropped.
    Conflict {
        /// What the cabinet said about the copy it holds.
        reason: String,
    },
    /// Another `4xx` refusal: nothing was published and the job is dropped.
    Refused {
        /// What the cabinet answered.
        reason: String,
    },
    /// No decision (transport error, `5xx`, a malformed `2xx`): keep the job and send it again.
    Retryable {
        /// Why there is no decision yet.
        reason: String,
    },
}

impl Verdict {
    /// Read one HTTP answer of the commit endpoint.
    pub fn of(status: u16, body: &[u8]) -> Self {
        match status {
            200 | 201 => match saved(parse(body)) {
                Some((version, etag)) => Verdict::Saved { version, etag },
                None => Verdict::Retryable { reason: format!("the cabinet's answer is not {{version, etag}}: {}", snippet(body)) },
            },
            409 => Verdict::Conflict { reason: conflict_reason(body) },
            // 408 and 429 ask for the same request again; any other 4xx is a refusal.
            400..=499 if status != 408 && status != 429 => Verdict::Refused { reason: refusal_reason(status, body) },
            _ => Verdict::Retryable { reason: format!("the cabinet answered {status}: {}", snippet(body)) },
        }
    }

    /// No answer came from the cabinet (a dropped connection, offline, a refused dial).
    pub fn transport(error: impl Into<String>) -> Self {
        Verdict::Retryable { reason: format!("the cabinet could not be reached: {}", error.into()) }
    }

    /// Read a failure of the shared cloud contract (`craft_cloud::Error`) into the same decision.
    ///
    /// A provider reachable through `craft_cloud::Files::write` already says `Conflict` for a
    /// stale etag and `Unreachable` for a transient failure; the mapping keeps those two distinct
    /// and sends every other contract refusal to [`Verdict::Refused`].
    pub fn from_error(error: CloudError) -> Self {
        match error {
            CloudError::Unreachable(detail) => Verdict::Retryable { reason: format!("the cabinet could not be reached: {detail}") },
            CloudError::Conflict(reason) => {
                let reason = if reason.is_empty() { "the cabinet holds another copy".to_owned() } else { format!("the cabinet holds {reason}") };
                Verdict::Conflict { reason }
            }
            other => Verdict::Refused { reason: other.to_string() },
        }
    }

    /// The contract fault this verdict carries: a `409`/contract conflict is [`Fault::Conflict`],
    /// a refusal is [`Fault::Refused`], and a saved or retryable answer has none.
    pub fn fault(&self) -> Option<Fault> {
        match self {
            Verdict::Conflict { .. } => Some(Fault::Conflict),
            Verdict::Refused { reason } => Some(Fault::Refused(reason.clone())),
            Verdict::Saved { .. } | Verdict::Retryable { .. } => None,
        }
    }

    /// The cabinet's decision as an [`Answer`] carrying the publication's lists and its entry,
    /// or the reason to retry.
    pub fn decided(&self, publication: &Publication) -> Result<Answer, String> {
        let lists = publication.lists.clone();
        match self {
            Verdict::Saved { etag, .. } => Ok(Answer::saved(publication.saved_entry(etag.clone()), lists)),
            Verdict::Conflict { .. } => Ok(Answer::conflict(lists)),
            Verdict::Refused { reason } => Ok(Answer::refused(reason.clone(), lists)),
            Verdict::Retryable { reason } => Err(reason.clone()),
        }
    }
}

/// What the shell must do now: start one request, or wait for an answer or the retry time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Start a `fetch` for this exact save job.
    Send(Box<Publication>),
    /// Nothing to send now.
    Idle,
}

/// What settling a cabinet answer told the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settled {
    /// The cabinet took the job; the document is saved at the snapshot this job was built from.
    Saved {
        /// The job that was accepted.
        publication: Publication,
        /// The version the cabinet numbered it, when it named one.
        version: Option<u64>,
        /// The cabinet's answer carrying the job's lists.
        answer: Answer,
    },
    /// The cabinet refused or conflicted: the job is dropped and the document stays unsaved.
    Refused {
        /// The refused job (its bytes are the copy a conflict leaves for the user).
        publication: Publication,
        /// The cabinet's answer carrying the job's lists.
        answer: Answer,
        /// What the cabinet said, for the status line.
        reason: String,
    },
    /// No decision yet; the same job stays queued and is sent again after the retry time.
    Retry {
        /// The job that will be sent again.
        publication: Publication,
        /// Why there is no decision yet.
        reason: String,
    },
    /// The answer did not belong to the job waiting here.
    Stale,
}

struct Pending {
    publication: Publication,
    in_flight: bool,
}

/// One page's commit queue: the unanswered save job, its expected version and retry state.
///
/// One job waits at a time. A second Save while the first is waiting is refused (the caller keeps
/// the drawing unsaved), so a newer version never overtakes the one whose answer is on its way.
pub struct SaveQueue {
    expected: Option<String>,
    pending: Option<Pending>,
    last_error: Option<String>,
    retry_at_ms: u64,
}

impl Default for SaveQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl SaveQueue {
    /// A link to a file the cabinet has no copy of yet: the first job carries no expected version.
    pub fn new() -> Self {
        SaveQueue { expected: None, pending: None, last_error: None, retry_at_ms: 0 }
    }

    /// A link that already knows the cabinet's etag for the file (a reopened page or a rejoin).
    pub fn with_expected(etag: impl Into<String>) -> Self {
        SaveQueue { expected: Some(etag.into()), pending: None, last_error: None, retry_at_ms: 0 }
    }

    /// The etag the next job names as `expectedVersion`; `None` before the first accepted commit.
    pub fn expected(&self) -> Option<&str> {
        self.expected.as_deref()
    }

    /// Whether a save job is waiting for the cabinet's decision (on its way or waiting to retry).
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The save job waiting for its answer, if any.
    pub fn pending_publication(&self) -> Option<&Publication> {
        self.pending.as_ref().map(|pending| &pending.publication)
    }

    /// The last refusal, conflict or retry line, as the page shows it; cleared by a saved answer.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Queue a save job. The job carries the etag of the previous accepted commit. A job already
    /// waiting is not replaced: the newer publication is handed back and the caller keeps the
    /// drawing unsaved until the waiting one is decided.
    pub fn submit(&mut self, mut publication: Publication) -> Result<(), Box<Publication>> {
        if self.pending.is_some() {
            return Err(Box::new(publication));
        }
        publication.set_expected(self.expected.clone());
        self.pending = Some(Pending { publication, in_flight: false });
        self.retry_at_ms = 0;
        self.last_error = None;
        Ok(())
    }

    /// The shell's regular beat: hand out the waiting job when it is due, once at a time.
    pub fn poll(&mut self, now_ms: u64) -> Step {
        let Some(pending) = self.pending.as_mut() else { return Step::Idle };
        if pending.in_flight || now_ms < self.retry_at_ms {
            return Step::Idle;
        }
        pending.in_flight = true;
        Step::Send(Box::new(pending.publication.clone()))
    }

    /// Settle the cabinet's answer to `identity` (`Publication::identity` of the sent job).
    pub fn settle(&mut self, identity: &str, verdict: Verdict, now_ms: u64) -> Settled {
        let matches = self.pending.as_ref().is_some_and(|pending| pending.publication.identity() == identity);
        if !matches {
            return Settled::Stale;
        }
        match verdict {
            Verdict::Saved { version, etag } => {
                let Some(pending) = self.pending.take() else { return Settled::Stale };
                let entry = pending.publication.saved_entry(etag);
                self.expected = entry.etag.clone();
                self.last_error = None;
                self.retry_at_ms = 0;
                let answer = Answer::saved(entry, pending.publication.lists.clone());
                Settled::Saved { publication: pending.publication, version, answer }
            }
            Verdict::Conflict { reason } => {
                let Some(pending) = self.pending.take() else { return Settled::Stale };
                self.last_error = Some(reason.clone());
                let answer = Answer::conflict(pending.publication.lists.clone());
                Settled::Refused { publication: pending.publication, answer, reason }
            }
            Verdict::Refused { reason } => {
                let Some(pending) = self.pending.take() else { return Settled::Stale };
                self.last_error = Some(reason.clone());
                let answer = Answer::refused(reason.clone(), pending.publication.lists.clone());
                Settled::Refused { publication: pending.publication, answer, reason }
            }
            Verdict::Retryable { reason } => {
                let Some(pending) = self.pending.as_mut() else { return Settled::Stale };
                pending.in_flight = false;
                self.last_error = Some(reason.clone());
                self.retry_at_ms = now_ms.saturating_add(RETRY_MS);
                Settled::Retry { publication: pending.publication.clone(), reason }
            }
        }
    }
}

fn parse(body: &[u8]) -> Option<Value> {
    serde_json::from_slice(body).ok()
}

fn saved(value: Option<Value>) -> Option<(Option<u64>, String)> {
    let value = value?;
    let etag = value.get("etag").and_then(Value::as_str).filter(|etag| !etag.is_empty())?;
    let version = value.get("version").and_then(Value::as_u64);
    Some((version, etag.to_owned()))
}

fn conflict_reason(body: &[u8]) -> String {
    let value = parse(body);
    let named = value
        .as_ref()
        .and_then(|value| value.get("etag"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| value.as_ref().and_then(|value| value.get("version")).and_then(Value::as_u64).map(|version| format!("version {version}")));
    match named {
        Some(named) => format!("the cabinet holds {named}"),
        None => format!("the cabinet holds another copy: {}", snippet(body)),
    }
}

fn refusal_reason(status: u16, body: &[u8]) -> String {
    let message = parse(body)
        .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_owned))
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| snippet(body));
    format!("the cabinet refused the commit ({status}): {message}")
}

fn snippet(body: &[u8]) -> String {
    const LIMIT: usize = 120;
    if body.is_empty() {
        return "no answer".to_owned();
    }
    let text = String::from_utf8_lossy(&body[..body.len().min(LIMIT)]);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CommitPlan;

    fn save_job(version: u64, bytes: &[u8]) -> Publication {
        let plan = CommitPlan { version, bytes: bytes.to_vec(), not_saved: Default::default(), unsupported: Default::default() };
        Publication::new(&plan, "file-1", "plan.dxf", None::<String>)
    }

    #[test]
    fn the_answers_are_read_as_the_cabinet_decides_them() {
        assert_eq!(Verdict::of(200, br#"{"version":3,"etag":"etag-3"}"#), Verdict::Saved { version: Some(3), etag: "etag-3".to_owned() });
        assert_eq!(Verdict::of(201, br#"{"version":4,"etag":"e4"}"#), Verdict::Saved { version: Some(4), etag: "e4".to_owned() });
        let conflict = Verdict::of(409, br#"{"etag":"etag-9"}"#);
        assert!(matches!(&conflict, Verdict::Conflict { reason } if reason.contains("etag-9")), "{conflict:?}");
        assert_eq!(conflict.fault(), Some(Fault::Conflict), "a 409 is the contract's Fault::Conflict");
        let refused = Verdict::of(403, br#"{"error":"viewer may not commit"}"#);
        assert!(matches!(&refused, Verdict::Refused { reason } if reason.contains("403") && reason.contains("viewer")), "{refused:?}");
        assert!(matches!(refused.fault(), Some(Fault::Refused(reason)) if reason.contains("viewer")), "{refused:?}");
        assert!(matches!(Verdict::of(500, b"down"), Verdict::Retryable { .. }));
        assert!(matches!(Verdict::of(200, b"not json"), Verdict::Retryable { .. }));
        assert!(matches!(Verdict::of(200, br#"{"version":1}"#), Verdict::Retryable { .. }), "no etag is no decision");

        let cloud_conflict = Verdict::from_error(CloudError::Conflict("etag-9".into()));
        assert_eq!(cloud_conflict.fault(), Some(Fault::Conflict));
        assert!(
            matches!(Verdict::from_error(CloudError::Unreachable("timeout".into())), Verdict::Retryable { reason } if reason.contains("timeout"))
        );
        assert!(
            matches!(Verdict::from_error(CloudError::Forbidden("read only".into())), Verdict::Refused { reason } if reason.contains("read only"))
        );

        let publication = save_job(3, b"bytes");
        let answer = conflict.decided(&publication).expect("a conflict is a decision");
        assert!(answer.keeps_copy());
        assert_eq!(answer.fault(), Some(&Fault::Conflict));
    }

    /// The test fails without the fix: a dropped connection keeps the job (same bytes, same
    /// identity, expected version unchanged) and the next poll after the delay sends it again;
    /// only the cabinet's `200` marks it saved and advances the expected version.
    #[test]
    fn a_pending_commit_survives_a_dropped_connection_and_is_sent_again() {
        let mut queue = SaveQueue::new();
        let first = save_job(4, b"drawing bytes");
        queue.submit(first.clone()).expect("the first save is queued");
        assert!(queue.pending(), "the save waits for the answer");
        assert_eq!(queue.poll(0), Step::Send(Box::new(first.clone())), "the shell sends the job");
        assert_eq!(queue.poll(0), Step::Idle, "one request is in flight at a time");

        // The connection drops before the cabinet answers: nothing is saved and nothing is lost.
        let key = first.identity();
        let retry = queue.settle(&key, Verdict::transport("connection reset"), 100);
        assert!(matches!(&retry, Settled::Retry { reason, .. } if reason.contains("reset")), "{retry:?}");
        assert!(queue.pending(), "the job stays queued after a transport failure");
        assert_eq!(queue.expected(), None, "a failed answer does not advance the etag");
        assert_eq!(queue.poll(500), Step::Idle, "the retry waits its delay");
        assert_eq!(queue.poll(100 + RETRY_MS), Step::Send(Box::new(first.clone())), "the same job is sent again");

        // The cabinet takes it: the job is done and its etag is the next commit's precondition.
        let saved = queue.settle(&key, Verdict::of(200, br#"{"version":4,"etag":"etag-4"}"#), 1_200);
        let Settled::Saved { publication, version, answer } = saved else { panic!("the cabinet took the job") };
        assert_eq!(publication, first);
        assert_eq!(version, Some(4));
        assert!(answer.published());
        assert_eq!(answer.etag(), Some("etag-4"));
        assert!(!queue.pending());
        assert_eq!(queue.expected(), Some("etag-4"));
        assert!(queue.last_error().is_none());

        let next = save_job(5, b"later bytes");
        queue.submit(next).expect("a new save after the answer");
        let Step::Send(sent) = queue.poll(1_300) else { panic!("the next job is sent") };
        assert_eq!(sent.expected_version(), Some("etag-4"), "the next job names the etag it replaces");
        assert_eq!(sent.entry.etag.as_deref(), Some("etag-4"), "the precondition is the previous commit's Entry::etag");
    }

    /// A refusal or a conflict drops the job and never marks the drawing saved; the expected
    /// version stays where it was and the reason is what the page shows.
    #[test]
    fn a_refusal_or_conflict_leaves_the_job_unsaved_and_clears_it() {
        let mut queue = SaveQueue::with_expected("etag-7");
        let publication = save_job(8, b"edited");
        queue.submit(publication.clone()).expect("queued");
        let Step::Send(sent) = queue.poll(0) else { panic!("sent") };
        assert_eq!(sent.expected_version(), Some("etag-7"));
        let key = sent.identity();
        let conflict = queue.settle(&key, Verdict::of(409, br#"{"etag":"etag-9"}"#), 100);
        let Settled::Refused { answer, reason, .. } = conflict else { panic!("the cabinet conflicted") };
        assert!(answer.keeps_copy(), "the built bytes stay a copy for the user");
        assert!(!answer.published());
        assert!(reason.contains("etag-9"), "{reason}");
        assert!(!queue.pending(), "the same expected version cannot succeed until the copy is resolved");
        assert_eq!(queue.expected(), Some("etag-7"), "a conflict does not renumber the file");
        assert!(queue.last_error().is_some_and(|error| error.contains("etag-9")));

        let refused_publication = save_job(8, b"viewer edit");
        queue.submit(refused_publication).expect("a new save after the conflict");
        let Step::Send(sent) = queue.poll(200) else { panic!("sent") };
        let refused = queue.settle(&sent.identity(), Verdict::of(403, br#"{"error":"viewer"}"#), 300);
        let Settled::Refused { answer, reason, .. } = refused else { panic!("the cabinet refused") };
        assert!(!answer.published());
        assert!(!answer.keeps_copy());
        assert!(reason.contains("403"), "{reason}");
        assert!(!queue.pending());
        assert_eq!(queue.poll(400), Step::Idle, "a refusal is not retried");
    }

    #[test]
    fn a_second_save_while_one_waits_is_handed_back_unsaved() {
        let mut queue = SaveQueue::new();
        queue.submit(save_job(1, b"first")).expect("queued");
        assert_ne!(queue.poll(0), Step::Idle);
        let second = save_job(2, b"second");
        assert_eq!(queue.submit(second), Err(Box::new(save_job(2, b"second"))), "the waiting job is not replaced");
        assert_eq!(queue.pending_publication().map(|p| p.version), Some(1));
        assert_eq!(queue.settle("other:1:deadbeef", Verdict::Saved { version: Some(1), etag: "x".into() }, 100), Settled::Stale);
        assert!(queue.pending(), "an unrelated answer does not clear the waiting job");
    }
}
