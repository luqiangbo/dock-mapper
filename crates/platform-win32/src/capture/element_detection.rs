use super::*;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, mpsc};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{
            CUIAutomation8, IUIAutomation, IUIAutomation2, TreeScope_Subtree,
            UIA_BoundingRectanglePropertyId, UIA_IsOffscreenPropertyId,
        },
    },
    core::Interface,
};

const MAX_CACHED_WINDOWS: usize = 12;
const MAX_ELEMENTS_PER_WINDOW: usize = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhysRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl PhysRect {
    #[inline]
    fn area(self) -> i64 {
        (self.right - self.left) as i64 * (self.bottom - self.top) as i64
    }

    #[inline]
    fn contains(self, px: i32, py: i32) -> bool {
        px >= self.left && py >= self.top && px < self.right && py < self.bottom
    }
}

#[derive(Default)]
struct SessionElementCache {
    generation: u64,
    by_hwnd: HashMap<usize, Vec<PhysRect>>,
}

fn element_cache() -> &'static Mutex<SessionElementCache> {
    static CACHE: OnceLock<Mutex<SessionElementCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SessionElementCache::default()))
}

/// 退出截图会话时释放已缓存的 UIA 矩形表，遵守常驻内存预算。
pub fn clear_element_cache() {
    if let Ok(mut guard) = element_cache().lock() {
        guard.by_hwnd.clear();
        guard.generation = 0;
    }
}

fn lookup_cached_rects(generation: u64, hwnd: usize) -> Option<Vec<PhysRect>> {
    let guard = element_cache().lock().ok()?;
    if guard.generation != generation {
        return None;
    }
    guard.by_hwnd.get(&hwnd).cloned()
}

fn store_cached_rects(generation: u64, hwnd: usize, rects: Vec<PhysRect>) {
    if let Ok(mut guard) = element_cache().lock() {
        if guard.generation != generation {
            guard.by_hwnd.clear();
            guard.generation = generation;
        }
        if guard.by_hwnd.len() >= MAX_CACHED_WINDOWS && !guard.by_hwnd.contains_key(&hwnd) {
            if let Some(&evict_key) = guard.by_hwnd.keys().next() {
                guard.by_hwnd.remove(&evict_key);
            }
        }
        guard.by_hwnd.insert(hwnd, rects);
    }
}

fn build_hit_candidates(
    rects: &[PhysRect],
    candidate: &window_candidates::WindowCandidate,
    generation: u64,
    physical_origin_x: i32,
    physical_origin_y: i32,
    scale_factor: f64,
    px: i32,
    py: i32,
) -> Vec<window_candidates::WindowCandidate> {
    let mut hits: Vec<PhysRect> = rects
        .iter()
        .copied()
        .filter(|r| r.contains(px, py))
        .collect();
    // 已按面积从小到大排序；去掉高度重合的嵌套容器，保证滚轮每次切换层级都有明显变化
    hits.dedup_by(|a, b| {
        (a.left - b.left).abs() <= 2
            && (a.top - b.top).abs() <= 2
            && (a.right - b.right).abs() <= 2
            && (a.bottom - b.bottom).abs() <= 2
    });
    let mut out: Vec<window_candidates::WindowCandidate> = hits
        .into_iter()
        .enumerate()
        .map(|(idx, r)| window_candidates::WindowCandidate {
            id: format!("element-{generation}-{idx}"),
            x: (r.left - physical_origin_x) as f64 / scale_factor,
            y: (r.top - physical_origin_y) as f64 / scale_factor,
            width: (r.right - r.left) as f64 / scale_factor,
            height: (r.bottom - r.top) as f64 / scale_factor,
            z_index: 0,
            native_handle: 0,
        })
        .collect();
    if out.last().is_none_or(|last| {
        (last.width - candidate.width).abs() > 2.0 || (last.height - candidate.height).abs() > 2.0
    }) {
        out.push(candidate.clone());
    }
    out
}

struct ElementQuery {
    generation: u64,
    x: f64,
    y: f64,
    physical_origin_x: i32,
    physical_origin_y: i32,
    image_width: u32,
    image_height: u32,
    scale_factor: f64,
    candidate: window_candidates::WindowCandidate,
    reply: tokio::sync::oneshot::Sender<Result<Vec<window_candidates::WindowCandidate>, String>>,
}

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn create_automation() -> Result<IUIAutomation, String> {
    unsafe {
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
        automation
            .SetConnectionTimeout(50)
            .map_err(|e| e.to_string())?;
        automation
            .SetTransactionTimeout(50)
            .map_err(|e| e.to_string())?;
        automation.cast().map_err(|e| e.to_string())
    }
}

fn collect_window_rects_batch(
    automation: &IUIAutomation,
    query: &ElementQuery,
) -> Result<Vec<PhysRect>, String> {
    unsafe {
        let root = automation
            .ElementFromHandle(HWND(query.candidate.native_handle as *mut _))
            .map_err(|e| e.to_string())?;
        let cond = automation
            .CreateTrueCondition()
            .map_err(|e| e.to_string())?;
        let cache = automation
            .CreateCacheRequest()
            .map_err(|e| e.to_string())?;
        cache
            .AddProperty(UIA_BoundingRectanglePropertyId)
            .map_err(|e| e.to_string())?;
        cache
            .AddProperty(UIA_IsOffscreenPropertyId)
            .map_err(|e| e.to_string())?;

        // 单次跨进程 COM 调用批量拉取整窗可见子元素矩形（比逐节点 NextSibling RPC 快 10-50 倍）
        let elements = root
            .FindAllBuildCache(TreeScope_Subtree, &cond, &cache)
            .map_err(|e| e.to_string())?;
        let count = elements.Length().unwrap_or(0).max(0) as usize;
        let limit = count.min(MAX_ELEMENTS_PER_WINDOW);

        let scale = query.scale_factor;
        let win_l = query.physical_origin_x + (query.candidate.x * scale).round() as i32;
        let win_t = query.physical_origin_y + (query.candidate.y * scale).round() as i32;
        let win_r = (query.physical_origin_x
            + ((query.candidate.x + query.candidate.width) * scale).round() as i32)
            .min(query.physical_origin_x + query.image_width as i32);
        let win_b = (query.physical_origin_y
            + ((query.candidate.y + query.candidate.height) * scale).round() as i32)
            .min(query.physical_origin_y + query.image_height as i32);

        let mut rects = Vec::with_capacity(limit.min(256));
        for i in 0..limit {
            let Ok(el) = elements.GetElement(i as i32) else {
                continue;
            };
            if el.CachedIsOffscreen().is_ok_and(|flag| flag.as_bool()) {
                continue;
            }
            let Ok(r) = el.CachedBoundingRectangle() else {
                continue;
            };
            let left = r.left.max(win_l);
            let top = r.top.max(win_t);
            let right = r.right.min(win_r);
            let bottom = r.bottom.min(win_b);
            if right - left >= 8 && bottom - top >= 8 {
                rects.push(PhysRect {
                    left,
                    top,
                    right,
                    bottom,
                });
            }
        }
        rects.sort_unstable_by_key(|r| (r.area(), r.left, r.top));
        rects.dedup();
        Ok(rects)
    }
}

fn run_query(
    automation: &IUIAutomation,
    query: &ElementQuery,
) -> Result<Vec<window_candidates::WindowCandidate>, String> {
    let px = query.physical_origin_x + (query.x * query.scale_factor).round() as i32;
    let py = query.physical_origin_y + (query.y * query.scale_factor).round() as i32;
    let hwnd = query.candidate.native_handle;
    let rects = if let Some(cached) = lookup_cached_rects(query.generation, hwnd) {
        cached
    } else {
        let fetched = collect_window_rects_batch(automation, query)?;
        store_cached_rects(query.generation, hwnd, fetched.clone());
        fetched
    };
    Ok(build_hit_candidates(
        &rects,
        &query.candidate,
        query.generation,
        query.physical_origin_x,
        query.physical_origin_y,
        query.scale_factor,
        px,
        py,
    ))
}

fn worker_sender() -> &'static mpsc::SyncSender<ElementQuery> {
    static WORKER: OnceLock<mpsc::SyncSender<ElementQuery>> = OnceLock::new();
    WORKER.get_or_init(|| {
        // Capacity 1 keeps overlapping pointer moves from queuing stale UIA work.
        let (tx, rx) = mpsc::sync_channel::<ElementQuery>(1);
        let spawned = thread::Builder::new()
            .name("dockmapper-uia-worker".into())
            .spawn(move || {
                let com_ready = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
                if let Err(error) = com_ready {
                    let message = error.to_string();
                    while let Ok(query) = rx.recv() {
                        // 接收方已取消或退出时，允许丢弃通道通知。
                        let _ = query.reply.send(Err(message.clone()));
                    }
                    return;
                }
                let _com_guard = ComGuard;
                let mut automation: Option<IUIAutomation> = None;
                while let Ok(query) = rx.recv() {
                    if automation.is_none() {
                        match create_automation() {
                            Ok(instance) => automation = Some(instance),
                            Err(error) => {
                                // 接收方已取消或退出时，允许丢弃通道通知。
                                let _ = query.reply.send(Err(error));
                                continue;
                            }
                        }
                    }
                    let outcome = automation
                        .as_ref()
                        .map(|instance| run_query(instance, &query))
                        .unwrap_or_else(|| Err("UI Automation 实例不可用".into()));
                    if outcome.is_err() {
                        automation = None;
                    }
                    // 接收方已取消或退出时，允许丢弃通道通知。
                    let _ = query.reply.send(outcome);
                }
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "启动 UIA 工作线程失败");
        }
        tx
    })
}

pub async fn query_capture_elements(
    capture: &CaptureData,
    generation: u64,
    x: f64,
    y: f64,
) -> Result<Vec<window_candidates::WindowCandidate>, String> {
    if capture.generation != generation {
        return Err("截图会话已过期".into());
    }
    if !x.is_finite() || !y.is_finite() {
        return Err("元素查询坐标无效".into());
    }
    let candidate = capture
        .window_candidates
        .iter()
        .filter(|c| x >= c.x && y >= c.y && x < c.x + c.width && y < c.y + c.height)
        .min_by_key(|c| c.z_index)
        .cloned();
    let Some(candidate) = candidate else {
        return Ok(Vec::new());
    };
    let fallback = candidate.clone();
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    let query = ElementQuery {
        generation,
        x,
        y,
        physical_origin_x: capture.physical_origin_x,
        physical_origin_y: capture.physical_origin_y,
        image_width: capture.image_width,
        image_height: capture.image_height,
        scale_factor: capture.scale_factor,
        candidate,
        reply: reply_tx,
    };
    match worker_sender().try_send(query) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(_)) => return Ok(vec![fallback]),
        Err(mpsc::TrySendError::Disconnected(_)) => {
            return Err("UI 元素探测线程不可用，请重新启动应用".into());
        }
    }
    let result = tokio::time::timeout(std::time::Duration::from_millis(250), reply_rx).await;
    Ok(match result {
        Ok(Ok(Ok(items))) => items,
        Ok(Ok(Err(error))) => {
            tracing::warn!(%error, "UIA 查询失败，回退到窗口吸附框");
            vec![fallback]
        }
        Ok(Err(error)) => return Err(format!("UI 元素探测任务中断：{error}")),
        Err(error) => {
            tracing::debug!(%error, "UIA 查询超时，回退到窗口吸附框");
            vec![fallback]
        }
    })
}

/// 面向极速截图 RawCapture 的零拷贝 UIA 元素探测（无需 BMP 缓冲）。
#[derive(Clone)]
pub struct ElementDetectMeta {
    pub generation: u64,
    pub physical_origin_x: i32,
    pub physical_origin_y: i32,
    pub image_width: u32,
    pub image_height: u32,
    pub scale_factor: f64,
    pub window_candidates: Vec<window_candidates::WindowCandidate>,
}

impl ElementDetectMeta {
    /// 覆盖窗可能落在另一块屏幕上。候选框保留物理位置，只换算逻辑坐标。
    pub fn set_overlay_scale(&mut self, scale: f64) {
        let ratio = self.scale_factor / scale;
        for rect in &mut self.window_candidates {
            rect.x *= ratio;
            rect.y *= ratio;
            rect.width *= ratio;
            rect.height *= ratio;
        }
        self.scale_factor = scale;
    }

    pub fn from_raw(raw: &capture::RawScreenCapture) -> Self {
        Self {
            generation: raw.generation,
            physical_origin_x: raw.screen.physical_origin_x,
            physical_origin_y: raw.screen.physical_origin_y,
            image_width: raw.frame.width,
            image_height: raw.frame.height,
            scale_factor: raw.scale_factor,
            window_candidates: raw.window_candidates.clone(),
        }
    }

    /// 同步快速命中顶层窗口候选框（用于 0ms 首帧悬停高亮）。
    pub fn hit_window_candidate(&self, x: f64, y: f64) -> Option<&window_candidates::WindowCandidate> {
        self.window_candidates
            .iter()
            .filter(|c| x >= c.x && y >= c.y && x < c.x + c.width && y < c.y + c.height)
            .min_by_key(|c| c.z_index)
    }
}

#[test]
fn mixed_dpi_window_hit_preserves_negative_desktop_origin() {
    let mut meta = ElementDetectMeta {
        generation: 1,
        physical_origin_x: -1920,
        physical_origin_y: -80,
        image_width: 4480,
        image_height: 1600,
        scale_factor: 1.0,
        window_candidates: vec![window_candidates::WindowCandidate {
            id: "external".into(),
            native_handle: 1,
            z_index: 0,
            x: 1700.,
            y: 100.,
            width: 220.,
            height: 300.,
        }],
    };
    for scale in [1.25, 1., 1.25] {
        meta.set_overlay_scale(scale);
        let hit = meta.hit_window_candidate(1800. / scale, 150. / scale).unwrap();
        assert_eq!(meta.physical_origin_x + (hit.x * meta.scale_factor).round() as i32, -220);
        assert!(meta.hit_window_candidate(1920. / scale, 150. / scale).is_none());
    }
}

pub async fn query_elements_meta(
    meta: &ElementDetectMeta,
    x: f64,
    y: f64,
) -> Result<Vec<window_candidates::WindowCandidate>, String> {
    if !x.is_finite() || !y.is_finite() {
        return Err("元素查询坐标无效".into());
    }
    let Some(candidate) = meta.hit_window_candidate(x, y).cloned() else {
        return Ok(Vec::new());
    };
    let fallback = candidate.clone();
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    let query = ElementQuery {
        generation: meta.generation,
        x,
        y,
        physical_origin_x: meta.physical_origin_x,
        physical_origin_y: meta.physical_origin_y,
        image_width: meta.image_width,
        image_height: meta.image_height,
        scale_factor: meta.scale_factor,
        candidate,
        reply: reply_tx,
    };
    match worker_sender().try_send(query) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(_)) => return Ok(vec![fallback]),
        Err(mpsc::TrySendError::Disconnected(_)) => {
            return Err("UI 元素探测线程不可用，请重新启动应用".into());
        }
    }
    let result = tokio::time::timeout(std::time::Duration::from_millis(200), reply_rx).await;
    Ok(match result {
        Ok(Ok(Ok(items))) => items,
        Ok(Ok(Err(error))) => {
            tracing::warn!(%error, "UIA 查询失败，回退到窗口吸附框");
            vec![fallback]
        }
        Ok(Err(error)) => return Err(format!("UI 元素探测任务中断：{error}")),
        Err(error) => {
            tracing::debug!(%error, "UIA 查询超时，回退到窗口吸附框");
            vec![fallback]
        }
    })
}

/// 纯内存同步命中已缓存窗口的 UIA 子元素（命中时 < 0.05ms，零 COM 调用）。
pub fn try_query_cached_elements(
    meta: &ElementDetectMeta,
    x: f64,
    y: f64,
) -> Option<Vec<window_candidates::WindowCandidate>> {
    if !x.is_finite() || !y.is_finite() {
        return Some(Vec::new());
    }
    let candidate = meta.hit_window_candidate(x, y)?;
    let rects = lookup_cached_rects(meta.generation, candidate.native_handle)?;
    let px = meta.physical_origin_x + (x * meta.scale_factor).round() as i32;
    let py = meta.physical_origin_y + (y * meta.scale_factor).round() as i32;
    Some(build_hit_candidates(
        &rects,
        candidate,
        meta.generation,
        meta.physical_origin_x,
        meta.physical_origin_y,
        meta.scale_factor,
        px,
        py,
    ))
}

/// 结合 L3 视觉边缘检测，对 UIA 结果链（或单窗口）做局部视觉矩形补全：
/// 当 UIA 返回的最细元素仍较大（或无子元素）时，在静态 BGRA 底图上识别按钮/卡片/图片并插至链首。
pub fn refine_candidates_with_visual(
    meta: &ElementDetectMeta,
    mut items: Vec<window_candidates::WindowCandidate>,
    bgra: &[u8],
    x: f64,
    y: f64,
) -> Vec<window_candidates::WindowCandidate> {
    let Some(smallest) = items.first() else {
        return items;
    };
    let scale = meta.scale_factor;
    let img_px = (x * scale).round() as i32;
    let img_py = (y * scale).round() as i32;
    let bl = (smallest.x * scale).round() as i32;
    let bt = (smallest.y * scale).round() as i32;
    let br = ((smallest.x + smallest.width) * scale).round() as i32;
    let bb = ((smallest.y + smallest.height) * scale).round() as i32;
    if let Some((vl, vt, vr, vb)) = visual_element::detect_visual_box_bgra(
        bgra,
        meta.image_width,
        meta.image_height,
        img_px,
        img_py,
        (bl, bt, br, bb),
    ) {
        items.insert(
            0,
            window_candidates::WindowCandidate {
                id: format!("visual-{}", meta.generation),
                x: vl as f64 / scale,
                y: vt as f64 / scale,
                width: (vr - vl) as f64 / scale,
                height: (vb - vt) as f64 / scale,
                z_index: 0,
                native_handle: 0,
            },
        );
    }
    items
}

/// 供后台线程直接调用的同步 UIA 元素探测（优先命中内存缓存，未命中时单次批量拉取并缓存）。
pub fn query_elements_meta_blocking(
    meta: &ElementDetectMeta,
    x: f64,
    y: f64,
) -> Result<Vec<window_candidates::WindowCandidate>, String> {
    if !x.is_finite() || !y.is_finite() {
        return Err("元素查询坐标无效".into());
    }
    if let Some(cached) = try_query_cached_elements(meta, x, y) {
        return Ok(cached);
    }
    let Some(candidate) = meta.hit_window_candidate(x, y).cloned() else {
        return Ok(Vec::new());
    };
    let fallback = candidate.clone();
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    let query = ElementQuery {
        generation: meta.generation,
        x,
        y,
        physical_origin_x: meta.physical_origin_x,
        physical_origin_y: meta.physical_origin_y,
        image_width: meta.image_width,
        image_height: meta.image_height,
        scale_factor: meta.scale_factor,
        candidate,
        reply: reply_tx,
    };
    match worker_sender().try_send(query) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(_)) => return Ok(vec![fallback]),
        Err(mpsc::TrySendError::Disconnected(_)) => {
            return Err("UI 元素探测线程不可用，请重新启动应用".into());
        }
    }
    match reply_rx.blocking_recv() {
        Ok(Ok(items)) => Ok(items),
        Ok(Err(error)) => {
            tracing::warn!(%error, "UIA 查询失败，回退到窗口吸附框");
            Ok(vec![fallback])
        }
        Err(error) => Err(format!("UI 元素探测任务中断：{error}")),
    }
}
