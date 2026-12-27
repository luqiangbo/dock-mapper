pub mod ball;
mod camera;
mod damping;
pub mod engine;
mod gpu;
pub mod guard;
mod mesh_gpu;
mod model;
pub mod motion;
mod native;
pub mod preview;
mod rig;
mod spring_bone;
mod stepping;
mod track;

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub enabled: bool,
    pub size: u16,
    pub replace_pointer: bool,
    pub weather: u8,
    pub hide_on_capture: bool,
    pub pet_zone_percent: u16,
}
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub running: bool,
    pub paused: Vec<String>,
    pub action: String,
    pub error: Option<String>,
}
enum Command {
    Apply(Spec, mpsc::Sender<Result<(), String>>),
    Suspend(u64, String, mpsc::Sender<Result<(), String>>),
    Resume(u64),
}
struct Inner {
    tx: mpsc::Sender<Command>,
    thread_id: u32,
    status: Arc<Mutex<Status>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        // The sender is dropped after this callback. Wake the message loop to observe disconnect.
        native::wake(self.thread_id);
    }
}
#[derive(Clone)]
pub struct DesktopPet(Arc<Inner>);
pub struct Suspension {
    runtime: Option<DesktopPet>,
    id: u64,
}
impl Drop for Suspension {
    fn drop(&mut self) {
        let Some(runtime) = &self.runtime else {
            return;
        };
        if let Err(e) = runtime.0.tx.send(Command::Resume(self.id)) {
            tracing::warn!("恢复桌宠模块失败：{e}");
        }
        native::wake(runtime.0.thread_id);
    }
}
impl Suspension {
    /// Native initialization never succeeded, so no overlay or pointer needs suspension.
    pub fn inactive() -> Self {
        Self {
            runtime: None,
            id: 0,
        }
    }
}
impl DesktopPet {
    pub fn start(resource_dir: PathBuf) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        std::thread::Builder::new()
            .name("desktop-pet".into())
            .spawn(move || native::run(rx, ready_tx, shared, resource_dir))
            .map_err(|e| e.to_string())?;
        let thread_id = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|e| format!("启动桌宠模块失败：{e}"))??;
        Ok(Self(Arc::new(Inner {
            tx,
            thread_id,
            status,
        })))
    }
    pub fn status(&self) -> Status {
        self.0
            .status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| Status {
                error: Some("桌宠状态锁损坏".into()),
                ..Default::default()
            })
    }
    pub fn apply(&self, spec: Spec) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.0
            .tx
            .send(Command::Apply(spec, tx))
            .map_err(|e| e.to_string())?;
        native::wake(self.0.thread_id);
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|e| format!("应用桌宠配置超时：{e}"))?
    }
    pub fn suspend(&self, reason: &str) -> Result<Suspension, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.0
            .tx
            .send(Command::Suspend(id, reason.into(), tx))
            .map_err(|e| e.to_string())?;
        native::wake(self.0.thread_id);
        // Hold a token before waiting: a timed-out request must still be released.
        let token = Suspension {
            runtime: Some(self.clone()),
            id,
        };
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())??;
        Ok(token)
    }
}
#[derive(Default)]
struct Pauses(BTreeMap<u64, String>);
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_pause_reasons_survive_out_of_order_completion() {
        let mut p = Pauses::default();
        p.0.insert(1, "capture".into());
        p.0.insert(2, "record".into());
        p.0.remove(&1);
        assert_eq!(p.0.values().next().unwrap(), "record");
        p.0.remove(&2);
        assert!(p.0.is_empty());
    }
}
