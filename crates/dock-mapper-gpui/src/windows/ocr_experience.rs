//! Pure timing and side-effect policy for screenshot recognition.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RecognitionPurpose { Background, Explicit, Quick, Review }

impl RecognitionPurpose {
    pub fn deliver(self, copy: impl FnOnce() -> dock_mapper_core::ocr_delivery::OcrDelivery) -> Option<dock_mapper_core::ocr_delivery::OcrDelivery> {
        matches!(self, Self::Explicit | Self::Quick).then(copy)
    }
    pub fn translate(self, enabled: bool, forced: bool) -> bool {
        matches!(self, Self::Explicit | Self::Quick) && (enabled || forced)
    }
}

pub(super) struct AutomaticOcr<K> { key: Option<K>, due: Option<Instant> }
impl<K> Default for AutomaticOcr<K> {
    fn default() -> Self { Self { key: None, due: None } }
}
impl<K: PartialEq> AutomaticOcr<K> {
    pub fn observe(&mut self, key: Option<K>, now: Instant) {
        if self.key != key {
            self.due = key.as_ref().map(|_| now + Duration::from_millis(300));
            self.key = key;
        }
    }
    pub fn started(&mut self, key: K) { self.key = Some(key); self.due = None; }
    pub fn take_due(&mut self, now: Instant) -> bool {
        if self.due.is_some_and(|due| now >= due) { self.due = None; true } else { false }
    }
}
#[cfg(test)]
mod tests {
    use super::{AutomaticOcr, RecognitionPurpose};
    use std::{cell::Cell, time::{Duration, Instant}};

    #[test]
    fn latest_selection_is_debounced_and_completed_input_is_not_repeated() {
        let now = Instant::now();
        let mut state = AutomaticOcr::default();
        state.observe(Some(1), now);
        assert!(!state.take_due(now + Duration::from_millis(299)));
        state.observe(Some(2), now + Duration::from_millis(250));
        assert!(!state.take_due(now + Duration::from_millis(300)));
        assert!(state.take_due(now + Duration::from_millis(550)));
        state.observe(Some(2), now + Duration::from_secs(1));
        assert!(!state.take_due(now + Duration::from_secs(2)));
        state.observe(None, now);
        assert!(!state.take_due(now + Duration::from_secs(3)));
    }

    #[test]
    fn passive_and_review_results_never_copy_or_translate() {
        for purpose in [RecognitionPurpose::Background, RecognitionPurpose::Review] {
            let calls = Cell::new(0);
            assert!(purpose.deliver(|| { calls.set(calls.get()+1); Default::default() }).is_none());
            assert_eq!(calls.get(), 0);
            assert!(!purpose.translate(true, true));
        }
        for purpose in [RecognitionPurpose::Explicit, RecognitionPurpose::Quick] {
            let calls = Cell::new(0);
            assert!(purpose.deliver(|| { calls.set(calls.get()+1); Default::default() }).is_some());
            assert_eq!(calls.get(), 1);
            assert!(purpose.translate(true, false));
        }
    }

    #[test]
    fn cancellation_discards_deadline_and_explicit_work_reuses_same_input() {
        let now = Instant::now();
        let mut state = AutomaticOcr::default();
        state.observe(Some((1, 0)), now);
        state.observe(None, now + Duration::from_millis(200));
        assert!(!state.take_due(now + Duration::from_secs(1)));
        state.observe(Some((2, 0)), now);
        state.started((2, 0));
        assert!(!state.take_due(now + Duration::from_secs(1)));
        // Committed annotation edits change the content version and restart settling.
        state.observe(Some((2, 1)), now + Duration::from_secs(2));
        assert!(!state.take_due(now + Duration::from_millis(2299)));
        assert!(state.take_due(now + Duration::from_millis(2300)));
    }
}
