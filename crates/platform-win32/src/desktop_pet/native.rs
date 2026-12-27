use super::{
    Command, Pauses, Spec, Status,
    engine::{Engine, Input},
    gpu::{Gpu, Surface},
    guard::Guard,
    model as art,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};
const WAKE: u32 = WM_APP + 91;
pub(super) fn wake(id: u32) {
    if let Err(e) = unsafe { PostThreadMessageW(id, WAKE, WPARAM(0), LPARAM(0)) } {
        tracing::warn!("唤醒桌宠线程失败：{e}");
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
struct NativeWindow(HWND);
impl Drop for NativeWindow {
    fn drop(&mut self) {
        if let Err(e) = unsafe { DestroyWindow(self.0) } {
            tracing::warn!("销毁桌宠窗口失败：{e}");
        }
    }
}
impl NativeWindow {
    fn new(overlay: bool) -> Result<Self, String> {
        unsafe {
            let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module.into(),
                lpszClassName: w!("DockMapper.DesktopPet"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err("注册桌宠窗口类失败".into());
            }
            let extra = if overlay {
                WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
            } else {
                WINDOW_EX_STYLE(0)
            };
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | extra,
                class.lpszClassName,
                w!("DockMapper 桌面宠物"),
                WS_POPUP,
                0,
                0,
                32,
                32,
                None,
                None,
                Some(module.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            let window = Self(hwnd);
            if overlay {
                // Cross-process click-through requires LAYERED + TRANSPARENT;
                // HTTRANSPARENT alone only searches windows on the same thread.
                // Composition still supplies all pixels; no GDI surface is drawn.
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)
                    .map_err(|e| format!("设置桌宠点击穿透失败：{e}"))?;
            }
            Ok(window)
        }
    }
    fn set_exclude_from_capture(&self, exclude: bool) -> Result<(), String> {
        let affinity = if exclude {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(self.0, affinity) }
            .map_err(|e| format!("设置桌宠截屏可见性失败：{e}"))
    }
    fn hide(&self) {
        unsafe {
            let _previous_visibility = ShowWindow(self.0, SW_HIDE);
        }
    }
    fn place(&self, x: f64, y: f64, w: u32, h: u32) -> Result<(), String> {
        unsafe {
            SetWindowPos(
                self.0,
                Some(HWND_TOPMOST),
                x.round() as i32,
                y.round() as i32,
                w as i32,
                h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
        .map_err(|e| e.to_string())
    }
}
struct Visuals {
    gpu: Gpu,
    cat: Surface,
    dot: Surface,
    ball: Surface,
    windows: [NativeWindow; 3],
}
impl Visuals {
    fn new() -> Result<Self, String> {
        let gpu = Gpu::new()?;
        let windows = [
            NativeWindow::new(true)?,
            NativeWindow::new(true)?,
            NativeWindow::new(true)?,
        ];
        let cat = gpu.surface_paced(windows[0].0, true)?;
        let dot = gpu.surface(windows[1].0)?;
        let ball = gpu.surface(windows[2].0)?;
        Ok(Self {
            gpu,
            cat,
            dot,
            ball,
            windows,
        })
    }
    fn hide(&self) {
        for window in &self.windows {
            window.hide();
        }
    }
    fn set_exclude_from_capture(&self, exclude: bool) -> Result<(), String> {
        for window in &self.windows {
            window.set_exclude_from_capture(exclude)?;
        }
        Ok(())
    }
}
struct Worker {
    spec: Spec,
    engine: Engine,
    visuals: Option<Visuals>,
    guard: Option<Guard>,
    pauses: Pauses,
    _control: NativeWindow,
    resource_dir: PathBuf,
    failed: bool,
    input_registered: bool,
    monitor: Option<isize>,
}
impl Worker {
    fn reconcile(&mut self, now: f64) -> Result<(), String> {
        let active = self.spec.enabled && self.pauses.0.is_empty() && !self.failed;
        if !active {
            if self.input_registered {
                unsafe {
                    RegisterRawInputDevices(
                        &[RAWINPUTDEVICE {
                            usUsagePage: 1,
                            usUsage: 2,
                            dwFlags: RIDEV_REMOVE,
                            hwndTarget: HWND::default(),
                        }],
                        std::mem::size_of::<RAWINPUTDEVICE>() as u32,
                    )
                }
                .map_err(|e| format!("停止桌宠输入观察失败：{e}"))?;
                self.input_registered = false;
            }
            if let Some(v) = &self.visuals {
                v.hide();
            }
            if let Some(g) = self.guard.as_mut() {
                g.restore()?;
            }
            self.guard = None;
            if !self.spec.enabled {
                self.visuals = None;
            }
            return Ok(());
        }
        if self.visuals.is_none() {
            self.visuals = Some(Visuals::new()?);
        }
        if let Some(v) = &self.visuals {
            v.set_exclude_from_capture(self.spec.hide_on_capture)?;
        }
        if !self.input_registered {
            // Observe without NOLEGACY/CAPTUREMOUSE: application input continues normally.
            unsafe {
                RegisterRawInputDevices(
                    &[RAWINPUTDEVICE {
                        usUsagePage: 1,
                        usUsage: 2,
                        dwFlags: RIDEV_INPUTSINK,
                        hwndTarget: self._control.0,
                    }],
                    std::mem::size_of::<RAWINPUTDEVICE>() as u32,
                )
            }
            .map_err(|e| format!("观察桌宠鼠标互动失败：{e}"))?;
            self.input_registered = true;
        }
        if self.spec.replace_pointer {
            if self.guard.is_none() {
                self.guard = Some(Guard::start()?);
            }
            self.guard
                .as_mut()
                .expect("guard initialized")
                .replace(&self.resource_dir)?;
        } else {
            self.guard = None;
        }
        self.engine = {
            let mut p = POINT::default();
            unsafe { GetCursorPos(&mut p) }.map_err(|e| e.to_string())?;
            Engine::new(p.x as f64, p.y as f64, now)
        };
        self.monitor = None;

        Ok(())
    }
    fn frame(&mut self, now: f64, dt: f64) -> Result<(u32, String), String> {
        if let Some(g) = &mut self.guard {
            g.health()?;
        }
        let mut pointer = POINT::default();
        unsafe { GetCursorPos(&mut pointer) }.map_err(|e| e.to_string())?;
        self.engine
            .input(Input::Move(pointer.x as f64, pointer.y as f64), now);
        let monitor = unsafe { MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST) };
        let mut mx = 96;
        let mut my = 96;
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut mx, &mut my) }
            .map_err(|e| e.to_string())?;
        let clamped_size = self.spec.size.clamp(50, 150);
        let scale = clamped_size as f64 / 100.0 * mx as f64 / 96.0;
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetMonitorInfoW(monitor, &mut info) }
            .ok()
            .map_err(|e| e.to_string())?;
        let bounds = info.rcMonitor;
        let monitor_key = monitor.0 as isize;
        if self.monitor.is_some_and(|previous| previous != monitor_key) {
            // Disconnected monitor layouts can contain large gaps. Relocate safely instead
            // of animating through an invisible virtual-desktop region with stale velocity.
            self.engine = Engine::new(pointer.x as f64, pointer.y as f64, now);
        }
        self.monitor = Some(monitor_key);
        let work = info.rcWork;
        self.engine.set_work_bounds(
            work.left as f64,
            work.top as f64,
            work.right as f64,
            work.bottom as f64,
            mx as f64 / 96.0,
        );
        self.engine.set_weather(self.spec.weather);
        self.engine
            .set_pet_zone_ratio(f64::from(self.spec.pet_zone_percent) / 100.0);
        let pose = self.engine.step_with_dpi(now, dt, scale, mx as f64 / 96.0);
        self.engine.x = self.engine.x.clamp(bounds.left as f64, bounds.right as f64);
        self.engine.y = self.engine.y.clamp(bounds.top as f64, bounds.bottom as f64);
        let v = self.visuals.as_mut().ok_or("桌宠呈现器未初始化")?;
        let w = (art::WIDTH as f64 * scale).ceil() as u32;
        let h = (art::HEIGHT as f64 * scale).ceil() as u32;
        let left = (self.engine.x - art::ANCHOR[0] as f64 * scale).clamp(
            bounds.left as f64,
            (bounds.right as f64 - w as f64).max(bounds.left as f64),
        );
        let top = (self.engine.y - art::ANCHOR[1] as f64 * scale).clamp(
            bounds.top as f64,
            (bounds.bottom as f64 - h as f64).max(bounds.top as f64),
        );
        let anchor = [
            art::ANCHOR[0] + ((left - left.floor()) / scale) as f32,
            art::ANCHOR[1] + ((top - top.floor()) / scale) as f32,
        ];
        v.gpu.draw_scene(
            &mut v.cat,
            &pose,
            scale as f32,
            false,
            [art::WIDTH, art::HEIGHT],
            anchor,
            false,
        )?;
        v.windows[0].place(left.floor(), top.floor(), w, h)?;
        if let Some(offset) = pose.ball {
            let (bw, bh) = v.gpu.ball(&mut v.ball, scale as f32, pose.ball_rotation)?;
            let bx = (self.engine.x + (offset[0] as f64 - 14.0) * scale).clamp(
                bounds.left as f64,
                (bounds.right as f64 - bw as f64).max(bounds.left as f64),
            );
            let by = (self.engine.y + (offset[1] as f64 - 20.0) * scale).clamp(
                bounds.top as f64,
                (bounds.bottom as f64 - bh as f64).max(bounds.top as f64),
            );
            v.windows[2].place(bx, by, bw, bh)?;
        } else {
            v.windows[2].hide();
        }
        if self.spec.replace_pointer {
            let dpi = mx as f32 / 96.0;
            let (w, h) = v.gpu.dot(&mut v.dot, dpi)?;
            v.windows[1].place(
                pointer.x as f64 - 10.0 * dpi as f64,
                pointer.y as f64 - 10.0 * dpi as f64,
                w,
                h,
            )?;
        } else {
            v.windows[1].hide();
        }
        Ok((pose.hz, pose.action.into()))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.spec.enabled = false;
        if let Err(e) = self.reconcile(0.0) {
            tracing::error!("桌宠退出清理失败：{e}");
        }
    }
}
pub(super) fn run(
    rx: mpsc::Receiver<Command>,
    ready: mpsc::Sender<Result<u32, String>>,
    status: Arc<Mutex<Status>>,
    resource_dir: PathBuf,
) {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let setup = (|| -> Result<Worker, String> {
        com.ok().map_err(|e| e.to_string())?;
        Ok(Worker {
            spec: Spec {
                enabled: false,
                size: 78,
                replace_pointer: false,
                weather: 0,
                hide_on_capture: false,
                pet_zone_percent: 150,
            },
            engine: Engine::new(0.0, 0.0, 0.0),
            visuals: None,
            guard: None,
            pauses: Pauses::default(),
            _control: NativeWindow::new(false)?,
            resource_dir,
            failed: false,
            input_registered: false,
            monitor: None,
        })
    })();
    match setup {
        Err(e) => {
            if ready.send(Err(e)).is_err() {
                tracing::debug!("小狗启动接收端已关闭");
            }
        }
        Ok(mut worker) => {
            let id = unsafe { GetCurrentThreadId() };
            if ready.send(Ok(id)).is_ok() {
                message_loop(&rx, &mut worker, &status);
            }
            drop(worker);
        }
    }
    if com.is_ok() {
        unsafe {
            CoUninitialize();
        }
    }
}
fn message_loop(rx: &mpsc::Receiver<Command>, worker: &mut Worker, status: &Arc<Mutex<Status>>) {
    let start = Instant::now();
    let mut last = 0.0;
    let mut frame_ready = false;
    let mut retry = false;
    loop {
        let mut msg = MSG::default();
        // Drain Windows messages before commands so pause cannot leave stale button events.
        for _ in 0..256 {
            if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                break;
            }
            unsafe {
                if msg.message == WM_INPUT
                    && worker.input_registered
                    && worker.pauses.0.is_empty()
                    && worker.spec.enabled
                {
                    let mut raw = RAWINPUT::default();
                    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
                    let read = GetRawInputData(
                        HRAWINPUT(msg.lParam.0 as *mut _),
                        RID_INPUT,
                        Some((&mut raw as *mut RAWINPUT).cast()),
                        &mut size,
                        std::mem::size_of::<RAWINPUTHEADER>() as u32,
                    );
                    if read == u32::MAX {
                        tracing::warn!("读取桌宠鼠标互动失败：{}", GetLastError().0);
                    } else if read
                        >= (std::mem::size_of::<RAWINPUTHEADER>() + std::mem::size_of::<RAWMOUSE>())
                            as u32
                        && raw.header.dwType == RIM_TYPEMOUSE.0
                    {
                        let time = start.elapsed().as_secs_f64();
                        let mut p = POINT::default();
                        match GetCursorPos(&mut p) {
                            Ok(()) => {
                                worker
                                    .engine
                                    .input(Input::Move(p.x as f64, p.y as f64), time);
                            }
                            Err(e) => tracing::warn!("读取互动光标位置失败：{e}"),
                        }
                        let buttons = raw.data.mouse.Anonymous.Anonymous;
                        if buttons.usButtonFlags as u32 & RI_MOUSE_LEFT_BUTTON_DOWN != 0 {
                            worker.engine.input(Input::Button(true), time);
                        }
                        if buttons.usButtonFlags as u32 & RI_MOUSE_LEFT_BUTTON_UP != 0 {
                            worker.engine.input(Input::Button(false), time);
                        }
                        if buttons.usButtonFlags as u32 & RI_MOUSE_RIGHT_BUTTON_DOWN != 0 {
                            worker.engine.input(Input::RightClick, time);
                        }
                        if buttons.usButtonFlags as u32 & RI_MOUSE_WHEEL != 0 {
                            worker.engine.input(
                                Input::Wheel(buttons.usButtonData as i16 as f64 / 120.0),
                                time,
                            );
                        }
                    }
                }
                let _translated_to_character = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let now = start.elapsed().as_secs_f64();
        loop {
            match rx.try_recv() {
                Ok(Command::Apply(spec, reply)) => {
                    let old_spec = worker.spec.clone();
                    worker.spec = spec;
                    worker.failed = false;
                    let result = worker.reconcile(now).and_then(|_| {
                        if worker.spec.enabled && worker.pauses.0.is_empty() {
                            worker.frame(now, 0.016).map(|_| ())
                        } else {
                            Ok(())
                        }
                    });
                    if let Err(e) = &result {
                        worker.spec = old_spec;
                        if let Err(rollback) = worker.reconcile(now) {
                            tracing::error!("回滚桌宠配置失败：{rollback}");
                            worker.failed = true;
                            if let Err(cleanup) = worker.reconcile(now) {
                                tracing::error!("回滚失败后停止小狗失败：{cleanup}");
                            }
                        }
                        if let Ok(mut s) = status.lock() {
                            s.error = Some(e.clone());
                        }
                    } else {
                        retry = false;
                        if let Ok(mut s) = status.lock() {
                            s.error = None;
                        }
                    }
                    if reply.send(result).is_err() {
                        tracing::debug!("桌宠配置调用方已关闭");
                    }
                    frame_ready = false;
                    last = now;
                }
                Ok(Command::Suspend(id, reason, reply)) => {
                    worker.pauses.0.insert(id, reason);
                    let result = worker.reconcile(now);
                    if result.is_ok() && worker.visuals.is_some() {
                        // Capture may start while the main window is already hidden.
                        // Wait for the overlay removal independently of main-window flushing.
                        crate::window_style::flush_dwm_frames(1);
                    }
                    if reply.send(result).is_err() {
                        tracing::debug!("桌宠暂停调用方已关闭");
                    }
                }
                Ok(Command::Resume(id)) => {
                    worker.pauses.0.remove(&id);
                    if let Err(e) = worker.reconcile(now) {
                        worker.failed = true;
                        if let Err(cleanup) = worker.reconcile(now) {
                            tracing::error!("桌宠恢复失败后的清理错误：{cleanup}");
                        }
                        if let Ok(mut s) = status.lock() {
                            s.error = Some(e);
                        }
                    }
                    frame_ready = false;
                    last = now;
                }
                Err(mpsc::TryRecvError::Disconnected) => return,
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        let active = worker.spec.enabled && worker.pauses.0.is_empty() && !worker.failed;
        if active && frame_ready {
            frame_ready = false;
            match worker.frame(now, now - last) {
                Ok((_hz, action)) => {
                    if let Ok(mut s) = status.lock() {
                        s.action = action;
                        s.error = None;
                    }
                }
                Err(e) => {
                    tracing::error!("{e}");
                    worker.failed = true;
                    if let Err(cleanup) = worker.reconcile(now) {
                        tracing::error!("桌宠错误清理失败：{cleanup}");
                    }
                    worker.visuals = None;
                    if !retry {
                        retry = true;
                        worker.failed = false;
                        if let Err(rebuild) = worker.reconcile(now) {
                            worker.failed = true;
                            tracing::error!("重建桌宠呈现器失败：{rebuild}");
                        }
                    }
                    if let Ok(mut s) = status.lock() {
                        s.error = Some(e);
                    }
                }
            }
            last = now;
        }
        if let Ok(mut s) = status.lock() {
            s.running = worker.spec.enabled && worker.pauses.0.is_empty() && !worker.failed;
            s.paused = worker.pauses.0.values().cloned().collect();
        }
        let active = worker.spec.enabled && worker.pauses.0.is_empty() && !worker.failed;
        let handles = if active {
            worker
                .visuals
                .as_ref()
                .and_then(|v| v.cat.frame_event())
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let wait = unsafe {
            MsgWaitForMultipleObjectsEx(
                if handles.is_empty() {
                    None
                } else {
                    Some(&handles)
                },
                1000,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if wait == WAIT_FAILED {
            let error = format!("等待桌宠呈现时机失败：{}", unsafe { GetLastError() }.0);
            tracing::error!("{error}");
            if let Ok(mut s) = status.lock() {
                s.error = Some(error);
                s.running = false;
            }
            return;
        }
        if !handles.is_empty() && wait == WAIT_OBJECT_0 {
            frame_ready = true;
        }
    }
}
