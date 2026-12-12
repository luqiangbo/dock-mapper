//! A creation receipt owns the new window until the caller accepts it.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tokio::sync::oneshot;

pub struct PinRequestControl(Arc<AtomicBool>);
impl Drop for PinRequestControl {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub struct PinCreated {
    id: String,
    cleanup: Option<Box<dyn FnOnce(String) + Send>>,
    commit: Option<Box<dyn FnOnce(String) + Send>>,
}
impl PinCreated {
    pub(crate) fn new(id: String, cleanup: impl FnOnce(String) + Send + 'static) -> Self {
        Self {
            id,
            cleanup: Some(Box::new(cleanup)),
            commit: None,
        }
    }
    pub(crate) fn on_accept(mut self, commit: impl FnOnce(String) + Send + 'static) -> Self {
        self.commit = Some(Box::new(commit));
        self
    }
    pub fn accept(mut self) -> String {
        if let Some(commit) = self.commit.take() {
            commit(self.id.clone());
        }
        self.cleanup = None;
        self.id.clone()
    }
}
impl Drop for PinCreated {
    fn drop(&mut self) {
        if let Some(cleanup) = self.cleanup.take() {
            cleanup(self.id.clone());
        }
    }
}

#[derive(Clone)]
pub struct PinReply {
    cancelled: Arc<AtomicBool>,
    dispatched: Arc<AtomicBool>,
    sender: Arc<Mutex<Option<oneshot::Sender<Result<PinCreated, String>>>>>,
}
impl PinReply {
    fn finish(&self, result: Result<PinCreated, String>) {
        if let Some(tx) = self.sender.lock().ok().and_then(|mut tx| tx.take()) {
            let _ = tx.send(result);
        }
    }
    pub(crate) fn abort(&self, error: String) {
        self.cancelled.store(true, Ordering::Release);
        self.finish(Err(error));
    }
}
pub type PinReceiver = oneshot::Receiver<Result<PinCreated, String>>;

pub(crate) fn request() -> (PinRequestControl, PinReceiver, PinReply) {
    let cancelled = Arc::new(AtomicBool::new(false));
    let (tx, rx) = oneshot::channel();
    (
        PinRequestControl(cancelled.clone()),
        rx,
        PinReply {
            cancelled,
            dispatched: Arc::new(AtomicBool::new(false)),
            sender: Arc::new(Mutex::new(Some(tx))),
        },
    )
}

pub(crate) fn deliver(reply: PinReply, open: impl FnOnce() -> Result<PinCreated, String>) {
    if reply.dispatched.swap(true, Ordering::AcqRel) {
        return;
    }
    let result = if reply.cancelled.load(Ordering::Acquire) {
        Err("贴图创建已取消".into())
    } else {
        open().and_then(|created| {
            if reply.cancelled.load(Ordering::Acquire) {
                drop(created);
                Err("贴图创建已取消".into())
            } else {
                Ok(created)
            }
        })
    };
    // A dropped receiver drops an unaccepted receipt, disposing only this pin.
    reply.finish(result);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    fn receipt(closed: Arc<Mutex<Vec<String>>>) -> PinCreated {
        PinCreated::new("pin-test".into(), move |id| closed.lock().unwrap().push(id))
    }
    #[test]
    fn cancelled_before_dispatch_never_creates_a_window() {
        let (control, mut rx, reply) = request();
        drop(control);
        deliver(reply, || panic!("cancelled request must not create"));
        assert!(rx.try_recv().unwrap().is_err());
    }
    #[test]
    fn accepted_receipt_keeps_window_and_failure_is_delivered() {
        let closed = Arc::new(Mutex::new(Vec::new()));
        let accepted = Arc::new(Mutex::new(Vec::new()));
        let (_control, mut rx, reply) = request();
        let commit = accepted.clone();
        deliver(reply, || {
            Ok(receipt(closed.clone()).on_accept(move |id| commit.lock().unwrap().push(id)))
        });
        assert_eq!(rx.try_recv().unwrap().unwrap().accept(), "pin-test");
        assert!(closed.lock().unwrap().is_empty());
        assert_eq!(*accepted.lock().unwrap(), vec!["pin-test"]);
        let (_control, mut rx, reply) = request();
        deliver(reply, || Err("first frame failed".into()));
        assert!(matches!(rx.try_recv().unwrap(), Err(e) if e == "first frame failed"));
    }
    #[test]
    fn cancellation_during_creation_and_late_receiver_drop_dispose_once() {
        let closed = Arc::new(Mutex::new(Vec::new()));
        let (control, mut rx, reply) = request();
        deliver(reply, || {
            drop(control);
            Ok(receipt(closed.clone()))
        });
        assert!(rx.try_recv().unwrap().is_err());
        let (_control, rx, reply) = request();
        drop(rx);
        deliver(reply, || Ok(receipt(closed.clone())));
        assert_eq!(*closed.lock().unwrap(), vec!["pin-test", "pin-test"]);
    }
    #[test]
    fn notification_failure_and_duplicate_dispatch_cannot_create_extra_windows() {
        let (_control, mut rx, reply) = request();
        reply.abort("PostMessage failed".into());
        assert!(matches!(rx.try_recv().unwrap(),Err(e) if e == "PostMessage failed"));
        deliver(reply, || panic!("a late queued command must be cancelled"));
        let closed = Arc::new(Mutex::new(Vec::new()));
        let (_control, mut rx, reply) = request();
        deliver(reply.clone(), || Ok(receipt(closed.clone())));
        deliver(reply, || panic!("dispatch must be idempotent"));
        drop(rx.try_recv().unwrap().unwrap());
        assert_eq!(*closed.lock().unwrap(), vec!["pin-test"]);
    }
}
