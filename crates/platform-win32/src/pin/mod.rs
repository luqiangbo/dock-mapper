pub mod animated_pin;
pub mod color_card;
pub mod d3d_effects;
pub mod dcomp_presenter;
pub mod file_card;
pub mod native_pin;
mod pin_archive;
pub mod pin_drag_out;
pub mod pin_effects;
pub mod pin_geometry;
pub mod pin_lifecycle;
pub mod pin_loupe;
pub mod pin_runtime;
pub mod pin_text_overlay;
pub mod pin_viewport;
pub mod text_card;
pub mod window_pip;
use crate::events::{AppEvent, EventBus, PinEvent};
use pin_geometry::{PinGeometryRuntime, PinWindowGeometry};
use pin_runtime::{PinOptions, PinRuntimeState};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
#[derive(Debug, Clone)]
pub struct PinGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub member_pin_ids: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct PinSnapshot {
    pub id: String,
    pub png: Arc<[u8]>,
    pub geometry: PinWindowGeometry,
    pub options: PinOptions,
    pub closed: bool,
    pub base_width: u32,
    pub base_height: u32,
}
/// Implemented by the composition layer using storage; platform never imports SQLite.
pub trait PinRepository: Send + Sync {
    fn save(&self, snapshot: PinSnapshot) -> Result<(), String>;
    fn remove(&self, id: &str) -> Result<(), String>;
    /// Return an existing PNG export, materializing the persisted blob if necessary.
    fn image_path(&self, id: &str) -> Result<PathBuf, String>;
    fn groups(&self) -> Result<Vec<PinGroup>, String>;
    fn assign_group(&self, id: &str, group: Option<&str>) -> Result<(), String>;
}
pub struct PinServices {
    pub(super) pin_runtime: Mutex<PinRuntimeState>,
    pub events: EventBus,
    pub repository: Arc<dyn PinRepository>,
    revision: AtomicU64,
    saving: AtomicBool,
    pub(super) persistence: Mutex<()>,
}
#[derive(Clone)]
pub struct PinContext(Arc<PinServices>);
impl std::ops::Deref for PinContext {
    type Target = PinServices;
    fn deref(&self) -> &PinServices {
        &self.0
    }
}
impl PinContext {
    pub fn new(events: EventBus, repository: Arc<dyn PinRepository>) -> Self {
        Self(Arc::new(PinServices {
            pin_runtime: Mutex::new(Default::default()),
            events,
            repository,
            revision: AtomicU64::new(0),
            saving: AtomicBool::new(false),
            persistence: Mutex::new(()),
        }))
    }
    pub fn create(
        &self,
        id: String,
        png: Arc<[u8]>,
        geometry: PinWindowGeometry,
        options: PinOptions,
    ) -> Result<(), String> {
        self.create_with_kind(id, png, geometry, options, native_pin::PinKindData::Image)
    }

    pub fn create_with_kind(
        &self,
        id: String,
        png: Arc<[u8]>,
        geometry: PinWindowGeometry,
        options: PinOptions,
        kind: native_pin::PinKindData,
    ) -> Result<(), String> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("贴图 ID 无效".into());
        }
        let _serial = self.persistence.lock().map_err(|_| "贴图保存锁损坏")?;
        {
            let mut runtime = self.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
            if runtime.data.contains_key(&id) {
                return Err("贴图 ID 已存在".into());
            }
            if runtime.order.len() >= native_pin::MAX_ACTIVE_PINS {
                return Err("贴图数量达到上限".into());
            }
            runtime.reserve(id.clone(), png.clone(), 0);
            runtime.options.insert(id.clone(), options);
            runtime.geometries.insert(
                id.clone(),
                PinGeometryRuntime {
                    base_width: geometry.width,
                    base_height: geometry.height,
                    sequence: geometry.sequence,
                },
            );
        }
        if let Err(error) = native_pin::create_with_kind(
            self.clone(),
            id.clone(),
            png,
            geometry.x,
            geometry.y,
            geometry.width,
            geometry.height,
            options,
            kind,
        ) {
            self.pin_runtime
                .lock()
                .map_err(|_| "贴图状态锁损坏")?
                .remove(&id);
            return Err(error);
        }
        pin_archive::schedule(self.clone());
        Ok(())
    }
    pub fn persist_one(&self, id: &str, closed: bool) -> Result<(), String> {
        let _serial = self.persistence.lock().map_err(|_| "贴图保存锁损坏")?;
        self.persist_one_locked(id, closed)
    }
    pub(super) fn persist_one_locked(&self, id: &str, closed: bool) -> Result<(), String> {
        let (x, y, width, height) = native_pin::get_geometry(id)?;
        let snapshot = {
            let runtime = self.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
            let base = runtime.geometries.get(id).ok_or("贴图基础尺寸不存在")?;
            PinSnapshot {
                base_width: base.base_width,
                base_height: base.base_height,
                id: id.into(),
                png: runtime.data.get(id).ok_or("贴图数据不存在")?.clone(),
                options: *runtime.options.get(id).ok_or("贴图选项不存在")?,
                closed,
                geometry: PinWindowGeometry {
                    x,
                    y,
                    width,
                    height,
                    scale: width as f64 / base.base_width.max(1) as f64,
                    sequence: base.sequence,
                },
            }
        };
        self.repository.save(snapshot)
    }
    pub fn flush(&self) -> Result<(), String> {
        let _serial = self.persistence.lock().map_err(|_| "贴图保存锁损坏")?;
        let ids = self
            .pin_runtime
            .lock()
            .map_err(|_| "贴图状态锁损坏")?
            .order
            .clone();
        for id in ids {
            self.persist_one_locked(&id, false)?;
        }
        Ok(())
    }
    pub fn close_all(&self) -> Result<(), String> {
        let ids = self
            .pin_runtime
            .lock()
            .map_err(|_| "贴图状态锁损坏")?
            .order
            .clone();
        for id in ids {
            pin_lifecycle::close_sync(self, &id, false)?;
        }
        Ok(())
    }
    pub fn notify_error(&self, error: String) -> Result<(), String> {
        self.events.report("pin", error);
        Ok(())
    }
}
