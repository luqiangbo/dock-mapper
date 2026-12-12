//! Main action and auxiliary history have independent success states.
pub(super) fn run_output(
    primary: impl FnOnce() -> Result<(), String>,
    history: impl FnOnce() -> Result<(), String>,
) -> Result<Option<String>, String> {
    primary()?;
    Ok(history().err())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn failed_primary_never_creates_history_and_partial_success_does_not_repeat_primary() {
        let primary_calls = Cell::new(0);
        let history_calls = Cell::new(0);
        let result = run_output(
            || Err("clipboard locked".into()),
            || {
                history_calls.set(history_calls.get() + 1);
                Ok(())
            },
        );
        assert_eq!(result, Err("clipboard locked".into()));
        assert_eq!(history_calls.get(), 0);
        let result = run_output(
            || {
                primary_calls.set(primary_calls.get() + 1);
                Ok(())
            },
            || {
                history_calls.set(history_calls.get() + 1);
                Err("disk full".into())
            },
        );
        assert_eq!(result, Ok(Some("disk full".into())));
        assert_eq!((primary_calls.get(), history_calls.get()), (1, 1));
    }
}
