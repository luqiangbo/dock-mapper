use super::*;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, mpsc};
use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{
            CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
            IUIAutomationElement, TreeScope_Subtree, UIA_BoundingRectanglePropertyId,
            UIA_CONTROLTYPE_ID, UIA_ControlTypePropertyId, UIA_IsOffscreenPropertyId,
            UIA_NativeWindowHandlePropertyId, UIA_ProcessIdPropertyId,
        },
    },
    core::Interface,
};

const MAX_CACHED_WINDOWS: usize = 12;
const MAX_ELEMENTS_PER_WINDOW: usize = 1500;

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Accessibility::*;

    fn node(bounds: [i32; 4], kind: UIA_CONTROLTYPE_ID, parent: Option<usize>) -> Hit {
        let [left, top, right, bottom] = bounds;
        Hit {
            rect: PhysRect {
                left,
                top,
                right,
                bottom,
            },
            kind,
            parent,
            clipped: false,
        }
    }

    #[test]
    fn semantic_target_wins_over_label_and_rolls_up_only_real_ancestors() {
        for role in [
            UIA_ButtonControlTypeId,
            UIA_EditControlTypeId,
            UIA_ListItemControlTypeId,
        ] {
            let nodes = [
                node([0, 0, 900, 600], UIA_PaneControlTypeId, None),
                node([10, 10, 400, 300], UIA_GroupControlTypeId, Some(0)),
                node([20, 20, 180, 60], role, Some(1)),
                node([60, 30, 130, 50], UIA_TextControlTypeId, Some(2)),
                node([12, 12, 210, 110], UIA_PaneControlTypeId, Some(0)),
            ];
            assert_eq!(ranked_chain(&nodes, 80, 40, 540000), vec![2, 1, 0]);
            assert_eq!(ranked_chain(&nodes, 180, 40, 540000).first(), Some(&4));
        }
    }

    #[test]
    fn image_beats_large_container_and_clipped_overlap() {
        let mut nodes = [
            node([-900, 0, 0, 600], UIA_DocumentControlTypeId, None),
            node([-300, 30, -100, 170], UIA_ImageControlTypeId, Some(0)),
            node([-280, 30, -140, 170], UIA_ImageControlTypeId, Some(0)),
        ];
        nodes[2].clipped = true;
        assert_eq!(ranked_chain(&nodes, -200, 100, 540000), vec![1, 0]);
        assert!(ranked_chain(&nodes, 0, 100, 540000).is_empty());
    }
}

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

#[derive(Clone, Copy)]
struct Hit {
    rect: PhysRect,
    kind: UIA_CONTROLTYPE_ID,
    parent: Option<usize>,
    clipped: bool,
}

impl Hit {
    fn score(self, x: i32, y: i32, window_area: i64) -> i32 {
        use windows::Win32::UI::Accessibility::*;
        // 控件优先于内部文字；巨大的列表项及图片仍允许视觉检测细分。
        let role = if [
            UIA_ButtonControlTypeId,
            UIA_SplitButtonControlTypeId,
            UIA_CheckBoxControlTypeId,
            UIA_RadioButtonControlTypeId,
            UIA_EditControlTypeId,
            UIA_ComboBoxControlTypeId,
            UIA_MenuItemControlTypeId,
            UIA_TabItemControlTypeId,
            UIA_SliderControlTypeId,
            UIA_HyperlinkControlTypeId,
        ]
        .contains(&self.kind)
        {
            110
        } else if [
            UIA_ListItemControlTypeId,
            UIA_DataItemControlTypeId,
            UIA_TreeItemControlTypeId,
        ]
        .contains(&self.kind)
        {
            86
        } else if self.kind == UIA_ImageControlTypeId {
            80
        } else if self.kind == UIA_TextControlTypeId {
            48
        } else {
            16
        };
        let r = self.rect;
        let edge = (x - r.left)
            .min(r.right - 1 - x)
            .min(y - r.top)
            .min(r.bottom - 1 - y);
        let coverage = (r.area() * 40 / window_area.max(1)).min(40) as i32;
        role + edge.clamp(0, 6) - coverage - if self.clipped { 16 } else { 0 }
    }
}

fn ranked_chain(nodes: &[Hit], x: i32, y: i32, window_area: i64) -> Vec<usize> {
    let mut next = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.rect.contains(x, y))
        .max_by_key(|(_, n)| (n.score(x, y, window_area), -n.rect.area()))
        .map(|(i, _)| i);
    let mut chain: Vec<usize> = Vec::new();
    while let Some(i) = next {
        let r = nodes[i].rect;
        if chain.last().is_none_or(|&child| {
            let inner = nodes[child].rect;
            r.left <= inner.left + 2
                && r.top <= inner.top + 2
                && r.right >= inner.right - 2
                && r.bottom >= inner.bottom - 2
                && (inner.left - r.left > 2
                    || inner.top - r.top > 2
                    || r.right - inner.right > 2
                    || r.bottom - inner.bottom > 2)
        }) && r.contains(x, y)
        {
            chain.push(i);
        }
        // 缓存按父节点在前的顺序建立。
        next = nodes[i].parent.filter(|&parent| parent < i);
    }
    chain
}

#[derive(Default)]
struct SessionElementCache {
    generation: u64,
    by_hwnd: HashMap<usize, Arc<[Hit]>>,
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

fn lookup_cached_rects(generation: u64, hwnd: usize) -> Option<Arc<[Hit]>> {
    let guard = element_cache().lock().ok()?;
    if guard.generation != generation {
        return None;
    }
    guard.by_hwnd.get(&hwnd).cloned()
}

fn store_cached_rects(generation: u64, hwnd: usize, rects: Arc<[Hit]>) {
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
    rects: &[Hit],
    candidate: &window_candidates::WindowCandidate,
    generation: u64,
    physical_origin_x: i32,
    physical_origin_y: i32,
    scale_factor: f64,
    px: i32,
    py: i32,
) -> Vec<window_candidates::WindowCandidate> {
    let area = (candidate.width * candidate.height * scale_factor * scale_factor).round() as i64;
    let mut out: Vec<window_candidates::WindowCandidate> = ranked_chain(rects, px, py, area)
        .into_iter()
        .map(|idx| {
            let r = rects[idx].rect;
            window_candidates::WindowCandidate {
                id: format!("element-{generation}-{idx}"),
                hit_score: rects[idx].score(px, py, area),
                x: (r.left - physical_origin_x) as f64 / scale_factor,
                y: (r.top - physical_origin_y) as f64 / scale_factor,
                width: (r.right - r.left) as f64 / scale_factor,
                height: (r.bottom - r.top) as f64 / scale_factor,
                z_index: 0,
                native_handle: 0,
            }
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

fn cached_hit(el: &IUIAutomationElement, bounds: PhysRect) -> Option<Hit> {
    unsafe {
        if el.CachedIsOffscreen().is_ok_and(|v| v.as_bool()) {
            return None;
        }
        let r = el.CachedBoundingRectangle().ok()?;
        let rect = PhysRect {
            left: r.left.max(bounds.left),
            top: r.top.max(bounds.top),
            right: r.right.min(bounds.right),
            bottom: r.bottom.min(bounds.bottom),
        };
        if rect.right - rect.left < 8 || rect.bottom - rect.top < 8 {
            return None;
        }
        Some(Hit {
            rect,
            kind: el.CachedControlType().unwrap_or_default(),
            parent: None,
            clipped: (r.left, r.top, r.right, r.bottom)
                != (rect.left, rect.top, rect.right, rect.bottom),
        })
    }
}

// 桌面坐标查询可能命中截图覆盖窗。只信任能沿真实父链回到目标 HWND 的结果。
fn point_path(
    automation: &IUIAutomation,
    cache: &IUIAutomationCacheRequest,
    hwnd: usize,
    point: POINT,
    bounds: PhysRect,
) -> Option<Vec<Hit>> {
    unsafe {
        let mut el = automation.ElementFromPointBuildCache(point, cache).ok()?;
        if el.CachedProcessId().ok()? as u32 == std::process::id() {
            return None;
        }
        let walker = automation.RawViewWalker().ok()?;
        let mut path = Vec::new();
        for _ in 0..32 {
            if let Some(hit) = cached_hit(&el, bounds)
                && hit.rect.contains(point.x, point.y)
            {
                path.push(hit);
            }
            if el
                .CachedNativeWindowHandle()
                .is_ok_and(|h| h.0 as usize == hwnd)
            {
                if path.len() < 2 {
                    return None;
                }
                path.reverse();
                for (i, node) in path.iter_mut().enumerate() {
                    node.parent = i.checked_sub(1);
                }
                return Some(path);
            }
            el = walker.GetParentElementBuildCache(&el, cache).ok()?;
        }
        None
    }
}

// 只访问已预取的子节点，避免对每个控件执行跨进程调用。
fn collect_cached_tree(
    el: &IUIAutomationElement,
    bounds: PhysRect,
    parent: Option<usize>,
    nodes: &mut Vec<Hit>,
    remaining: &mut usize,
    depth: usize,
) {
    if *remaining == 0 || depth >= 64 {
        return;
    }
    *remaining -= 1;
    let parent = if let Some(mut hit) = cached_hit(el, bounds) {
        hit.parent = parent;
        nodes.push(hit);
        Some(nodes.len() - 1)
    } else {
        parent
    };
    unsafe {
        let Ok(children) = el.GetCachedChildren() else {
            return;
        };
        for i in 0..children.Length().unwrap_or(0) {
            if *remaining == 0 {
                break;
            }
            if let Ok(child) = children.GetElement(i) {
                collect_cached_tree(&child, bounds, parent, nodes, remaining, depth + 1);
            }
        }
    }
}

fn query_hits(
    automation: &IUIAutomation,
    query: &ElementQuery,
    point: POINT,
) -> windows::core::Result<Arc<[Hit]>> {
    let win = &query.candidate;
    let sx = |x: f64| query.physical_origin_x + (x * query.scale_factor).round() as i32;
    let sy = |y: f64| query.physical_origin_y + (y * query.scale_factor).round() as i32;
    let bounds = PhysRect {
        left: sx(win.x).max(query.physical_origin_x),
        top: sy(win.y).max(query.physical_origin_y),
        right: sx(win.x + win.width).min(query.physical_origin_x + query.image_width as i32),
        bottom: sy(win.y + win.height).min(query.physical_origin_y + query.image_height as i32),
    };
    unsafe {
        let cache = automation.CreateCacheRequest()?;
        for property in [
            UIA_BoundingRectanglePropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_ControlTypePropertyId,
            UIA_NativeWindowHandlePropertyId,
            UIA_ProcessIdPropertyId,
        ] {
            cache.AddProperty(property)?;
        }
        if let Some(path) = point_path(automation, &cache, win.native_handle, point, bounds) {
            // 点查询只代表当前坐标，不能将该路径作为整个窗口的缓存。
            return Ok(path.into());
        }
        cache.SetTreeScope(TreeScope_Subtree)?;
        cache.SetTreeFilter(&automation.RawViewCondition()?)?;
        let root =
            automation.ElementFromHandleBuildCache(HWND(win.native_handle as *mut _), &cache)?;
        let mut nodes = Vec::new();
        let mut remaining = MAX_ELEMENTS_PER_WINDOW;
        collect_cached_tree(&root, bounds, None, &mut nodes, &mut remaining, 0);
        let hits: Arc<[Hit]> = nodes.into();
        store_cached_rects(query.generation, win.native_handle, hits.clone());
        Ok(hits)
    }
}

fn run_query(
    automation: &IUIAutomation,
    query: &ElementQuery,
) -> Result<Vec<window_candidates::WindowCandidate>, String> {
    let px = query.physical_origin_x + (query.x * query.scale_factor).round() as i32;
    let py = query.physical_origin_y + (query.y * query.scale_factor).round() as i32;
    let rects = match lookup_cached_rects(query.generation, query.candidate.native_handle) {
        Some(cached) => cached,
        None => query_hits(automation, query, POINT { x: px, y: py }).map_err(|e| e.to_string())?,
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
    pub fn hit_window_candidate(
        &self,
        x: f64,
        y: f64,
    ) -> Option<&window_candidates::WindowCandidate> {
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
            hit_score: 0,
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
        let hit = meta
            .hit_window_candidate(1800. / scale, 150. / scale)
            .unwrap();
        assert_eq!(
            meta.physical_origin_x + (hit.x * meta.scale_factor).round() as i32,
            -220
        );
        assert!(
            meta.hit_window_candidate(1920. / scale, 150. / scale)
                .is_none()
        );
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

/// 首次悬停直接用静态底图找局部边界，返回是否还需后台查询 UIA。
pub fn preview_elements(
    meta: &ElementDetectMeta,
    bgra: Option<&[u8]>,
    x: f64,
    y: f64,
) -> (Vec<window_candidates::WindowCandidate>, bool) {
    let cached = try_query_cached_elements(meta, x, y);
    let window = meta.hit_window_candidate(x, y);
    let needs_query = cached.is_none() && window.is_some();
    let items = cached.unwrap_or_else(|| window.cloned().into_iter().collect());
    let items = match bgra {
        Some(bytes) => refine_candidates_with_visual(meta, items, bytes, x, y),
        None => items,
    };
    (items, needs_query)
}

#[test]
fn cold_preview_finds_button_before_window_enumeration_and_uia() {
    let mut meta = ElementDetectMeta {
        generation: u64::MAX,
        physical_origin_x: -1920,
        physical_origin_y: 0,
        image_width: 300,
        image_height: 150,
        scale_factor: 1.5,
        window_candidates: vec![],
    };
    let mut bgra = vec![0; 300 * 150 * 4];
    for y in 45..90 {
        bgra[(y * 300 + 60) * 4..(y * 300 + 180) * 4].fill(255);
    }
    let (early, query) = preview_elements(&meta, Some(&bgra), 80., 40.);
    assert!(!query);
    assert_eq!(early.len(), 1);
    assert_eq!(
        (early[0].x, early[0].y, early[0].width, early[0].height),
        (40., 30., 80., 30.)
    );
    meta.window_candidates
        .push(window_candidates::WindowCandidate {
            id: "window".into(),
            hit_score: 0,
            native_handle: 42,
            x: 0.,
            y: 0.,
            width: 200.,
            height: 100.,
            z_index: 0,
        });
    let (cold, query) = preview_elements(&meta, Some(&bgra), 80., 40.);
    assert!(query);
    assert_eq!(cold.len(), 2);
    assert_eq!(cold[0].width, 80.);
    assert_eq!(cold[1].native_handle, 42);
    // 同一块像素在完整控件内是装饰，在普通面板内是可选的视觉子框。
    let mut control = meta.window_candidates[0].clone();
    control.native_handle = 0;
    control.hit_score = 100;
    let protected = refine_candidates_with_visual(&meta, vec![control.clone()], &bgra, 80., 40.);
    assert_eq!(protected.len(), 1);
    assert_eq!(protected[0].width, 200.);
    control.hit_score = 20;
    let refined = refine_candidates_with_visual(&meta, vec![control], &bgra, 80., 40.);
    assert_eq!(refined.len(), 2);
    assert!(refined[0].hit_score > refined[1].hit_score);
    let (blank, _) = preview_elements(&meta, Some(&bgra), 10., 10.);
    assert_eq!(blank.len(), 1);
    assert_eq!(blank[0].native_handle, 42);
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
    if !x.is_finite() || !y.is_finite() {
        return items;
    }
    // 视觉边界最高 75 分，完整的高置信控件无需再扫描内部图标或装饰。
    let control_score = items.first().map_or(0, |item| item.hit_score);
    if control_score >= 75 {
        return items;
    }
    let scale = meta.scale_factor;
    let img_px = (x * scale).round() as i32;
    let img_py = (y * scale).round() as i32;
    // 窗口枚举还没完成时，只用底图范围限制局部搜索，不把整屏加入候选。
    let bounds = items.first().map_or(
        (0, 0, meta.image_width as i32, meta.image_height as i32),
        |r| {
            (
                (r.x * scale).round() as i32,
                (r.y * scale).round() as i32,
                ((r.x + r.width) * scale).round() as i32,
                ((r.y + r.height) * scale).round() as i32,
            )
        },
    );
    if let Some((vl, vt, vr, vb)) = visual_element::detect_visual_box_bgra(
        bgra,
        meta.image_width,
        meta.image_height,
        img_px,
        img_py,
        bounds,
    ) {
        let Some((avg, weakest)) = visual_element::perimeter_edge_scores(
            bgra,
            meta.image_width as usize,
            (vl, vt, vr, vb),
            bounds,
        ) else {
            return items;
        };
        let visual_score = (avg * 40.0 + weakest * 35.0).round() as i32;
        if visual_score <= control_score {
            return items;
        }
        items.insert(
            0,
            window_candidates::WindowCandidate {
                id: format!("visual-{}", meta.generation),
                hit_score: visual_score,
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
