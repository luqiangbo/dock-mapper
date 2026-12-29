pub mod animated_pin;
pub mod color_card;
pub mod d3d_effects;
pub mod dcomp_presenter;
pub mod file_card;
pub mod native_pin;
mod pin_archive;
pub mod pin_drag_out;
pub mod pin_effects;
pub mod pin_encode;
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
    ready: std::sync::Condvar,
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
            ready: Default::default(),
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
        self.create_inner(id, png, None, geometry, options, kind)
    }

    pub fn create_rgba(
        &self,
        id: String,
        image: image::RgbaImage,
        geometry: PinWindowGeometry,
        options: PinOptions,
    ) -> Result<(), String> {
        self.create_inner(
            id,
            Arc::from([]),
            Some(image),
            geometry,
            options,
            native_pin::PinKindData::Image,
        )
    }

    fn create_inner(
        &self,
        id: String,
        png: Arc<[u8]>,
        rgba: Option<image::RgbaImage>,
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
        {
            let mut runtime = self.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
            if runtime.data.contains_key(&id) {
                return Err("贴图 ID 已存在".into());
            }
            if runtime.order.len() >= native_pin::MAX_ACTIVE_PINS {
                return Err("贴图数量达到上限".into());
            }
            if rgba.is_some() && runtime.pending.len() >= 2 {
                return Err("贴图正在处理，请稍后重试".into());
            }
            runtime.pending.insert(id.clone());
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
        let result = if let Some(img) = rgba {
            let img = Arc::new(img);
            native_pin::create_with_rgba(
                self.clone(),
                id.clone(),
                img.clone(),
                geometry.x,
                geometry.y,
                geometry.width,
                geometry.height,
                options,
            )
            .and_then(|_| {
                let app = self.clone();
                let key = id.clone();
                pin_encode::try_submit_encode(move || {
                    let result = pin_encode::encode_rgba_to_png_fast(&img)
                        .and_then(|bytes| app.finish_create(&key, Some(Arc::from(bytes))));
                    if let Err(e) = result {
                        app.abort_create(&key, true);
                        app.events.report("pin", e);
                    }
                })
                .map_err(|e| {
                    if let Err(error) = native_pin::destroy(&id) {
                        self.events.report("pin", error);
                    }
                    e
                })
            })
        } else {
            native_pin::create_with_kind(
                self.clone(),
                id.clone(),
                png,
                geometry.x,
                geometry.y,
                geometry.width,
                geometry.height,
                options,
                kind,
            )
            .and_then(|_| self.finish_create(&id, None))
        };
        if result.is_err() {
            self.abort_create(&id, false);
        }
        result
    }

    fn abort_create(&self, id: &str, destroy: bool) {
        if destroy && let Err(e) = native_pin::destroy(id) {
            self.events.report("pin", e);
        }
        if let Ok(mut rt) = self.pin_runtime.lock() {
            rt.remove(id);
        }
        self.ready.notify_all();
    }

    fn finish_create(&self, id: &str, png: Option<Arc<[u8]>>) -> Result<(), String> {
        let mut rt = self.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
        if let Some(png) = png {
            native_pin::update_png(id.into(), png.clone())?;
            rt.data.insert(id.into(), png);
        }
        rt.pending.remove(id);
        drop(rt);
        self.ready.notify_all();
        pin_archive::schedule(self.clone());
        Ok(())
    }

    fn wait_ready(&self, id: &str) -> Result<(), String> {
        let rt = self.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
        let (rt, _) = self
            .ready
            .wait_timeout_while(rt, std::time::Duration::from_secs(10), |rt| {
                rt.pending.contains(id)
            })
            .map_err(|_| "贴图状态锁损坏")?;
        if rt.pending.contains(id) {
            return Err("等待贴图编码超时".into());
        }
        if !rt.data.contains_key(id) {
            return Err("贴图已关闭".into());
        }
        Ok(())
    }

    pub fn persist_one(&self, id: &str, closed: bool) -> Result<(), String> {
        self.wait_ready(id)?;
        let (x, y, width, height) = native_pin::get_geometry(id)?;
        let _serial = self.persistence.lock().map_err(|_| "贴图保存锁损坏")?;
        let snapshot = {
            let runtime = self.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
            if !closed && runtime.closing.contains(id) {
                return Ok(());
            }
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
        let ids = self
            .pin_runtime
            .lock()
            .map_err(|_| "贴图状态锁损坏")?
            .order
            .clone();
        for id in ids {
            if let Err(error) = self.persist_one(&id, false) {
                let runtime = self.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
                if runtime.data.contains_key(&id) && !runtime.closing.contains(&id) {
                    return Err(error);
                }
            }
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

#[cfg(test)]
mod stress {
    use super::*;

    #[derive(Default)]
    struct Archive(Mutex<Vec<(String, bool)>>);

    impl PinRepository for Archive {
        fn save(&self, s: PinSnapshot) -> Result<(), String> {
            let img = image::load_from_memory(&s.png).map_err(|e| e.to_string())?;
            assert_eq!(img.width(), s.base_width);
            assert_eq!(img.height(), s.base_height);
            self.0.lock().unwrap().push((s.id, s.closed));
            Ok(())
        }
        fn remove(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn image_path(&self, _: &str) -> Result<PathBuf, String> {
            Err("无文件".into())
        }
        fn groups(&self) -> Result<Vec<PinGroup>, String> {
            Ok(Vec::new())
        }
        fn assign_group(&self, _: &str, _: Option<&str>) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    #[ignore = "需先复制截图，仅读取剪贴板，在离屏原生窗口中验证贴图"]
    fn toolbar_copy_to_quick_pin() {
        verify_quick_pin(crate::capture::clipboard::read_current_clipboard().unwrap().unwrap());
    }

    fn verify_quick_pin(payload: crate::capture::clipboard::SystemClipboardPayload) {
        use crate::capture::clipboard::SystemClipboardPayload;
        let app = PinContext::new(EventBus::default(), Arc::new(Archive::default()));
        let SystemClipboardPayload::Image { width, height, rgba } = payload
        else {
            panic!("未读取到截图");
        };
        let id = "copy-test".to_string();
        let geom = PinWindowGeometry {
            x: -22000,
            y: -22000,
            width,
            height,
            scale: 1.0,
            sequence: 1,
        };
        app.create_rgba(
            id.clone(),
            image::RgbaImage::from_raw(width, height, rgba).unwrap(),
            geom,
            PinOptions::for_new_pin(),
        )
        .unwrap();
        assert!(native_pin::is_visible(&id).unwrap());
        let (_, _, w, h) = native_pin::get_geometry(&id).unwrap();
        assert_eq!((w, h), (width, height));
        pin_lifecycle::close_sync(&app, &id, false).unwrap();
        assert!(!native_pin::exists(&id));
    }

    #[test]
    #[ignore = "创建真实离屏 Win32 贴图窗口，需交互式 Windows 会话"]
    fn stress_rgba_pin_lifecycle() {
        verify_quick_pin(crate::capture::clipboard::synthetic_toolbar_copy());
        let repo = Arc::new(Archive::default());
        let app = PinContext::new(EventBus::default(), repo.clone());
        for i in 0..20 {
            let id = format!("cancel-{i}");
            native_pin::cancelled_create(app.clone(), id.clone());
            assert!(!native_pin::exists(&id));
        }
        for i in 0..101 {
            let (width, height) = if i == 100 { (3840, 2160) } else { (160, 90) };
            let geom = PinWindowGeometry {
                x: -22000,
                y: -22000,
                width,
                height,
                scale: 1.0,
                sequence: i,
            };
            let id = format!("test-{i}");
            let img = image::RgbaImage::from_pixel(width, height, image::Rgba([32, 64, 96, 255]));
            let start = std::time::Instant::now();
            app.create_rgba(id.clone(), img, geom, PinOptions::default())
                .unwrap();
            assert!(native_pin::is_visible(&id).unwrap());
            let visible = start.elapsed();
            assert_eq!(native_pin::get_geometry(&id).unwrap().2, width);
            if i % 10 == 0 {
                native_pin::set_visible(&id, false).unwrap();
                native_pin::set_visible(&id, true).unwrap();
            }
            pin_lifecycle::close_sync(&app, &id, false).unwrap();
            assert!(!native_pin::exists(&id));
            assert!(app.pin_runtime.lock().unwrap().data.is_empty());
            assert_eq!(repo.0.lock().unwrap().last(), Some(&(id, true)));
            if i == 100 {
                println!(
                    "4K visible={visible:?}, archived+closed={:?}",
                    start.elapsed()
                );
            }
        }
        assert!(native_pin::active_pin_ids().is_empty());
    }
}
