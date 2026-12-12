//! Native Win32 frameless layered pin windows (zero WebView2 overhead).
//!
//! All pin windows share a single dedicated Win32 message-loop thread, keeping
//! memory strictly proportional to displayed bitmaps instead of spawning a
//! 60–120 MB WebView2 per pin.
//!
//! Features:
//! - Crisp Direct2D hover toolbar (7 actions: Thumbnail / Opacity / Lock / Passthrough / Copy / OCR / Close)
//! - Right-click native context menu (Copy / Save As / OCR / Rotate 90° / Flip H / Flip V / Reset / Restore Closed / Close)
//! - Mouse wheel zoom (0.2x–4.0x) and Ctrl+Wheel smooth opacity (30%–100%)
//! - Double-click thumbnail collapse/restore, drag-to-move (respects Lock), in-pin toast notifications
//! - Closed pin archive (up to 10) for instant restoration

use crate::d2d_layered::{weight_medium, weight_semibold, D2dContext, LayeredSurface};
use crate::pin_request::{self, PinCreated, PinReceiver, PinReply, PinRequestControl};
use crate::pin_store::{self, PersistedPinEntry, PinStore, PinTransform, WorkArea};
use dock_mapper_core::{screenshot::clipboard as shot_clipboard, AppContext};
use image::{ImageEncoder, RgbaImage};
use dock_mapper_core::screenshot::live_capture::{LiveSession,SourceRegion};
use std::sync::Weak;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_ESCAPE, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, KillTimer,
    PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, GWL_EXSTYLE, HWND_TOPMOST, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER, WM_DISPLAYCHANGE, WM_DPICHANGED, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_PIN_CMD: u32 = WM_APP + 40;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const TOAST_TIMER_ID: usize = 9;
const TOOLBAR_HEIGHT: f32 = 34.0;
const MAX_CLOSED_ARCHIVE: usize = 10;

static NEXT_PIN_INSTANCE: AtomicU64 = AtomicU64::new(1);
static PIN_STORE: OnceLock<Mutex<PinStore>> = OnceLock::new();
static PIN_STATUS: OnceLock<Mutex<PinRuntimeStatus>> = OnceLock::new();

#[derive(Clone, Debug, Default)]
pub struct PinRuntimeStatus {
    pub open_ids: Vec<String>,
    pub message: String,
    pub errors: Vec<String>,
    pub ocr_results: Vec<(String,String)>,
    pub live_pins: Vec<LivePinStatus>,
}

#[derive(Clone,Debug)]
pub struct LivePinStatus {pub id:String,pub source:SourceRegion,pub message:String,pub running:bool,pub frames:u64,pub replaced:u64}
static LIVE_SESSION:OnceLock<Mutex<Weak<LiveSession>>>=OnceLock::new();
fn invalidate_live_display() {
    if let Some(session) = LIVE_SESSION
        .get()
        .and_then(|s| s.lock().ok())
        .and_then(|s| s.upgrade())
    {
        session
            .invalidate("显示器或DPI变化，实时源已失效；请转静态或关闭后重新框选，不自动跨源恢复");
    }
}
fn pause_live_geometry() {
    if let Some(session) = LIVE_SESSION
        .get()
        .and_then(|s| s.lock().ok())
        .and_then(|s| s.upgrade())
    {
        session.pause("贴图位置/尺寸发生变化，实时采集已暂停；移出源区域后手动启动");
    }
}
struct LivePin {session:Arc<LiveSession>}
impl Drop for LivePin {
    fn drop(&mut self) {
        self.session.close();
        let session = self.session.clone();
        if let Some(ctx) = APP_CTX.get() {
            ctx.tokio_rt.spawn_blocking(move || {
                session.wait_for_worker();
                tracing::info!(target:"dock_mapper::capture","Live region capture worker joined");
            });
        }
    }
}
fn source_area(source: SourceRegion) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = crate::d2d_layered::monitor_work_area_at(source.x, source.y);
    (x, y, x.saturating_add(w as i32), y.saturating_add(h as i32))
}
fn live_safe(pins: &HashMap<isize, PinWindow>, source: SourceRegion) -> Result<(), String> {
    if !source.contained(source_area(source)) {
        return Err("源区域已不在同一显示器工作区内，请重新选择；不跟随窗口或显示器变化".into());
    }
    for pin in pins.values().filter(|p| p.visible) {
        let (w, h) = pin.display_size();
        if source.intersects(pin.x, pin.y, w, h) {
            return Err("源区域与自有贴图重叠，已暂停以避免递归；请移动贴图并手动启动".into());
        }
    }
    Ok(())
}
/// Physical placement with no overlap; no display-affinity capability is assumed.
fn live_placement(
    source: SourceRegion,
    frame_w: u32,
    frame_h: u32,
    area: (i32, i32, i32, i32),
) -> Result<(i32, i32, f32), String> {
    let scale = 1_f32
        .min(360. / frame_w as f32)
        .min(240. / frame_h as f32)
        .max(64. / frame_w.min(frame_h).max(1) as f32)
        .min(1.);
    let (w, h) = pin_store::display_size(frame_w, frame_h, scale, false);
    let right = i64::from(source.x) + i64::from(source.width);
    let bottom = i64::from(source.y) + i64::from(source.height);
    for (x, y) in [
        (right + 12, i64::from(source.y)),
        (i64::from(source.x) - i64::from(w) - 12, i64::from(source.y)),
        (i64::from(source.x), bottom + 12),
        (i64::from(source.x), i64::from(source.y) - i64::from(h) - 12),
    ] {
        if x >= i64::from(area.0)
            && y >= i64::from(area.1)
            && x + i64::from(w) <= i64::from(area.2)
            && y + i64::from(h) <= i64::from(area.3)
        {
            let (x, y) = (x as i32, y as i32);
            if !source.intersects(x, y, w, h) {
                return Ok((x, y, scale));
            }
        }
    }
    Err("无法把实时贴图放在源区域之外；请缩小或移动选区".into())
}
pub fn toggle_live_pin(id: String) -> Result<(), String> {
    send_cmd(PinCmd::ControlLive {
        id,
        make_static: false,
    })
}
pub fn make_live_pin_static(id: String) -> Result<(), String> {
    send_cmd(PinCmd::ControlLive {
        id,
        make_static: true,
    })
}
fn refresh_live(mgr: &mut PinManager) {
    let ids = mgr
        .pins
        .iter()
        .filter_map(|(key, p)| p.live.as_ref().map(|live| (*key, live.session.clone())))
        .collect::<Vec<_>>();
    for (key, session) in ids {
        let visible = mgr
            .pins
            .get(&key)
            .is_some_and(|p| p.visible && !p.awaiting_accept);
        session.set_visible(visible);
        if !visible {
            continue;
        }
        let safe = live_safe(&mgr.pins, session.source());
        if let Err(error) = &safe {
            if session.status().running {
                session.pause(error.clone());
            }
        }
        let frame = if safe.is_ok() {
            session.take_latest()
        } else {
            None
        };
        if let Some(pin) = mgr.pins.get_mut(&key) {
            if let Some(frame) = frame {
                if frame.session_id != session.status().session_id {
                    continue;
                }
                pin.invalidate_ocr();
                let next = frame.image.into_raw();
                let previous = std::mem::replace(&mut pin.rgba, next);
                let previous_base = std::mem::replace(&mut pin.base_rgba, pin.rgba.clone());
                if !paint_pin(pin, &mgr.d2d) {
                    pin.rgba = previous;
                    pin.base_rgba = previous_base;
                    session.pause("实时帧绘制失败，已暂停并隐藏；可在管理页转静态或关闭");
                    pin.visible = false;
                    unsafe {
                        let _ = ShowWindow(pin.hwnd, SW_HIDE);
                    }
                    report(
                        "实时帧绘制失败，已暂停并隐藏；管理页可转静态或关闭".into(),
                        true,
                    );
                }
            }
            let message = session.status().status;
            if pin.last_live_message != message {
                pin.last_live_message = message;
                paint_pin(pin, &mgr.d2d);
            }
        }
    }
    if mgr.live_report_at.elapsed() >= Duration::from_secs(1)
        && mgr.pins.values().any(|p| p.live.is_some())
    {
        mgr.live_report_at = Instant::now();
        update_open_ids(&mgr.pins);
    }
}

pub fn runtime_status() -> PinRuntimeStatus {
    PIN_STATUS
        .get_or_init(|| Mutex::new(PinRuntimeStatus::default()))
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

fn report(message: String, error: bool) {
    if error {
        tracing::warn!(%message, "贴图操作或恢复未完全成功");
    }
    if let Ok(mut status) = PIN_STATUS
        .get_or_init(|| Mutex::new(PinRuntimeStatus::default()))
        .lock()
    {
        if error {
            if !status.errors.contains(&message) {
                status.errors.push(message);
            }
            if status.errors.len() > 20 {
                status.errors.remove(0);
            }
        } else {
            status.message = message;
        }
    }
    publish_pins_changed();
}

fn publish_pins_changed() {
    if let Some(ctx) = APP_CTX.get() {
        ctx.events
            .publish(dock_mapper_core::DomainEvent::PinsChanged);
    }
}

fn update_open_ids(pins: &HashMap<isize, PinWindow>) {
    if let Ok(mut status) = PIN_STATUS
        .get_or_init(|| Mutex::new(PinRuntimeStatus::default()))
        .lock()
    {
        status.open_ids = pins.values().map(|p| p._id.clone()).collect();
        status.live_pins=pins.values().filter_map(|p|p.live.as_ref().map(|live|{let state=live.session.status();LivePinStatus{id:p._id.clone(),source:live.session.source(),message:state.status,running:state.running,frames:state.accepted,replaced:state.replaced}})).collect();
        status.ocr_results=pins.values().filter_map(|p|p.ocr_result.as_ref().map(|r|(p._id.clone(),r.text.clone()))).collect();
    }
    publish_pins_changed();
}
static APP_CTX: OnceLock<Arc<AppContext>> = OnceLock::new();

pub fn init_context(ctx: Arc<AppContext>) {
    let should_restore = ctx
        .state
        .config
        .lock()
        .map(|c| c.screenshot_config.experience.restore_pins)
        .unwrap_or(true);
    let dir = ctx.app_data_dir.join("pins");
    let _ = APP_CTX.set(ctx.clone());
    let mut store = PinStore::load(dir);
    observe_group_ids(&mut store);
    for problem in &store.problems {
        report(problem.clone(), true);
    }
    let _ = PIN_STORE.set(Mutex::new(store));
    if should_restore {
        restore_persisted_pins();
    }
}

fn observe_group_ids(store: &mut PinStore) {
    let Some(ctx) = APP_CTX.get() else {
        return;
    };
    match dock_mapper_core::modules::pin_groups::list_groups(&ctx.db) {
        Ok(groups) => {
            for group in groups {
                for id in group.member_pin_ids {
                    store.observe_id(&id);
                }
            }
        }
        Err(e) => store.protect(format!("{e}；已暂停分配贴图 ID，读取恢复后重试")),
    }
}

#[derive(Clone, Copy, Debug)]
struct PinRestoreState {
    scale: f32,
    opacity: u8,
    locked: bool,
    thumbnail: bool,
    transform: PinTransform,
}

impl Default for PinRestoreState {
    fn default() -> Self {
        Self {
            scale: 1.0,
            opacity: 255,
            locked: false,
            thumbnail: false,
            transform: PinTransform::default(),
        }
    }
}

fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let enc = image::codecs::png::PngEncoder::new(&mut out);
    enc.write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
    Ok(out)
}

fn persist_open_pins(mgr: &mut PinManager) {
    if mgr.restoring {
        return;
    }
    let result = (|| {
        let mut store = PIN_STORE
            .get()
            .ok_or("贴图存储未初始化")?
            .lock()
            .map_err(|_| "贴图存储锁损坏")?;
        let mut updates = Vec::with_capacity(mgr.pins.len());
        for pin in mgr.pins.values().filter(|p| !p.awaiting_accept && p.live.is_none()) {
            let png = if store.png_path(&pin._id).is_file() {
                None
            } else {
                Some(encode_rgba_png(&pin.base_rgba, pin.base_w, pin.base_h)?)
            };
            updates.push((
                PersistedPinEntry {
                    id: pin._id.clone(),
                    x: pin.x,
                    y: pin.y,
                    scale: pin.scale,
                    opacity: pin.opacity,
                    locked: pin.locked,
                    thumbnail: pin.thumbnail,
                    transform: pin.transform,
                },
                png,
            ));
        }
        store.save(updates, &mgr.pending_removals)
    })();
    match result {
        Ok(()) => {
            mgr.pending_removals.clear();
            mgr.save_due = None;
        }
        Err(e) => {
            mgr.save_due = None;
            report(format!("贴图保存失败：{e}；可在管理页重试"), true);
        }
    }
    update_open_ids(&mgr.pins);
}

pub fn restore_persisted_pins() {
    if let Err(e) = send_cmd(PinCmd::RestorePersisted) {
        report(e, true);
    }
}

pub fn retry_persistence() -> Result<(), String> {
    send_cmd(PinCmd::RetryPersistence)
}

fn restore_stored_batch() {
    let entries = PIN_STORE
        .get()
        .and_then(|s| s.lock().ok())
        .map(|s| {
            s.entries
                .values()
                .map(|e| (e.clone(), s.png_path(&e.id)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    PIN_MGR.with(|cell| {
        if let Some(mgr) = cell.borrow_mut().as_mut() {
            mgr.restoring = true;
        }
    });
    for (entry, path) in entries {
        let skip = PIN_MGR.with(|cell| {
            cell.borrow().as_ref().is_some_and(|mgr| {
                mgr.pending_removals.contains(&entry.id)
                    || mgr.pins.values().any(|p| p._id == entry.id)
            })
        });
        if skip {
            continue;
        }
        let result = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| image::load_from_memory(&bytes).map_err(|e| e.to_string()));
        match result {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                let state = PinRestoreState {
                    scale: entry.scale.clamp(0.2, 4.0),
                    opacity: entry.opacity.clamp(76, 255),
                    locked: entry.locked,
                    thumbnail: entry.thumbnail,
                    transform: entry.transform,
                };
                spawn_open_pin(
                    entry.id,
                    rgba.into_raw(),
                    w,
                    h,
                    entry.x,
                    entry.y,
                    state,
                    true,
                );
            }
            Err(e) => report(
                format!("贴图 {} 无法恢复：{e}；原清单已保留", entry.id),
                true,
            ),
        }
    }
    PIN_MGR.with(|cell| {
        if let Some(mgr) = cell.borrow_mut().as_mut() {
            mgr.restoring = false;
        }
    });
    report("贴图恢复处理结束，请核对打开数量和错误提示".into(), false);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolbarBtn {
    Thumbnail,
    Opacity,
    Lock,
    Passthrough,
    Copy,
    Ocr,
    Close,
}

const TOOLBAR_BTNS: [(ToolbarBtn, &str); 7] = [
    (ToolbarBtn::Thumbnail, "缩"),
    (ToolbarBtn::Opacity, "透"),
    (ToolbarBtn::Lock, "锁"),
    (ToolbarBtn::Passthrough, "穿"),
    (ToolbarBtn::Copy, "复"),
    (ToolbarBtn::Ocr, "文"),
    (ToolbarBtn::Close, "✕"),
];

const CMD_COPY: u32 = 1001;
const CMD_SAVE_AS: u32 = 1002;
const CMD_OCR: u32 = 1003;
const CMD_ROTATE_CW: u32 = 1004;
const CMD_FLIP_H: u32 = 1005;
const CMD_FLIP_V: u32 = 1006;
const CMD_THUMBNAIL: u32 = 1007;
const CMD_LOCK: u32 = 1008;
const CMD_PASSTHROUGH: u32 = 1009;
const CMD_RESET: u32 = 1010;
const CMD_RESTORE_CLOSED: u32 = 1011;
const CMD_CLOSE: u32 = 1012;
const CMD_CLOSE_ALL: u32 = 1013;
const CMD_COPY_OCR:u32=1014;
const CMD_LIVE_TOGGLE:u32=1015;
const CMD_LIVE_STATIC:u32=1016;

enum PinCmd {
    ControlLive{id:String,make_static:bool},
    OcrCompleted {hwnd_key:isize,instance:u64,version:u64,token:dock_mapper_core::ocr_tasks::TaskToken,result:Result<dock_mapper_core::ocr::OcrTextResult,String>},
    OpenConfirmed {
        id: String,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
        reply: PinReply,
        live_source:Option<SourceRegion>,
    },
    Discard {
        id: String,
        instance: u64,
    },
    Accept {
        id: String,
        instance: u64,
    },
    RestorePersisted,
    RetryPersistence,
    Shutdown {
        done: mpsc::Sender<()>,
    },
    Open {
        id: String,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
        state: PinRestoreState,
    },
    ShowToast {
        hwnd_key: isize,
        message: String,
    },
    RestoreLastClosed,
    ToggleAll,
    DisableAllPassthrough,
    CloseAll,
    SetPinsVisibility {
        pin_ids: Vec<String>,
        visible: bool,
    },
    ClosePinsByIds {
        pin_ids: Vec<String>,
    },
}

#[derive(Clone)]
struct ArchivedPin {
    id: String,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    state: PinRestoreState,
}

struct PinWindow {
    live:Option<LivePin>,
    last_geometry:Option<(i32,i32,i32,i32)>,
    last_live_message:String,
    image_version:u64,
    ocr_owner:Option<dock_mapper_core::ocr_tasks::TaskOwner>,
    ocr_result:Option<dock_mapper_core::ocr::OcrTextResult>,
    ocr_running:bool,
    _id: String,
    instance: u64,
    hwnd: HWND,
    base_rgba: Vec<u8>,
    base_w: u32,
    base_h: u32,
    rgba: Vec<u8>,
    orig_w: u32,
    orig_h: u32,
    x: i32,
    y: i32,
    scale: f32,
    opacity: u8,
    visible: bool,
    locked: bool,
    passthrough: bool,
    thumbnail: bool,
    hovered: bool,
    hovered_btn: Option<ToolbarBtn>,
    dragging: bool,
    drag_offset: (i32, i32),
    toast: Option<(String, Instant)>,
    surface: Option<LayeredSurface>,
    transform: PinTransform,
    awaiting_accept: bool,
}

impl PinWindow {
    fn display_size(&self) -> (i32, i32) {
        pin_store::display_size(self.orig_w, self.orig_h, self.scale, self.thumbnail)
    }

    fn toolbar_layout(
        &self,
        w: i32,
        h: i32,
    ) -> Option<Vec<(ToolbarBtn, &'static str, D2D_RECT_F)>> {
        if !self.hovered || w < 120 || h < 64 {
            return None;
        }
        let btn_count = TOOLBAR_BTNS.len() as f32;
        let pad = 6.0;
        let gap = 4.0;
        let max_bar_w = (w as f32 - 12.0).max(112.0);
        let btn_w =
            ((max_bar_w - pad * 2.0 - gap * (btn_count - 1.0)) / btn_count).clamp(22.0, 34.0);
        let bar_w = pad * 2.0 + btn_w * btn_count + gap * (btn_count - 1.0);
        let bar_x = ((w as f32 - bar_w) * 0.5).max(4.0);
        let bar_y = (h as f32 - TOOLBAR_HEIGHT - 8.0).max(4.0);
        let mut rects = Vec::with_capacity(TOOLBAR_BTNS.len());
        for (idx, (btn, label)) in TOOLBAR_BTNS.iter().enumerate() {
            let left = bar_x + pad + (idx as f32) * (btn_w + gap);
            rects.push((
                *btn,
                *label,
                D2D_RECT_F {
                    left,
                    top: bar_y + 4.0,
                    right: left + btn_w,
                    bottom: bar_y + TOOLBAR_HEIGHT - 4.0,
                },
            ));
        }
        Some(rects)
    }

    fn hit_toolbar(&self, mx: i32, my: i32) -> Option<ToolbarBtn> {
        let (w, h) = self.display_size();
        let layout = self.toolbar_layout(w, h)?;
        let fx = mx as f32;
        let fy = my as f32;
        for (btn, _, r) in layout {
            if fx >= r.left && fx <= r.right && fy >= r.top && fy <= r.bottom {
                return Some(btn);
            }
        }
        None
    }

    fn encode_png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                &self.rgba,
                self.orig_w,
                self.orig_h,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
        Ok(out)
    }

    fn invalidate_ocr(&mut self) {self.image_version=self.image_version.wrapping_add(1);self.ocr_owner=None;self.ocr_running=false;self.ocr_result=None;}
    fn rebuild_transform(&mut self) {
        self.invalidate_ocr();
        if let Some(base) = RgbaImage::from_raw(self.base_w, self.base_h, self.base_rgba.clone()) {
            let img = self.transform.render(base);
            self.orig_w = img.width();
            self.orig_h = img.height();
            self.rgba = img.into_raw();
        }
    }
    fn rotate_90_cw(&mut self) {
        self.transform.rotate();
        self.rebuild_transform();
    }
    fn flip_horizontal(&mut self) {
        self.transform.flip_h();
        self.rebuild_transform();
    }
    fn flip_vertical(&mut self) {
        self.transform.flip_v();
        self.rebuild_transform();
    }

    fn reset_view(&mut self) {
        self.invalidate_ocr();
        self.transform = PinTransform::default();
        self.rgba = self.base_rgba.clone();
        self.orig_w = self.base_w;
        self.orig_h = self.base_h;
        self.scale = 1.0;
        self.opacity = 255;
        self.thumbnail = false;
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }
}

struct PinManager {
    live_report_at:Instant,
    _host_hwnd: HWND,
    d2d: D2dContext,
    rx: mpsc::Receiver<PinCmd>,
    pins: HashMap<isize, PinWindow>,
    closed_archive: VecDeque<ArchivedPin>,
    all_hidden: bool,
    restoring: bool,
    pending_removals: Vec<String>,
    save_due: Option<Instant>,
}

static PIN_TX: OnceLock<Mutex<Option<(isize, mpsc::Sender<PinCmd>)>>> = OnceLock::new();
thread_local! {
    static PIN_MGR: RefCell<Option<PinManager>> = const { RefCell::new(None) };
}

fn ensure_pin_thread() -> Result<(isize, mpsc::Sender<PinCmd>), String> {
    let slot = PIN_TX.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().map_err(|_| "贴图线程锁损坏")?;
    if let Some((h, tx)) = guard.as_ref() {
        return Ok((*h, tx.clone()));
    }
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(isize, mpsc::Sender<PinCmd>), String>>();
    thread::Builder::new()
        .name("dockmapper-native-pins".into())
        .spawn(move || run_pin_thread(ready_tx))
        .map_err(|e| format!("启动贴图线程失败：{e}"))?;
    let (raw, tx) = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "贴图线程初始化超时".to_string())??;
    *guard = Some((raw, tx.clone()));
    Ok((raw, tx))
}

fn send_cmd(cmd: PinCmd) -> Result<(), String> {
    let (host, tx) = ensure_pin_thread()?;
    tx.send(cmd).map_err(|_| "贴图通道已关闭".to_string())?;
    unsafe { PostMessageW(Some(HWND(host as *mut _)), WM_PIN_CMD, WPARAM(0), LPARAM(0)) }
        .map_err(|e| format!("通知贴图线程失败：{e}"))?;
    Ok(())
}

pub fn pin_png_bytes(png: &[u8], x: Option<i32>, y: Option<i32>) -> Result<String, String> {
    let img = image::load_from_memory(png)
        .map_err(|e| format!("解码贴图 PNG 失败：{e}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    let id = PIN_STORE
        .get()
        .ok_or("贴图存储未初始化")?
        .lock()
        .map_err(|_| "贴图存储锁损坏")?
        .allocate_id()?;
    let px = x.unwrap_or(140);
    let py = y.unwrap_or(140);
    send_cmd(PinCmd::Open {
        id: id.clone(),
        rgba: img.into_raw(),
        width,
        height,
        x: px,
        y: py,
        state: PinRestoreState::default(),
    })?;
    Ok(id)
}

/// Admission is separate from actual HWND + first-frame completion.
pub fn pin_png_bytes_confirmed(
    png: Vec<u8>,
    x: i32,
    y: i32,
) -> Result<(PinRequestControl, PinReceiver), String> {
    pin_confirmed(png,x,y,None)
}
pub fn pin_live_region_confirmed(
    png: Vec<u8>,
    source: SourceRegion,
) -> Result<(PinRequestControl, PinReceiver), String> {
    source.validate()?;
    if LiveSession::has_active_session(){return Err("仅允许一个实时贴图，请先关闭或转静态".into());}
    pin_confirmed(png, source.x, source.y, Some(source))
}
fn pin_confirmed(
    png: Vec<u8>,
    x: i32,
    y: i32,
    live_source: Option<SourceRegion>,
) -> Result<(PinRequestControl, PinReceiver), String> {
    let ctx = APP_CTX.get().ok_or("贴图服务未初始化")?;
    let (control, rx, reply) = pin_request::request();
    ctx.tokio_rt.spawn_blocking(move || {
        let prepared = (|| {
            let img = image::load_from_memory(&png)
                .map_err(|e| format!("解码贴图失败：{e}"))?
                .to_rgba8();
            let img = if let Some(source) = live_source {
                if img.dimensions() != (source.width, source.height) {
                    return Err("实时源与首帧尺寸不一致".to_string());
                }
                let (w, h) = source.output_dimensions();
                image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
            } else {
                img
            };
            let id = PIN_STORE
                .get()
                .ok_or("贴图存储未初始化")?
                .lock()
                .map_err(|_| "贴图存储锁损坏")?
                .allocate_id()?;
            Ok::<_, String>((img, id))
        })();
        match prepared {
            Ok((img, id)) => {
                let (width, height) = img.dimensions();
                if let Err(e) = send_cmd(PinCmd::OpenConfirmed {
                    id,
                    rgba: img.into_raw(),
                    width,
                    height,
                    x,
                    y,
                    reply: reply.clone(),
                    live_source,
                }) {
                    reply.abort(e.clone());
                    report(e, true);
                }
            }
            Err(e) => reply.abort(e),
        }
    });
    Ok((control, rx))
}

pub fn restore_last_closed_pin() {
    if let Err(e) = send_cmd(PinCmd::RestoreLastClosed) {
        report(e, true);
    }
}

pub fn toggle_all_pins() {
    if let Err(e) = send_cmd(PinCmd::ToggleAll) {
        report(e, true);
    }
}

pub fn disable_all_passthrough() {
    if let Err(e) = send_cmd(PinCmd::DisableAllPassthrough) {
        report(e, true);
    }
}

pub fn close_all_pins() {
    if let Err(e) = send_cmd(PinCmd::CloseAll) {
        report(e, true);
    }
}

pub fn shutdown_pins() {
    let Some(slot) = PIN_TX.get() else {
        return;
    };
    let endpoint = slot.lock().ok().and_then(|g| g.clone());
    if let Some((host, tx)) = endpoint {
        let (done, rx) = mpsc::channel();
        if tx.send(PinCmd::Shutdown { done }).is_ok() {
            let notified = unsafe {
                PostMessageW(Some(HWND(host as *mut _)), WM_PIN_CMD, WPARAM(0), LPARAM(0))
            };
            if notified.is_err() || rx.recv_timeout(Duration::from_secs(3)).is_err() {
                report("贴图退出保存未确认，保留上次恢复快照".into(), true);
            }
        }
    }
}

/// P04: Show or hide all open pins belonging to the given pin ID list.
pub fn set_pins_visibility(pin_ids: Vec<String>, visible: bool) -> Result<(), String> {
    send_cmd(PinCmd::SetPinsVisibility { pin_ids, visible })
}

/// P04: Close all open pins belonging to the given pin ID list (preserving closed archive).
pub fn close_pins_by_ids(pin_ids: Vec<String>) -> Result<(), String> {
    send_cmd(PinCmd::ClosePinsByIds { pin_ids })
}

fn run_pin_thread(ready_tx: mpsc::Sender<Result<(isize, mpsc::Sender<PinCmd>), String>>) {
    let d2d = match D2dContext::new() {
        Ok(d) => d,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };
    let (tx, rx) = mpsc::channel::<PinCmd>();
    unsafe {
        let host_class = w!("DockMapperPinHostV2");
        let pin_class = w!("DockMapperNativePinV2");
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(host_wnd_proc),
            lpszClassName: host_class,
            ..Default::default()
        });
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(pin_wnd_proc),
            lpszClassName: pin_class,
            style: CS_DBLCLKS,
            ..Default::default()
        });
        let Ok(host_hwnd) = CreateWindowExW(
            Default::default(),
            host_class,
            w!("DockMapperPinHost"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) else {
            let _ = ready_tx.send(Err("创建贴图宿主窗口失败".into()));
            return;
        };

        let _ = SetTimer(Some(host_hwnd), TOAST_TIMER_ID, 250, None);
        PIN_MGR.with(|cell| {
            *cell.borrow_mut() = Some(PinManager {
                _host_hwnd: host_hwnd,
                d2d,
                rx,
                pins: HashMap::new(),
                closed_archive: VecDeque::with_capacity(MAX_CLOSED_ARCHIVE),
                all_hidden: false,
                restoring: false,
                pending_removals: Vec::new(),
                save_due: None,
                live_report_at:Instant::now(),
            });
        });
        let _ = ready_tx.send(Ok((host_hwnd.0 as isize, tx)));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(Some(host_hwnd), TOAST_TIMER_ID);
    }
}

fn paint_pin(pin: &mut PinWindow, d2d: &D2dContext) -> bool {
    if pin.live.is_some(){let minimum=64./pin.orig_w.min(pin.orig_h).max(1) as f32;pin.scale=pin.scale.clamp(minimum.min(1.),1.);}
    let (w, h) = pin.display_size();
    let geometry=(pin.x,pin.y,w,h);
    if pin.last_geometry!=Some(geometry){pause_live_geometry();pin.last_geometry=Some(geometry);}
    if pin
        .surface
        .as_ref()
        .is_none_or(|s| s.width != w || s.height != h)
    {
        pin.surface = LayeredSurface::create(w, h).ok();
    }
    let resized = if w as u32 == pin.orig_w && h as u32 == pin.orig_h {
        pin.rgba.clone()
    } else if let Some(img) = RgbaImage::from_raw(pin.orig_w, pin.orig_h, pin.rgba.clone()) {
        image::imageops::resize(
            &img,
            w as u32,
            h as u32,
            image::imageops::FilterType::Triangle,
        )
        .into_raw()
    } else {
        return false;
    };

    let toolbar = pin.toolbar_layout(w, h);
    let hovered_btn = pin.hovered_btn;
    let locked = pin.locked;
    let thumbnail = pin.thumbnail;
    let opacity_pct = ((pin.opacity as f32 / 255.0) * 100.0).round() as u32;
    let live_status=pin.live.as_ref().map(|live|{let status=live.session.status();if status.running{"实时区域 · 4 FPS 上限".to_string()}else{status.status}});
    let toast_text = pin.toast.as_ref().and_then(|(m, t)| {
        if t.elapsed() < Duration::from_millis(1800) {
            Some(m.clone())
        } else {
            None
        }
    }).or(live_status);
    if toast_text.is_none() {
        pin.toast = None;
    }

    let Some(surface) = pin.surface.as_mut() else {
        return false;
    };
    if let Some(dst) = surface.pixels_mut() {
        for (s, d) in resized.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = s[3] as u32;
            d[0] = ((s[2] as u32 * a) / 255) as u8;
            d[1] = ((s[1] as u32 * a) / 255) as u8;
            d[2] = ((s[0] as u32 * a) / 255) as u8;
            d[3] = s[3];
        }
    }

    let result =
        surface.present_with_options(pin.hwnd, d2d, pin.x, pin.y, pin.opacity, false, |d2d| {
            // Subtle accent border (amber when locked, sky-blue otherwise)
            let border_col = if locked {
                (0.96, 0.62, 0.04, 0.92)
            } else if pin.hovered {
                (0.22, 0.74, 0.97, 0.95)
            } else {
                (0.18, 0.48, 0.86, 0.78)
            };
            if let Ok(bb) = d2d.brush(border_col.0, border_col.1, border_col.2, border_col.3) {
                d2d.stroke_rounded_rect(
                    D2D_RECT_F {
                        left: 0.5,
                        top: 0.5,
                        right: w as f32 - 0.5,
                        bottom: h as f32 - 0.5,
                    },
                    2.0,
                    if locked || pin.hovered { 2.0 } else { 1.2 },
                    &bb,
                );
            }

            // Top-right badge when locked or thumbnail
            if locked || thumbnail {
                let badge = if locked && thumbnail {
                    "🔒 缩略"
                } else if locked {
                    "🔒 已锁定"
                } else {
                    "缩略"
                };
                if let (Ok(fmt), Ok(bg), Ok(fg)) = (
                    d2d.create_text_format(
                        "Segoe UI Variable Text",
                        11.0,
                        weight_semibold(),
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    ),
                    d2d.brush(0.06, 0.09, 0.14, 0.82),
                    d2d.brush(0.98, 0.82, 0.35, 1.0),
                ) {
                    let bw = (d2d.measure_text(badge, &fmt).0 + 12.0).min(w as f32 - 8.0);
                    let rect = D2D_RECT_F {
                        left: (w as f32 - bw - 6.0).max(4.0),
                        top: 6.0,
                        right: (w as f32 - 6.0).max(4.0 + bw),
                        bottom: 24.0,
                    };
                    d2d.fill_rounded_rect(rect, 5.0, &bg);
                    d2d.draw_text(badge, &fmt, rect, &fg);
                }
            }

            // Hover bottom toolbar
            if let Some(btns) = &toolbar {
                if let (Some(first), Some(last)) = (btns.first(), btns.last()) {
                    let bar_rect = D2D_RECT_F {
                        left: first.2.left - 6.0,
                        top: first.2.top - 4.0,
                        right: last.2.right + 6.0,
                        bottom: last.2.bottom + 4.0,
                    };
                    if let (
                        Ok(bar_bg),
                        Ok(bar_border),
                        Ok(fmt),
                        Ok(fg),
                        Ok(hover_bg),
                        Ok(active_bg),
                    ) = (
                        d2d.brush(0.07, 0.09, 0.13, 0.88),
                        d2d.brush(1.0, 1.0, 1.0, 0.18),
                        d2d.create_text_format(
                            "Segoe UI Variable Text",
                            12.0,
                            weight_medium(),
                            DWRITE_TEXT_ALIGNMENT_CENTER,
                            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                        ),
                        d2d.brush(0.96, 0.98, 1.0, 1.0),
                        d2d.brush(0.22, 0.65, 0.98, 0.45),
                        d2d.brush(0.14, 0.56, 0.92, 0.82),
                    ) {
                        d2d.fill_rounded_rect(bar_rect, 8.0, &bar_bg);
                        d2d.stroke_rounded_rect(bar_rect, 8.0, 1.0, &bar_border);
                        for (btn, label, r) in btns {
                            let is_active = (*btn == ToolbarBtn::Thumbnail && thumbnail)
                                || (*btn == ToolbarBtn::Lock && locked)
                                || (*btn == ToolbarBtn::Opacity && opacity_pct < 100);
                            if hovered_btn == Some(*btn) {
                                d2d.fill_rounded_rect(*r, 5.0, &hover_bg);
                            } else if is_active {
                                d2d.fill_rounded_rect(*r, 5.0, &active_bg);
                            }
                            d2d.draw_text(label, &fmt, *r, &fg);
                        }
                    }
                }
            }

            // Centered toast pill
            if let Some(msg) = &toast_text {
                if let (Ok(fmt), Ok(bg), Ok(fg)) = (
                    d2d.create_text_format(
                        "Segoe UI Variable Text",
                        12.5,
                        weight_semibold(),
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    ),
                    d2d.brush(0.05, 0.08, 0.12, 0.90),
                    d2d.brush(0.98, 0.99, 1.0, 1.0),
                ) {
                    let tw = (d2d.measure_text(msg, &fmt).0 + 20.0).min(w as f32 - 12.0);
                    let rect = D2D_RECT_F {
                        left: ((w as f32 - tw) * 0.5).max(6.0),
                        top: ((h as f32 - 28.0) * 0.5).max(6.0),
                        right: ((w as f32 + tw) * 0.5).min(w as f32 - 6.0),
                        bottom: ((h as f32 + 28.0) * 0.5).min(h as f32 - 6.0),
                    };
                    d2d.fill_rounded_rect(rect, 7.0, &bg);
                    d2d.draw_text(msg, &fmt, rect, &fg);
                }
            }
        });
    match result {
        Ok(()) => true,
        Err(e) => {
            report(format!("贴图绘制失败：{e}"), true);
            false
        }
    }
}

fn trigger_ocr_for_pin(hwnd_key: isize) {
    let Some(ctx) = APP_CTX.get().cloned() else {
        report("OCR 服务未初始化".into(), true);
        return;
    };
    let Some(service) = ctx.ocr.clone() else {
        report("离线 OCR 引擎未就绪，可稍后重试".into(), true);
        return;
    };
    let request = PIN_MGR.with(|cell| {
        let mut guard = cell.borrow_mut();
        let mgr = guard.as_mut()?;
        let pin = mgr.pins.get_mut(&hwnd_key)?;
        if pin.ocr_running {
            pin.ocr_owner = None;
            pin.ocr_running = false;
            pin.set_toast("已取消 OCR；已有原文保留");
            paint_pin(pin, &mgr.d2d);
            return None;
        }
        if pin.live.as_ref().is_some_and(|live|live.session.status().running){pin.set_toast("实时图像更新中，请先暂停或转静态，再识别文字");paint_pin(pin,&mgr.d2d);return None;}
        let png = match pin.encode_png() {
            Ok(p) => p,
            Err(e) => {
                pin.set_toast(e.clone());
                report(e, true);
                paint_pin(pin, &mgr.d2d);
                return None;
            }
        };
        let owner = service.request(
            dock_mapper_core::ocr_tasks::OcrSource::Pin {
                id: pin._id.clone(),
                instance: pin.instance,
            },
            pin.image_version,
        );
        let token = owner.token();
        pin.ocr_owner = Some(owner);
        pin.ocr_running = true;
        pin.set_toast("正在离线识别已旋转/翻转图片；再次点击 OCR 可取消");
        paint_pin(pin, &mgr.d2d);
        Some((png, pin.instance, pin.image_version, token))
    });
    if let Some((png, instance, version, token)) = request {
        ctx.tokio_rt.spawn(async move {
            let result = service.recognize_for(token.clone(), png).await;
            let _ = send_cmd(PinCmd::OcrCompleted {
                hwnd_key,
                instance,
                version,
                token,
                result,
            });
        });
    }
}

fn native_work_area(x: i32, y: i32, width: i32, height: i32) -> Result<WorkArea, String> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let rect = RECT {
        left: x,
        top: y,
        right: x.saturating_add(width),
        bottom: y.saturating_add(height),
    };
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err("无法读取贴图所在显示器工作区".into());
    }
    Ok(WorkArea {
        left: info.rcWork.left,
        top: info.rcWork.top,
        right: info.rcWork.right,
        bottom: info.rcWork.bottom,
    })
}

fn spawn_open_pin(
    id: String,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    state: PinRestoreState,
    restoring: bool,
) {
    let _ = try_open_pin(id, rgba, width, height, x, y, state, restoring, false);
}

fn try_open_pin(
    id: String,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    state: PinRestoreState,
    restoring: bool,
    awaiting_accept: bool,
) -> Result<String, String> {
    if runtime_status().open_ids.contains(&id) {
        return Err("贴图 ID 已有打开窗口".into());
    }
    let offset = if restoring {
        0
    } else {
        runtime_status().open_ids.len() as i32 % 8 * 24
    };
    let (ow, oh) = if state.transform.turns % 2 == 1 {
        (height, width)
    } else {
        (width, height)
    };
    let (dw, dh) = pin_store::display_size(ow, oh, state.scale, state.thumbnail);
    let area = match native_work_area(x, y, dw, dh) {
        Ok(area) => area,
        Err(e) => {
            report(e.clone(), true);
            return Err(e);
        }
    };
    let (px, py, scale) = pin_store::fit_position(
        x.saturating_add(offset),
        y.saturating_add(offset),
        ow,
        oh,
        state.scale,
        state.thumbnail,
        area,
    );
    if restoring && (px != x || py != y || (scale - state.scale).abs() > 0.001) {
        report(
            format!("贴图 {id} 已调整到当前显示器工作区；请核对位置与缩放"),
            true,
        );
    }
    let (dw, dh) = pin_store::display_size(ow, oh, scale, state.thumbnail);
    pause_live_geometry();
    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("DockMapperNativePinV2"),
            w!("DockMapper Pin"),
            WS_POPUP,
            px,
            py,
            dw,
            dh,
            None,
            None,
            None,
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(e) => {
            let error = format!("创建贴图 {id} 窗口失败：{e}");
            report(error.clone(), true);
            return Err(error);
        }
    };
    let mut pin = PinWindow {
        live:None,last_geometry:None,last_live_message:String::new(),
        image_version:0,ocr_owner:None,ocr_result:None,ocr_running:false,
        _id: id.clone(),
        instance: NEXT_PIN_INSTANCE.fetch_add(1, Ordering::Relaxed),
        hwnd,
        base_rgba: rgba.clone(),
        base_w: width,
        base_h: height,
        rgba,
        orig_w: width,
        orig_h: height,
        x: px,
        y: py,
        scale,
        opacity: state.opacity,
        visible: true,
        locked: state.locked,
        passthrough: false,
        thumbnail: state.thumbnail,
        hovered: false,
        hovered_btn: None,
        dragging: false,
        drag_offset: (0, 0),
        toast: None,
        surface: None,
        transform: state.transform,
        awaiting_accept,
    };
    pin.rebuild_transform();
    let inserted = PIN_MGR.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(mgr) = guard.as_mut() {
                if !paint_pin(&mut pin, &mgr.d2d) {
                    return false;
                }
                mgr.pins.insert(hwnd.0 as isize, pin);
                mgr.all_hidden = false;
                mgr.pending_removals.retain(|removed| removed != &id);
                update_open_ids(&mgr.pins);
                persist_open_pins(mgr);
                return true;
            }
        }
        false
    });
    unsafe {
        if inserted {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            report(format!("贴图 {id} 窗口已创建"), false);
            Ok(id)
        } else {
            let _ = DestroyWindow(hwnd);
            let error = format!("贴图 {id} 首帧准备失败，窗口未保留");
            report(error.clone(), true);
            Err(error)
        }
    }
}

unsafe fn process_pin_commands() {
    let mut cmds = Vec::new();
    PIN_MGR.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(mgr) = guard.as_mut() {
                while let Ok(cmd) = mgr.rx.try_recv() {
                    cmds.push(cmd);
                }
            }
        }
    });

    for cmd in cmds {
        match cmd {
            PinCmd::ControlLive{id,make_static}=>{
                let hwnd=PIN_MGR.with(|cell|cell.borrow().as_ref().and_then(|mgr|mgr.pins.values().find(|p|p._id==id).map(|p|p.hwnd)));
                if let Some(hwnd)=hwnd{execute_pin_action(hwnd,if make_static{CMD_LIVE_STATIC}else{CMD_LIVE_TOGGLE});}else{report("实时贴图已关闭".into(),true);}
            }
            PinCmd::OpenConfirmed {
                id,
                rgba,
                width,
                height,
                x,
                y,
                reply,
                live_source,
            } => {
                pin_request::deliver(reply, || {
                    if live_source.is_some() && LiveSession::has_active_session(){return Err("已有实时贴图，请先关闭或转静态".into());}
                    let (x,y,state)=if let Some(source)=live_source {let (px,py,scale)=live_placement(source,width,height,source_area(source))?;(px,py,PinRestoreState{scale,..Default::default()})}else{(x,y,PinRestoreState::default())};
                    let id = try_open_pin(
                        id,
                        rgba,
                        width,
                        height,
                        x,
                        y,
                        state,
                        live_source.is_some(),
                        true,
                    )?;
                    if let Some(source)=live_source {
                        let result=(||{
                            PIN_MGR.with(|cell|{let guard=cell.borrow();live_safe(&guard.as_ref().ok_or("贴图管理器不可用")?.pins,source)})?;
                            let original_area=source_area(source);
                            let session=LiveSession::spawn(source,move||{
                                if source_area(source)!=original_area || !source.contained(original_area){return Err("区域所在显示器/工作区变化，请重新选择".into());}
                                dock_mapper_core::screenshot::capture::capture_region_rgba(source.x,source.y,source.width,source.height)
                            })?;
                            *LIVE_SESSION.get_or_init(||Mutex::new(Weak::new())).lock().map_err(|_|"实时会话状态损坏")?=Arc::downgrade(&session);
                            PIN_MGR.with(|cell|{if let Some(mgr)=cell.borrow_mut().as_mut(){if let Some(pin)=mgr.pins.values_mut().find(|p|p._id==id){pin.live=Some(LivePin{session});pin.set_toast("区域实时贴图已准备（暂停），右键启动；移动/遮挡会改变桌面像素");paint_pin(pin,&mgr.d2d);}update_open_ids(&mgr.pins);}});
                            Ok::<(),String>(())
                        })();
                        if let Err(error)=result {let hwnd=PIN_MGR.with(|cell|cell.borrow().as_ref().and_then(|mgr|mgr.pins.values().find(|p|p._id==id).map(|p|p.hwnd)));if let Some(hwnd)=hwnd{match DestroyWindow(hwnd){Ok(())=>PIN_MGR.with(|cell|{if let Some(mgr)=cell.borrow_mut().as_mut(){mgr.pins.remove(&(hwnd.0 as isize));update_open_ids(&mgr.pins);}}),Err(e)=>report(format!("释放未确认实时贴图失败：{e}"),true)}}return Err(error);}
                    }
                    let instance = PIN_MGR
                        .with(|cell| {
                            cell.borrow().as_ref().and_then(|mgr| {
                                mgr.pins.values().find(|p| p._id == id).map(|p| p.instance)
                            })
                        })
                        .ok_or_else(|| "贴图窗口已关闭".to_string())?;
                    Ok(PinCreated::new(id, move |id| {
                        if let Err(e) = send_cmd(PinCmd::Discard { id, instance }) {
                            report(e, true);
                        }
                    })
                    .on_accept(move |id| {
                        if let Err(e) = send_cmd(PinCmd::Accept { id, instance }) {
                            report(e, true);
                        }
                    }))
                });
            }
            PinCmd::Accept { id, instance } => {
                PIN_MGR.with(|cell| {
                    if let Some(mgr) = cell.borrow_mut().as_mut() {
                        if let Some(pin) = mgr
                            .pins
                            .values_mut()
                            .find(|p| p._id == id && p.instance == instance)
                        {
                            pin.awaiting_accept = false;
                            if let Some(live)=&pin.live{live.session.set_visible(pin.visible);}
                        }
                        persist_open_pins(mgr);
                    }
                });
            }
            PinCmd::Discard { id, instance } => {
                let hwnd = PIN_MGR.with(|cell| {
                    cell.borrow().as_ref().and_then(|mgr| {
                        mgr.pins
                            .values()
                            .find(|p| p._id == id && p.instance == instance)
                            .map(|p| p.hwnd)
                    })
                });
                if let Some(hwnd) = hwnd {
                    if let Err(e) = DestroyWindow(hwnd) {
                        report(format!("释放未确认贴图失败：{e}"), true);
                    } else {
                        PIN_MGR.with(|cell| {
                            if let Some(mgr) = cell.borrow_mut().as_mut() {
                                mgr.pins.remove(&(hwnd.0 as isize));
                                mgr.pending_removals.push(id);
                                persist_open_pins(mgr);
                            }
                        });
                    }
                }
            }
            PinCmd::RestorePersisted => restore_stored_batch(),
            PinCmd::RetryPersistence => {
                if let Some(store) = PIN_STORE.get() {
                    if let Ok(mut current) = store.lock() {
                        let mut next = PinStore::load(current.dir.clone());
                        observe_group_ids(&mut next);
                        if let Ok(mut status) = PIN_STATUS
                            .get_or_init(|| Mutex::new(PinRuntimeStatus::default()))
                            .lock()
                        {
                            status.errors.clear();
                        }
                        for problem in &next.problems {
                            report(problem.clone(), true);
                        }
                        *current = next;
                    }
                }
                let restore = APP_CTX
                    .get()
                    .and_then(|ctx| {
                        ctx.state
                            .config
                            .lock()
                            .ok()
                            .map(|c| c.screenshot_config.experience.restore_pins)
                    })
                    .unwrap_or(false);
                if restore {
                    restore_stored_batch();
                }
                PIN_MGR.with(|cell| {
                    if let Some(mgr) = cell.borrow_mut().as_mut() {
                        persist_open_pins(mgr);
                    }
                });
                publish_pins_changed();
            }
            PinCmd::Shutdown { done } => {
                let (host, hwnds) = PIN_MGR.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let mgr = guard.as_mut().expect("pin manager initialized");
                    persist_open_pins(mgr);
                    let hwnds = mgr.pins.drain().map(|(_, p)| p.hwnd).collect::<Vec<_>>();
                    update_open_ids(&mgr.pins);
                    (mgr._host_hwnd, hwnds)
                });
                for hwnd in hwnds {
                    let _ = DestroyWindow(hwnd);
                }
                let _ = DestroyWindow(host);
                let _ = done.send(());
                return;
            }
            PinCmd::Open {
                id,
                rgba,
                width,
                height,
                x,
                y,
                state,
            } => spawn_open_pin(id, rgba, width, height, x, y, state, false),
            PinCmd::OcrCompleted{hwnd_key,instance,version,token,result} => {
                PIN_MGR.with(|cell| {
                    if let Some(mgr)=cell.borrow_mut().as_mut() {
                        if let Some(pin)=mgr.pins.get_mut(&hwnd_key) {
                            if pin.instance!=instance || pin.image_version!=version || !token.is_current() {return;}
                            pin.ocr_running=false;
                            let message=match result {
                                Ok(r) if !r.text.trim().is_empty()=>{
                                    let delivery=APP_CTX.get().map(|ctx|ctx.clipboard.deliver_ocr_text(&ctx.db,&ctx.events,&r.text));
                                    pin.ocr_result=Some(r);
                                    delivery.map(|d|d.message()).unwrap_or_else(||"识别成功，复制服务不可用；原文保留".into())
                                },Ok(_)=>"未识别到文字，可重试；上次原文保留".into(),Err(e)=>format!("OCR 失败：{e}；可重试")
                            };
                            report(message.clone(),false);pin.set_toast(message);paint_pin(pin,&mgr.d2d);
                        }
                        update_open_ids(&mgr.pins);
                    }
                });
            }
            PinCmd::ShowToast { hwnd_key, message } => {
                PIN_MGR.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(mgr) = guard.as_mut() {
                            let d2d_ptr = &mgr.d2d as *const D2dContext;
                            if let Some(pin) = mgr.pins.get_mut(&hwnd_key) {
                                pin.set_toast(message);
                                paint_pin(pin, &*d2d_ptr);
                            }
                        }
                    }
                });
            }
            PinCmd::SetPinsVisibility { pin_ids, visible } => {
                let requested: std::collections::HashSet<_> = pin_ids.into_iter().collect();
                let mut matched = 0;
                PIN_MGR.with(|cell| {
                    if let Some(mgr) = cell.borrow_mut().as_mut() {
                        for pin in mgr.pins.values_mut().filter(|p| requested.contains(&p._id)) {
                            let _ = ShowWindow(
                                pin.hwnd,
                                if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
                            );
                            pin.visible =
                                windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(pin.hwnd)
                                    .as_bool();
                            if pin.visible == visible {
                                matched += 1;
                            }
                        }
                        mgr.all_hidden =
                            !mgr.pins.is_empty() && mgr.pins.values().all(|p| !p.visible);
                    }
                });
                report_group_result(
                    if visible { "显示" } else { "隐藏" },
                    matched,
                    requested.len(),
                );
            }
            PinCmd::ClosePinsByIds { pin_ids } => {
                let requested: std::collections::HashSet<_> = pin_ids.into_iter().collect();
                let hwnds = PIN_MGR.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|mgr| {
                            mgr.pins
                                .values()
                                .filter(|p| requested.contains(&p._id))
                                .map(|p| p.hwnd)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                });
                let matched = hwnds.into_iter().filter(|h| close_single_pin(*h)).count();
                report_group_result("关闭", matched, requested.len());
            }
            PinCmd::RestoreLastClosed => {
                let restored = PIN_MGR.with(|cell| {
                    cell.try_borrow_mut()
                        .ok()
                        .and_then(|mut g| g.as_mut().and_then(|m| m.closed_archive.pop_back()))
                });
                if let Some(item) = restored {
                    let retry = item.clone();
                    spawn_open_pin(
                        item.id,
                        item.rgba,
                        item.width,
                        item.height,
                        item.x,
                        item.y,
                        item.state,
                        true,
                    );
                    if !runtime_status().open_ids.contains(&retry.id) {
                        PIN_MGR.with(|cell| {
                            if let Some(mgr) = cell.borrow_mut().as_mut() {
                                mgr.closed_archive.push_back(retry);
                            }
                        });
                    }
                } else {
                    report(
                        "没有可恢复的已关闭贴图（仅保留本次会话最近 10 张）".into(),
                        false,
                    );
                }
            }
            PinCmd::ToggleAll => {
                let (matched, total) = PIN_MGR.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let Some(mgr) = guard.as_mut() else {
                        return (0, 0);
                    };
                    let visible = mgr.all_hidden;
                    let mut matched = 0;
                    for pin in mgr.pins.values_mut() {
                        let _ =
                            ShowWindow(pin.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                        pin.visible =
                            windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(pin.hwnd)
                                .as_bool();
                        if pin.visible == visible {
                            matched += 1;
                        }
                    }
                    mgr.all_hidden = !mgr.pins.is_empty() && mgr.pins.values().all(|p| !p.visible);
                    (matched, mgr.pins.len())
                });
                report_group_result("切换显隐", matched, total);
            }
            PinCmd::DisableAllPassthrough => {
                let (matched, total) = PIN_MGR.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let Some(mgr) = guard.as_mut() else {
                        return (0, 0);
                    };
                    let mut total = 0;
                    let mut matched = 0;
                    for pin in mgr.pins.values_mut().filter(|p| p.passthrough) {
                        total += 1;
                        let ex = GetWindowLongPtrW(pin.hwnd, GWL_EXSTYLE);
                        let _ = SetWindowLongPtrW(
                            pin.hwnd,
                            GWL_EXSTYLE,
                            ex & !(WS_EX_TRANSPARENT.0 as isize),
                        );
                        pin.passthrough = GetWindowLongPtrW(pin.hwnd, GWL_EXSTYLE)
                            & WS_EX_TRANSPARENT.0 as isize
                            != 0;
                        if !pin.passthrough {
                            matched += 1;
                            pin.set_toast("已恢复交互");
                            paint_pin(pin, &mgr.d2d);
                        }
                    }
                    (matched, total)
                });
                report_group_result("解除鼠标穿透", matched, total);
            }
            PinCmd::CloseAll => {
                let hwnds = PIN_MGR.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|mgr| mgr.pins.values().map(|p| p.hwnd).collect::<Vec<_>>())
                        .unwrap_or_default()
                });
                let total = hwnds.len();
                let closed = hwnds.into_iter().filter(|h| close_single_pin(*h)).count();
                report_group_result("关闭全部", closed, total);
            }
        }
    }
}

fn report_group_result(action: &str, matched: usize, requested: usize) {
    let suffix = if matched < requested {
        "；其余成员未打开或操作失败"
    } else {
        ""
    };
    report(
        format!("{action}贴图：已执行 {matched}/{requested}{suffix}"),
        matched < requested,
    );
}

unsafe fn close_single_pin(hwnd: HWND) -> bool {
    PIN_MGR.with(|cell|{if let Some(mgr)=cell.borrow().as_ref(){if let Some(live)=mgr.pins.get(&(hwnd.0 as isize)).and_then(|p|p.live.as_ref()){live.session.close();}}});
    if let Err(e) = DestroyWindow(hwnd) {
        report(format!("关闭贴图失败：{e}"), true);
        return false;
    }
    let key = hwnd.0 as isize;
    let removed = PIN_MGR.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(mgr) = g.as_mut() {
                if let Some(pin) = mgr.pins.remove(&key) {
                    mgr.pending_removals.push(pin._id.clone());
                    if mgr.closed_archive.len() >= MAX_CLOSED_ARCHIVE {
                        mgr.closed_archive.pop_front();
                    }
                    mgr.closed_archive.push_back(ArchivedPin {
                        id: pin._id,
                        rgba: pin.base_rgba,
                        width: pin.base_w,
                        height: pin.base_h,
                        x: pin.x,
                        y: pin.y,
                        state: PinRestoreState {
                            scale: pin.scale,
                            opacity: pin.opacity,
                            locked: pin.locked,
                            thumbnail: pin.thumbnail,
                            transform: pin.transform,
                        },
                    });
                    persist_open_pins(mgr);
                    return true;
                }
            }
        }
        false
    });
    removed
}

unsafe fn execute_pin_action(hwnd: HWND, cmd: u32) {
    let key = hwnd.0 as isize;
    if [CMD_ROTATE_CW,CMD_FLIP_H,CMD_FLIP_V,CMD_RESET].contains(&cmd) && PIN_MGR.with(|cell|cell.borrow().as_ref().and_then(|mgr|mgr.pins.get(&key)).is_some_and(|p|p.live.is_some())) {
        let message="请先转为静态贴图，再旋转/翻转/重置；实时区域不跟随窗口";
        PIN_MGR.with(|cell|{if let Some(mgr)=cell.borrow_mut().as_mut(){if let Some(pin)=mgr.pins.get_mut(&key){pin.set_toast(message);paint_pin(pin,&mgr.d2d);}}});
        report(message.into(),true);return;
    }
    match cmd {
        CMD_LIVE_TOGGLE|CMD_LIVE_STATIC=>{
            PIN_MGR.with(|cell|{if let Some(mgr)=cell.borrow_mut().as_mut(){
                let Some(session)=mgr.pins.get(&key).and_then(|p|p.live.as_ref()).map(|p|p.session.clone())else{return;};
                let message=if cmd==CMD_LIVE_STATIC {session.close();if let Some(pin)=mgr.pins.get_mut(&key){pin.live=None;}"已保留最后显示帧，转为静态；将保存快照，重启不自动采集".to_string()}
                else if session.status().running {session.pause("用户已暂停；最后显示帧不是实时画面");session.status().status}
                else {match live_safe(&mgr.pins,session.source()).and_then(|_|session.resume()){Ok(())=>session.status().status,Err(e)=>{session.pause(e.clone());e}}};
                if let Some(pin)=mgr.pins.get_mut(&key){pin.set_toast(message.clone());paint_pin(pin,&mgr.d2d);}
                if cmd==CMD_LIVE_STATIC{persist_open_pins(mgr);}else{update_open_ids(&mgr.pins);}report(message,false);
            }});
        }
        CMD_COPY => {
            // P03: Write to system clipboard first, then show verified success/error toast
            let encoded = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.encode_png()))
            });
            let toast_msg = match encoded {
                Some(Ok(bytes)) => match shot_clipboard::write_png(&bytes) {
                    Ok(()) => "已复制到剪贴板".to_string(),
                    Err(e) => format!("复制失败：{e}"),
                },
                Some(Err(e)) => e,
                None => return,
            };
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            pin.set_toast(toast_msg);
                            paint_pin(pin, &*d2d_ptr);
                        }
                    }
                }
            });
        }
        CMD_SAVE_AS => {
            let png = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key)?.encode_png().ok())
            });
            if let Some(bytes) = png {
                thread::spawn(move || {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("PNG 图像", &["png"])
                        .set_file_name("dockmapper-pin.png")
                        .save_file()
                    {
                        let msg = match std::fs::write(&path, bytes) {
                            Ok(_) => "已保存贴图 PNG".into(),
                            Err(e) => format!("保存失败：{e}"),
                        };
                        let _ = send_cmd(PinCmd::ShowToast {
                            hwnd_key: key,
                            message: msg,
                        });
                    }
                });
            }
        }
        CMD_OCR => trigger_ocr_for_pin(key),
        CMD_COPY_OCR => {PIN_MGR.with(|cell| {
            let mut guard=cell.borrow_mut();if let Some(mgr)=guard.as_mut() {if let Some(pin)=mgr.pins.get_mut(&key) {
                if let (Some(ctx),Some(result))=(APP_CTX.get(),pin.ocr_result.as_ref()) {
                    let delivery=ctx.clipboard.deliver_ocr_text(&ctx.db,&ctx.events,&result.text);
                    let message=delivery.message();report(message.clone(),!delivery.complete());pin.set_toast(message);
                }else{pin.set_toast("尚无 OCR 原文，请先识别");}paint_pin(pin,&mgr.d2d);
            }}
        });}
        CMD_ROTATE_CW | CMD_FLIP_H | CMD_FLIP_V | CMD_THUMBNAIL | CMD_LOCK | CMD_RESET => {
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            match cmd {
                                CMD_ROTATE_CW => {
                                    pin.rotate_90_cw();
                                    pin.set_toast("顺时针旋转 90°");
                                }
                                CMD_FLIP_H => {
                                    pin.flip_horizontal();
                                    pin.set_toast("水平翻转");
                                }
                                CMD_FLIP_V => {
                                    pin.flip_vertical();
                                    pin.set_toast("垂直翻转");
                                }
                                CMD_THUMBNAIL => {
                                    pin.thumbnail = !pin.thumbnail;
                                    pin.set_toast(if pin.thumbnail {
                                        "缩略图模式"
                                    } else {
                                        "恢复原始尺寸"
                                    });
                                }
                                CMD_LOCK => {
                                    pin.locked = !pin.locked;
                                    pin.set_toast(if pin.locked {
                                        "已锁定位置"
                                    } else {
                                        "已解锁"
                                    });
                                }
                                CMD_RESET => {
                                    pin.reset_view();
                                    pin.set_toast("已重置 100%");
                                }
                                _ => {}
                            }
                            paint_pin(pin, &*d2d_ptr);
                            persist_open_pins(mgr);
                        }
                    }
                }
            });
        }
        CMD_PASSTHROUGH => {
            let set_pt = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            pin.passthrough = true;
                            pin.hovered = false;
                            pin.hovered_btn = None;
                            pin.set_toast("点击穿透中（托盘可恢复）");
                            paint_pin(pin, &*d2d_ptr);
                            return true;
                        }
                    }
                }
                false
            });
            if set_pt {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_TRANSPARENT.0 as isize));
            }
        }
        CMD_RESTORE_CLOSED => {
            restore_last_closed_pin();
        }
        CMD_CLOSE => {
            close_single_pin(hwnd);
        }
        CMD_CLOSE_ALL => {
            close_all_pins();
        }
        _ => {}
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE=>{invalidate_live_display();DefWindowProcW(hwnd,msg,wparam,lparam)},
        WM_PIN_CMD => {
            process_pin_commands();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TOAST_TIMER_ID => {
            // A queued command is still serviced if its PostMessage wakeup failed.
            process_pin_commands();
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        refresh_live(mgr);
                        if mgr.save_due.is_some_and(|due| Instant::now() >= due) {
                            persist_open_pins(mgr);
                        }
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        for pin in mgr.pins.values_mut() {
                            if let Some((_, ts)) = &pin.toast {
                                if ts.elapsed() >= Duration::from_millis(1800) {
                                    pin.toast = None;
                                    paint_pin(pin, &*d2d_ptr);
                                }
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn pin_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let key = hwnd.0 as isize;
    match msg {
        WM_DISPLAYCHANGE|WM_DPICHANGED=>{invalidate_live_display();DefWindowProcW(hwnd,msg,wparam,lparam)},
        WM_CLOSE => {
            close_single_pin(hwnd);
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_CAPTURECHANGED => {
            PIN_MGR.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(mgr) = guard.as_mut() {
                        let changed = mgr.pins.get_mut(&key).is_some_and(|pin| {
                            let changed = pin.dragging;
                            pin.dragging = false;
                            changed
                        });
                        if changed {
                            persist_open_pins(mgr);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key)?.hit_toolbar(mx, my))
            });
            if let Some(btn) = hit {
                match btn {
                    ToolbarBtn::Thumbnail => execute_pin_action(hwnd, CMD_THUMBNAIL),
                    ToolbarBtn::Opacity => {
                        PIN_MGR.with(|cell| {
                            if let Ok(mut g) = cell.try_borrow_mut() {
                                if let Some(mgr) = g.as_mut() {
                                    let d2d_ptr = &mgr.d2d as *const D2dContext;
                                    if let Some(pin) = mgr.pins.get_mut(&key) {
                                        pin.opacity = match pin.opacity {
                                            230..=255 => 204, // 80%
                                            175..=229 => 153, // 60%
                                            120..=174 => 102, // 40%
                                            _ => 255,         // 100%
                                        };
                                        let pct =
                                            ((pin.opacity as f32 / 255.0) * 100.0).round() as u32;
                                        pin.set_toast(format!("透明度 {pct}%"));
                                        paint_pin(pin, &*d2d_ptr);
                                        persist_open_pins(mgr);
                                    }
                                }
                            }
                        });
                    }
                    ToolbarBtn::Lock => execute_pin_action(hwnd, CMD_LOCK),
                    ToolbarBtn::Passthrough => execute_pin_action(hwnd, CMD_PASSTHROUGH),
                    ToolbarBtn::Copy => execute_pin_action(hwnd, CMD_COPY),
                    ToolbarBtn::Ocr => execute_pin_action(hwnd, CMD_OCR),
                    ToolbarBtn::Close => execute_pin_action(hwnd, CMD_CLOSE),
                }
                return LRESULT(0);
            }

            let alt_down = GetKeyState(VK_MENU.0 as i32) < 0;
            let captured = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            // P03: Alt+drag always forces moving the pin even when locked
                            if !pin.locked || alt_down {
                                pin.dragging = true;
                                pin.drag_offset = (mx, my);
                                return true;
                            }
                        }
                    }
                }
                false
            });
            if captured {
                let _ = SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut need_track = false;
            let move_to = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if pin.dragging {
                                let mut r = RECT::default();
                                if GetWindowRect(hwnd, &mut r).is_ok() {
                                    pin.x = r.left + (mx - pin.drag_offset.0);
                                    pin.y = r.top + (my - pin.drag_offset.1);
                                    return Some((pin.x, pin.y));
                                }
                            } else {
                                let was_hovered = pin.hovered;
                                let old_btn = pin.hovered_btn;
                                pin.hovered = true;
                                pin.hovered_btn = pin.hit_toolbar(mx, my);
                                if !was_hovered {
                                    need_track = true;
                                }
                                if !was_hovered || old_btn != pin.hovered_btn {
                                    paint_pin(pin, &*d2d_ptr);
                                }
                            }
                        }
                    }
                }
                None
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Some((x, y)) = move_to {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if pin.hovered || pin.hovered_btn.is_some() {
                                pin.hovered = false;
                                pin.hovered_btn = None;
                                paint_pin(pin, &*d2d_ptr);
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let release = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if pin.dragging {
                                pin.dragging = false;
                                return true;
                            }
                        }
                    }
                }
                false
            });
            if release {
                let _ = ReleaseCapture();
                PIN_MGR.with(|cell| {
                    if let Some(mgr) = cell.borrow_mut().as_mut() {
                        persist_open_pins(mgr);
                    }
                });
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let ctrl_down = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if ctrl_down {
                                let step: i32 = if delta > 0 { 25 } else { -25 };
                                pin.opacity = (pin.opacity as i32 + step).clamp(76, 255) as u8;
                                let pct = ((pin.opacity as f32 / 255.0) * 100.0).round() as u32;
                                pin.set_toast(format!("透明度 {pct}%"));
                            } else if pin.locked {
                                pin.set_toast("贴图已锁定，解锁后可缩放");
                            } else {
                                if pin.thumbnail {
                                    pin.thumbnail = false;
                                }
                                let factor = if delta > 0 { 1.1 } else { 0.9 };
                                pin.scale = (pin.scale * factor).clamp(0.2, 4.0);
                            }
                            paint_pin(pin, &*d2d_ptr);
                            mgr.save_due = Some(Instant::now() + Duration::from_millis(350));
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let locked = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.locked))
                    .unwrap_or(false)
            });
            if !locked {
                execute_pin_action(hwnd, CMD_THUMBNAIL);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let locked = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.locked))
                    .unwrap_or(false)
            });
            if !locked {
                close_single_pin(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                let locked = PIN_MGR.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.locked))
                        .unwrap_or(false)
                });
                if !locked {
                    close_single_pin(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (locked, thumbnail, has_archive) = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| {
                        let mgr = g.as_ref()?;
                        let pin = mgr.pins.get(&key)?;
                        Some((pin.locked, pin.thumbnail, !mgr.closed_archive.is_empty()))
                    })
                    .unwrap_or((false, false, false))
            });
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            if let Ok(menu) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_COPY as usize,
                    PCWSTR(w!("复制到剪贴板").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_SAVE_AS as usize,
                    PCWSTR(w!("另存为 PNG...").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_OCR as usize,
                    PCWSTR(w!("离线识别 / 取消 / 重试 OCR").as_ptr()),
                );
                let _=AppendMenuW(menu,MF_STRING,CMD_COPY_OCR as usize,PCWSTR(w!("复制 OCR 原文 / 重试复制（编辑见截图设置）").as_ptr()));
                let live_flags=if PIN_MGR.with(|cell|cell.borrow().as_ref().and_then(|mgr|mgr.pins.get(&key)).is_some_and(|p|p.live.is_some())){MF_STRING}else{MF_STRING|MF_GRAYED};
                let _=AppendMenuW(menu,live_flags,CMD_LIVE_TOGGLE as usize,PCWSTR(w!("实时区域：启动 / 暂停 / 重试").as_ptr()));
                let _=AppendMenuW(menu,live_flags,CMD_LIVE_STATIC as usize,PCWSTR(w!("停止实时并转为静态快照").as_ptr()));
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_ROTATE_CW as usize,
                    PCWSTR(w!("顺时针旋转 90°").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_FLIP_H as usize,
                    PCWSTR(w!("水平翻转").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_FLIP_V as usize,
                    PCWSTR(w!("垂直翻转").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_RESET as usize,
                    PCWSTR(w!("重置 100% 视图").as_ptr()),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_THUMBNAIL as usize,
                    PCWSTR(
                        if thumbnail {
                            w!("退出缩略图模式")
                        } else {
                            w!("切换缩略图模式")
                        }
                        .as_ptr(),
                    ),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_LOCK as usize,
                    PCWSTR(
                        if locked {
                            w!("解锁贴图位置")
                        } else {
                            w!("锁定贴图位置")
                        }
                        .as_ptr(),
                    ),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_PASSTHROUGH as usize,
                    PCWSTR(w!("开启点击穿透").as_ptr()),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(
                    menu,
                    if has_archive {
                        MF_STRING
                    } else {
                        MF_STRING | MF_GRAYED
                    },
                    CMD_RESTORE_CLOSED as usize,
                    PCWSTR(w!("恢复上一个关闭的贴图").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_CLOSE as usize,
                    PCWSTR(w!("关闭此贴图").as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_CLOSE_ALL as usize,
                    PCWSTR(w!("关闭全部贴图").as_ptr()),
                );

                // P04: Group assignment menu items from SQLite pin_groups
                const CMD_GROUP_UNASSIGN: u32 = 2000;
                const CMD_GROUP_BASE: u32 = 2001;
                let groups_list = match APP_CTX
                    .get()
                    .map(|ctx| dock_mapper_core::modules::pin_groups::list_groups(&ctx.db))
                {
                    Some(Ok(groups)) => groups,
                    Some(Err(e)) => {
                        report(e, true);
                        Vec::new()
                    }
                    None => Vec::new(),
                };
                let current_pin_id = PIN_MGR.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p._id.clone()))
                });
                if !groups_list.is_empty() {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                    for (i, grp) in groups_list.iter().enumerate().take(12) {
                        let in_group = current_pin_id
                            .as_deref()
                            .is_some_and(|pid| grp.member_pin_ids.iter().any(|m| m == pid));
                        let label_w: Vec<u16> =
                            format!("{}归入分组：{}", if in_group { "✓ " } else { "" }, grp.name)
                                .encode_utf16()
                                .chain(std::iter::once(0))
                                .collect();
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            (CMD_GROUP_BASE as usize) + i,
                            PCWSTR(label_w.as_ptr()),
                        );
                    }
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        CMD_GROUP_UNASSIGN as usize,
                        PCWSTR(w!("移出当前分组").as_ptr()),
                    );
                }

                let chosen = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                    pt.x,
                    pt.y,
                    Some(0),
                    hwnd,
                    None,
                );
                let _ = DestroyMenu(menu);
                if chosen.as_bool() {
                    let cmd_id = chosen.0 as u32;
                    if cmd_id == CMD_GROUP_UNASSIGN {
                        if let (Some(ctx), Some(pid)) = (APP_CTX.get(), current_pin_id.as_deref()) {
                            let msg = match dock_mapper_core::modules::pin_groups::assign_pin(
                                &ctx.db,
                                &ctx.events,
                                pid,
                                None,
                            ) {
                                Ok(()) => "已移出贴图分组".to_string(),
                                Err(e) => e,
                            };
                            let _ = send_cmd(PinCmd::ShowToast {
                                hwnd_key: key,
                                message: msg,
                            });
                        }
                    } else if cmd_id >= CMD_GROUP_BASE {
                        let idx = (cmd_id - CMD_GROUP_BASE) as usize;
                        if let (Some(ctx), Some(pid), Some(grp)) = (
                            APP_CTX.get(),
                            current_pin_id.as_deref(),
                            groups_list.get(idx),
                        ) {
                            let msg = match dock_mapper_core::modules::pin_groups::assign_pin(
                                &ctx.db,
                                &ctx.events,
                                pid,
                                Some(&grp.id),
                            ) {
                                Ok(()) => format!("已归入分组「{}」", grp.name),
                                Err(e) => e,
                            };
                            let _ = send_cmd(PinCmd::ShowToast {
                                hwnd_key: key,
                                message: msg,
                            });
                        }
                    } else {
                        execute_pin_action(hwnd, cmd_id);
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]mod live_region_tests {
 use super::live_placement;
 use dock_mapper_core::screenshot::live_capture::SourceRegion;
 #[test]fn live_region_placement_stays_outside_source_at_negative_origins_and_scales(){
  for factor in [1_f32,1.5,2.] {
   let source=SourceRegion{x:(-1800.*factor) as i32,y:(100.*factor) as i32,width:(600.*factor) as u32,height:(300.*factor) as u32};
   let area=((-1920.*factor) as i32,0,0,(1080.*factor) as i32);
   let (w,h)=source.output_dimensions();let (x,y,scale)=live_placement(source,w,h,area).unwrap();
   let dw=(w as f32*scale).round() as i32;let dh=(h as f32*scale).round() as i32;
   assert!(!source.intersects(x,y,dw,dh));assert!(x>=area.0&&y>=area.1&&x+dw<=area.2&&y+dh<=area.3);
  }
 }
 #[test]fn full_work_area_source_is_rejected_instead_of_self_capture(){let source=SourceRegion{x:-1920,y:0,width:1920,height:1080};assert!(live_placement(source,720,405,(-1920,0,0,1080)).is_err());}
}
