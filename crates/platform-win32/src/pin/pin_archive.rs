use super::*;
pub(super) fn schedule(app: PinContext) {
    app.revision.fetch_add(1, Ordering::AcqRel);
    if app.saving.swap(true, Ordering::AcqRel) {
        return;
    }
    crate::spawn(async move {
        loop {
            let revision = app.revision.load(Ordering::Acquire);
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            if let Err(error) = app.flush() {
                app.events.report("pin-persistence", error);
            }
            app.saving.store(false, Ordering::Release);
            if app.revision.load(Ordering::Acquire) == revision
                || app.saving.swap(true, Ordering::AcqRel)
            {
                break;
            }
        }
    });
}
