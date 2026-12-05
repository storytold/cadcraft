//! What a host shares with a file read running on another thread (#3830): a flag that asks the
//! read to stop, and how far it has got. Readers check the flag between pieces of work and return
//! early when it is set; the host shows the stage and, where the stage has one, the fraction done.
//! Clones share the same flag and progress.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The stages of a read, in the order a read goes through them. A stage only moves forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReadStage {
    /// Not started yet.
    Starting,
    /// The file's bytes are being read; the fraction is bytes read of the file's length.
    ReadingFile,
    /// A DWG is being converted (in the DWG worker); no fraction.
    ConvertingDwg,
    /// The DXF text is being split into groups; no fraction.
    ParsingDxf,
    /// The DXF's block and entity records are being read; the fraction is records read.
    ReadingRecords,
    /// The records are being put together into the drawing; no fraction.
    Finishing,
}

impl ReadStage {
    const ALL: [ReadStage; 6] = [
        ReadStage::Starting,
        ReadStage::ReadingFile,
        ReadStage::ConvertingDwg,
        ReadStage::ParsingDxf,
        ReadStage::ReadingRecords,
        ReadStage::Finishing,
    ];

    /// Whether this stage reports a fraction.
    pub fn has_fraction(self) -> bool {
        matches!(self, ReadStage::ReadingFile | ReadStage::ReadingRecords)
    }
}

/// One thousand per mille: the whole of a stage.
const WHOLE: u32 = 1000;

/// The cancel flag and progress of one read. `Default` is a read nobody watches or cancels.
#[derive(Clone, Debug, Default)]
pub struct ReadControl {
    cancel: Arc<AtomicBool>,
    /// The stage in the high 16 bits and the per mille done within it in the low 16, so one
    /// `fetch_max` keeps the two moving forward together.
    progress: Arc<AtomicU32>,
}

impl ReadControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the read to stop. It stops at its next check and returns an error saying so.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::cancel`] was called.
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Enter `stage` (a stage the read has passed is ignored).
    pub fn stage(&self, stage: ReadStage) {
        self.report(stage, 0, 0);
    }

    /// `done` of `total` in `stage`. Progress never goes back: an earlier stage, or less done in
    /// the same stage, is ignored. A `total` of zero reports the stage without a fraction.
    pub fn report(&self, stage: ReadStage, done: u64, total: u64) {
        let per_mille = if total == 0 { 0 } else { (u128::from(done.min(total)) * u128::from(WHOLE) / u128::from(total)) as u32 };
        self.progress.fetch_max(((stage as u32) << 16) | per_mille, Ordering::Relaxed);
    }

    /// The stage reached, and the fraction done within it (0.0 to 1.0) for a stage that has one.
    pub fn progress(&self) -> (ReadStage, Option<f32>) {
        let v = self.progress.load(Ordering::Relaxed);
        let stage = ReadStage::ALL.get((v >> 16) as usize).copied().unwrap_or(ReadStage::Finishing);
        let fraction = stage.has_fraction().then(|| (v & 0xFFFF).min(WHOLE) as f32 / WHOLE as f32);
        (stage, fraction)
    }
}

#[cfg(test)]
mod tests {
    use super::{ReadControl, ReadStage};

    #[test]
    fn a_new_control_is_not_cancelled_and_has_not_started() {
        let c = ReadControl::new();
        assert!(!c.cancelled());
        assert_eq!(c.progress(), (ReadStage::Starting, None));
    }

    #[test]
    fn cancel_is_seen_by_every_clone() {
        let c = ReadControl::new();
        let reader = c.clone();
        c.cancel();
        assert!(reader.cancelled());
    }

    #[test]
    fn progress_reports_the_fraction_of_stages_that_have_one() {
        let c = ReadControl::new();
        c.report(ReadStage::ReadingFile, 1, 4);
        assert_eq!(c.progress(), (ReadStage::ReadingFile, Some(0.25)));
        c.stage(ReadStage::ConvertingDwg);
        assert_eq!(c.progress(), (ReadStage::ConvertingDwg, None));
        c.report(ReadStage::ReadingRecords, 3, 4);
        assert_eq!(c.progress(), (ReadStage::ReadingRecords, Some(0.75)));
        // More done than the total, or a total of zero, never reads past the whole or panics.
        c.report(ReadStage::ReadingRecords, 9, 4);
        assert_eq!(c.progress(), (ReadStage::ReadingRecords, Some(1.0)));
        c.report(ReadStage::Finishing, 0, 0);
        assert_eq!(c.progress(), (ReadStage::Finishing, None));
    }

    #[test]
    fn progress_never_goes_back() {
        let c = ReadControl::new();
        c.report(ReadStage::ReadingRecords, 1, 2);
        c.report(ReadStage::ReadingRecords, 1, 4);
        assert_eq!(c.progress(), (ReadStage::ReadingRecords, Some(0.5)), "less done in the same stage is ignored");
        c.report(ReadStage::ReadingFile, 4, 4);
        assert_eq!(c.progress(), (ReadStage::ReadingRecords, Some(0.5)), "an earlier stage is ignored");
        c.report(ReadStage::ReadingRecords, u64::MAX, u64::MAX);
        assert_eq!(c.progress(), (ReadStage::ReadingRecords, Some(1.0)), "the largest counts don't overflow");
    }
}
