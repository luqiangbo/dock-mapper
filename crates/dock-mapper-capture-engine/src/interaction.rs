//! Adapted from FigCraft engine/src/session/undo.rs at
//! 49f67aea67f2126983fb59cdf5a4783621e7ba9e (MIT OR Apache-2.0).
//! Keeps snapshot-based preview/commit/cancel; replaces multi-document, collaboration,
//! style normalization and command dispatch with a caller-owned document type.
//! Local adaptation lines are not automatically counted as upstream reuse.

#[derive(Clone, Debug)]
pub struct Interaction<T> {
    before: T,
}

pub struct Outcome<T> {
    pub value: T,
    pub undo: Option<T>,
    pub changed: bool,
}

impl<T: Clone + PartialEq> Interaction<T> {
    pub fn begin(value: &T) -> Self {
        Self { before: value.clone() }
    }

    /// Reapply each preview to the gesture's original snapshot. Failed edits never
    /// modify the caller's current document or the original snapshot.
    pub fn preview<E>(&self, edit: impl FnOnce(&mut T) -> Result<(), E>) -> Result<T, E> {
        let mut draft = self.before.clone();
        edit(&mut draft)?;
        Ok(draft)
    }

    pub fn finish(self, current: T, commit: bool) -> Outcome<T> {
        let changed = self.before != current;
        if commit && changed {
            Outcome { value: current, undo: Some(self.before), changed }
        } else {
            Outcome { value: self.before, undo: None, changed }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Interaction;

    #[test]
    fn previews_use_start_snapshot_and_failures_preserve_it() {
        let gesture = Interaction::begin(&vec![10]);
        let first = gesture.preview::<()>(|v| { v[0] += 5; Ok(()) }).unwrap();
        let second = gesture.preview::<()>(|v| { v[0] += 8; Ok(()) }).unwrap();
        assert_eq!(first, [15]);
        assert_eq!(second, [18]);
        assert!(gesture.preview(|v| { v[0] = 999; Err("failed") }).is_err());
        let cancelled = gesture.finish(second, false);
        assert_eq!(cancelled.value, [10]);
        assert!(cancelled.undo.is_none());
    }

    #[test]
    fn changed_commit_returns_one_history_baseline_and_noop_returns_none() {
        let outcome = Interaction::begin(&10).finish(18, true);
        assert_eq!(outcome.value, 18);
        assert_eq!(outcome.undo, Some(10));
        let noop = Interaction::begin(&10).finish(10, true);
        assert!(!noop.changed);
        assert_eq!(noop.undo, None);
    }
}
