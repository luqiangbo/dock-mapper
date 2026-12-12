//! Request ownership is per source, never a service-wide "latest request".
use std::{
    collections::HashMap,
    future::Future,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tokio::sync::watch;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub fn session_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum OcrSource {
    Screenshot(u64),
    History(String),
    Pin { id: String, instance: u64 },
    Other(u64),
    Translation(u64),
}

struct TaskState {
    current: AtomicBool,
    cancelled: watch::Sender<bool>,
}
impl TaskState {
    fn cancel(&self) {
        self.current.store(false, Ordering::Release);
        self.cancelled.send_replace(true);
    }
}

#[derive(Clone)]
pub struct TaskToken {
    pub id: u64,
    pub source: OcrSource,
    pub version: u64,
    state: Arc<TaskState>,
}
impl TaskToken {
    pub fn is_current(&self) -> bool {
        self.state.current.load(Ordering::Acquire)
    }
    pub fn cancel(&self) {
        self.state.cancel();
    }
    /// Dropping the provider/receiver future stops further work, but cannot recall
    /// text already sent or interrupt a synchronous ONNX inference in progress.
    pub async fn run<T>(
        &self,
        future: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        let mut cancelled = self.state.cancelled.subscribe();
        if !self.is_current() {
            return Err("任务已取消或被同来源新请求替代".into());
        }
        tokio::select! {
            biased;
            _=cancelled.changed()=>Err("任务已取消或被同来源新请求替代".into()),
            result=future=>if self.is_current() {result} else {Err("任务已取消或被同来源新请求替代".into())},
        }
    }
}

pub struct TaskOwner {
    token: TaskToken,
}
impl TaskOwner {
    pub fn token(&self) -> TaskToken {
        self.token.clone()
    }
}
impl Drop for TaskOwner {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

#[derive(Default)]
pub struct TaskRegistry {
    latest: Mutex<HashMap<OcrSource, Weak<TaskState>>>,
}
impl TaskRegistry {
    pub fn request(&self, source: OcrSource, version: u64) -> TaskOwner {
        let (cancelled, _) = watch::channel(false);
        let state = Arc::new(TaskState {
            current: AtomicBool::new(true),
            cancelled,
        });
        let mut latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        latest.retain(|_, v| v.strong_count() > 0);
        if let Some(old) = latest
            .insert(source.clone(), Arc::downgrade(&state))
            .and_then(|v| v.upgrade())
        {
            old.cancel();
        }
        TaskOwner {
            token: TaskToken {
                id: session_id(),
                source,
                version,
                state,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_same_source_is_replaced_and_old_owner_cannot_cancel_new_request() {
        let registry = TaskRegistry::default();
        let a = registry.request(OcrSource::Screenshot(1), 1);
        let b = registry.request(
            OcrSource::Pin {
                id: "pin-1".into(),
                instance: 2,
            },
            1,
        );
        let c = registry.request(OcrSource::History("history-1".into()), 1);
        let a2 = registry.request(OcrSource::Screenshot(1), 2);
        assert!(!a.token().is_current());
        drop(a);
        assert!(a2.token().is_current() && b.token().is_current() && c.token().is_current());
        let b_token = b.token();
        drop(b);
        assert!(!b_token.is_current());
        assert!(a2.token().is_current() && c.token().is_current());
    }
    #[test]
    fn cancelling_a_pending_future_releases_its_resources() {
        struct Guard(Arc<AtomicBool>);
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let released = dropped.clone();
        let owner = TaskRegistry::default().request(OcrSource::Translation(7), 1);
        let token = owner.token();
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(token.run(async move {
                let _guard = Guard(released);
                drop(owner);
                std::future::pending::<Result<(), String>>().await
            }));
        assert!(result.is_err());
        assert!(dropped.load(Ordering::Acquire));
    }
    #[test]
    fn cancellation_drops_async_work_and_never_returns_a_stale_success() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let owner = TaskRegistry::default().request(OcrSource::Translation(1), 1);
        let token = owner.token();
        let result = rt.block_on(token.run(async {
            drop(owner);
            Ok(42)
        }));
        assert!(result.is_err());
        let owner = TaskRegistry::default().request(OcrSource::Other(2), 1);
        let token = owner.token();
        drop(owner);
        assert!(
            rt.block_on(token.run::<()>(async { panic!("cancelled work must not execute") }))
                .is_err()
        );
    }
}
