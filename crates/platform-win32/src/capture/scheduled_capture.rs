use crate::events::{AppEvent, EventBus};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

#[derive(Default)]
pub struct ScheduledCapture {
    generation: Arc<AtomicU64>,
}
impl ScheduledCapture {
    pub fn cancel(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
    pub fn schedule(&self, delay: Duration, events: EventBus) -> Result<(), String> {
        if delay > Duration::from_secs(60) {
            return Err("截图延迟不能超过 60 秒".into());
        }
        let request = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let current = self.generation.clone();
        crate::spawn(async move {
            tokio::time::sleep(delay).await;
            if current.load(Ordering::Acquire) == request {
                events.send(AppEvent::HotkeyScreenshot);
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cancellation_and_reschedule_discard_stale_capture() {
        let service = ScheduledCapture::default();
        let events = EventBus::default();
        let mut rx = events.subscribe();
        service
            .schedule(Duration::from_millis(20), events.clone())
            .unwrap();
        service.cancel();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(rx.try_recv().is_err());
        service.schedule(Duration::ZERO, events).unwrap();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), rx.recv())
                .await
                .unwrap()
                .unwrap(),
            AppEvent::HotkeyScreenshot
        ));
    }
}
