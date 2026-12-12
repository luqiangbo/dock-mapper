use super::*;
use std::sync::{OnceLock, mpsc};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2},
    },
    core::Interface,
};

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

fn run_query(
    automation: &IUIAutomation,
    query: &ElementQuery,
) -> Result<Vec<window_candidates::WindowCandidate>, String> {
    unsafe {
        let mut parent = automation
            .ElementFromHandle(HWND(query.candidate.native_handle as *mut _))
            .map_err(|e| e.to_string())?;
        let walker = automation.ControlViewWalker().map_err(|e| e.to_string())?;
        let px = query.physical_origin_x + (query.x * query.scale_factor).round() as i32;
        let py = query.physical_origin_y + (query.y * query.scale_factor).round() as i32;
        let mut result = vec![query.candidate.clone()];
        let started = Instant::now();
        let mut visited = 0;
        for depth in 0..16 {
            if started.elapsed().as_millis() > 180 {
                break;
            }
            let Ok(mut child) = walker.GetFirstChildElement(&parent) else {
                break;
            };
            let mut found = None;
            loop {
                visited += 1;
                if visited > 128 || started.elapsed().as_millis() > 180 {
                    break;
                }
                if let Ok(rect) = child.CurrentBoundingRectangle() {
                    if px >= rect.left && py >= rect.top && px < rect.right && py < rect.bottom {
                        let scale = query.scale_factor;
                        let left = rect.left.max(query.physical_origin_x);
                        let top = rect.top.max(query.physical_origin_y);
                        let right = rect
                            .right
                            .min(query.physical_origin_x + query.image_width as i32);
                        let bottom = rect
                            .bottom
                            .min(query.physical_origin_y + query.image_height as i32);
                        if right - left >= 8 && bottom - top >= 8 {
                            result.push(window_candidates::WindowCandidate {
                                id: format!("element-{}-{depth}", query.generation),
                                x: (left - query.physical_origin_x) as f64 / scale,
                                y: (top - query.physical_origin_y) as f64 / scale,
                                width: (right - left) as f64 / scale,
                                height: (bottom - top) as f64 / scale,
                                z_index: 0,
                                native_handle: 0,
                            });
                            found = Some(child);
                            break;
                        }
                    }
                }
                let Ok(next) = walker.GetNextSiblingElement(&child) else {
                    break;
                };
                child = next;
            }
            let Some(next) = found else {
                break;
            };
            parent = next;
        }
        result.reverse();
        Ok(result)
    }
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

/// 供后台线程直接调用的同步 UIA 元素探测（复用同一 UIA 工作线程，无需调用方持有 tokio 运行时）。
pub fn query_elements_meta_blocking(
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
    match reply_rx.blocking_recv() {
        Ok(Ok(items)) => Ok(items),
        Ok(Err(error)) => {
            tracing::warn!(%error, "UIA 查询失败，回退到窗口吸附框");
            Ok(vec![fallback])
        }
        Err(error) => Err(format!("UI 元素探测任务中断：{error}")),
    }
}
