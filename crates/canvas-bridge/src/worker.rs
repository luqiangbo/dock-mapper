use crate::{
    pixel::{bgra_to_render_image, rgba_to_bgra},
    protocol::*,
};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

#[derive(Default)]
struct State {
    pending: Option<RenderJob>,
    ready: Option<Result<RenderedFrame, String>>,
    requested: u64,
    coalesced_drops: u64,
    shutdown: bool,
}
struct Slot {
    state: Mutex<State>,
    wake: Condvar,
}
pub struct RenderWorkerHandle {
    slot: Arc<Slot>,
    join: Option<JoinHandle<()>>,
}
impl RenderWorkerHandle {
    pub fn spawn(on_ready: impl Fn() + Send + 'static) -> Result<Self, String> {
        let slot = Arc::new(Slot {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        });
        let bg = slot.clone();
        let join = thread::Builder::new()
            .name("figcraft-render".into())
            .spawn(move || {
                let mut retained = figcraft_render::Retained::default();
                loop {
                    let job = {
                        let mut s = match bg.state.lock() {
                            Ok(s) => s,
                            Err(e) => {
                                tracing::warn!("render slot poisoned: {e}");
                                return;
                            }
                        };
                        while s.pending.is_none() && !s.shutdown {
                            s = match bg.wake.wait(s) {
                                Ok(s) => s,
                                Err(e) => {
                                    tracing::warn!("render wait poisoned: {e}");
                                    return;
                                }
                            };
                        }
                        if s.shutdown {
                            return;
                        }
                        match s.pending.take() {
                            Some(j) => j,
                            None => continue,
                        }
                    };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        render(&mut retained, &job)
                    }))
                    .unwrap_or_else(|_| Err("渲染线程发生异常，请重新打开窗口".into()));
                    let mut s = match bg.state.lock() {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::warn!("render result poisoned: {e}");
                            return;
                        }
                    };
                    // 已完成帧仍可按真实 View 重投影；若要求等于最新请求，
                    // 输入比 CPU 渲染快时会一直饥饿，拖节点只剩覆盖框在动。
                    if !s.shutdown {
                        if let Err(e) = &result {
                            tracing::warn!("render failed: {e}");
                        }
                        s.ready = Some(result);
                        drop(s);
                        on_ready();
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            slot,
            join: Some(join),
        })
    }
    pub fn submit(&self, job: RenderJob) -> Result<(), String> {
        job.viewport.validate()?;
        let mut s = self.slot.state.lock().map_err(|_| "渲染队列锁损坏")?;
        if s.shutdown {
            return Err("渲染线程已关闭".into());
        }
        if job.generation <= s.requested {
            return Err("渲染代际必须递增".into());
        }
        s.requested = job.generation;
        if s.pending.replace(job).is_some() {
            s.coalesced_drops = s.coalesced_drops.saturating_add(1);
        }
        self.slot.wake.notify_one();
        Ok(())
    }
    pub fn coalesced_drop_count(&self) -> u64 {
        self.slot
            .state
            .lock()
            .map(|s| s.coalesced_drops)
            .unwrap_or(0)
    }
    pub fn take_ready_frame(&self) -> Result<Option<Result<RenderedFrame, String>>, String> {
        Ok(self
            .slot
            .state
            .lock()
            .map_err(|_| "渲染结果锁损坏")?
            .ready
            .take())
    }
}
fn render(
    retained: &mut figcraft_render::Retained,
    job: &RenderJob,
) -> Result<RenderedFrame, String> {
    let t0 = std::time::Instant::now();
    let vp = job.viewport;
    // Preserve world coverage while bounding CPU raster and texture upload during gestures.
    let preview = if job.quality == RenderQuality::InteractiveLod && job.region_world.is_none() {
        let area = f64::from(vp.viewport_px[0]) * f64::from(vp.viewport_px[1]);
        (1_280_000.0 / area.max(1.0)).sqrt().min(1.0)
    } else {
        1.0
    };
    let scale = vp.zoom as f64 * vp.scale_factor as f64 * preview;
    let view = if let Some(region) = job.region_world.filter(|r| r.w > 0.5 && r.h > 0.5) {
        let pad = 24.0_f64;
        let ox = (region.x as f64 - pad).max(vp.origin_world[0] as f64);
        let oy = (region.y as f64 - pad).max(vp.origin_world[1] as f64);
        let max_w = vp.viewport_px[0].max(1);
        let max_h = vp.viewport_px[1].max(1);
        let w = ((region.w as f64 + pad * 2.0) * scale)
            .ceil()
            .clamp(1.0, max_w as f64) as u32;
        let h = ((region.h as f64 + pad * 2.0) * scale)
            .ceil()
            .clamp(1.0, max_h as f64) as u32;
        figcraft_render::View {
            origin: (ox, oy),
            scale,
            width: w,
            height: h,
        }
    } else {
        figcraft_render::View {
            origin: (vp.origin_world[0] as f64, vp.origin_world[1] as f64),
            scale,
            width: (f64::from(vp.viewport_px[0]) * preview).ceil() as u32,
            height: (f64::from(vp.viewport_px[1]) * preview).ceil() as u32,
        }
    };
    let background = match job.background {
        RenderBackground::PageDefault => None,
        RenderBackground::Transparent => Some(core_session::DocumentColor::TRANSPARENT),
        RenderBackground::SolidRgba8([r, g, b, a]) => {
            Some(core_session::DocumentColor::from_rgba8(r, g, b, a))
        }
    };
    let opts = figcraft_render::Options {
        background,
        skip: job.skip_nodes.clone(),
        lod: job.quality == RenderQuality::InteractiveLod,
        ..Default::default()
    };
    let (_, doc, page) = &job.input;
    let (actual, pix, _) = retained
        .render(doc, *page, &view, &opts)
        .ok_or("FigCraft 无法分配画布帧")?;
    // sRGB 文档下 `to_srgb` 为无操作：跳过整帧 Pixmap 深拷贝（4K 下每帧省去 ~33MB 拷贝）。
    let (width, height, mut bytes) = if doc.color_profile == core_session::ColorProfile::Srgb {
        let bytes = match job.alpha {
            AlphaMode::Premultiplied => pix.data().to_vec(),
            AlphaMode::Straight => figcraft_render::to_rgba8(pix),
        };
        (pix.width(), pix.height(), bytes)
    } else {
        let mut owned = pix.clone();
        figcraft_render::to_srgb(&mut owned, doc.color_profile);
        let bytes = match job.alpha {
            AlphaMode::Premultiplied => owned.data().to_vec(),
            AlphaMode::Straight => figcraft_render::to_rgba8(&owned),
        };
        (owned.width(), owned.height(), bytes)
    };
    rgba_to_bgra(&mut bytes);
    tracing::debug!(
        target: "dock_mapper::capture_perf",
        generation = job.generation,
        width,
        height,
        scoped = job.region_world.is_some(),
        elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
        "figcraft_render 帧光栅化完成"
    );
    Ok(RenderedFrame {
        generation: job.generation,
        actual_view: actual,
        image: bgra_to_render_image(width, height, bytes)?,
    })
}
impl Drop for RenderWorkerHandle {
    fn drop(&mut self) {
        match self.slot.state.lock() {
            Ok(mut s) => {
                s.shutdown = true;
                s.pending = None;
                s.ready = None;
                self.slot.wake.notify_one();
            }
            Err(e) => {
                tracing::warn!("shutdown poisoned render worker: {e}");
                self.slot.state.clear_poison();
                let mut s = e.into_inner();
                s.shutdown = true;
                self.slot.wake.notify_one();
            }
        }
        // 不在 UI 线程 join 正在执行的 CPU 帧；线程只持有 Slot，退出后自动释放 Retained。
        self.join.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_session::SessionPort;
    #[test]
    fn latest_job_wins_and_worker_survives_invalid_submission() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        let worker = RenderWorkerHandle::spawn(move || {
            // 通知合并；接收端释放后不再需要通知。
            match tx.try_send(()) {
                Ok(())
                | Err(std::sync::mpsc::TrySendError::Full(()))
                | Err(std::sync::mpsc::TrySendError::Disconnected(())) => {}
            }
            // 测试控制下一帧何时开始；退出测试时通道断开即放行。
            if gate_rx.recv().is_err() {
                return;
            }
        })
        .unwrap();
        let session = core_session::CoreSession::new();
        let input = session.current_render_input().unwrap();
        let job = RenderJob {
            generation: 1,
            input,
            viewport: ViewportState {
                origin_world: [0.125, 0.25],
                zoom: 1.0,
                viewport_px: [96, 64],
                scale_factor: 1.5,
            },
            region_world: None,
            skip_nodes: Vec::new(),
            quality: RenderQuality::Full,
            alpha: AlphaMode::Straight,
            background: RenderBackground::Transparent,
        };
        let mut invalid = job.clone();
        invalid.viewport.zoom = f32::NAN;
        assert!(worker.submit(invalid).is_err());
        worker.submit(job.clone()).unwrap();
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        // worker 暂停在首帧完成通知：模拟输入持续快于渲染。
        for generation in 2..=25 {
            worker
                .submit(RenderJob {
                    generation,
                    ..job.clone()
                })
                .unwrap();
        }
        assert_eq!(
            worker
                .take_ready_frame()
                .unwrap()
                .unwrap()
                .unwrap()
                .generation,
            1,
            "新请求不能抹去已完成帧，否则持续输入使画面饥饿"
        );
        assert_eq!(
            worker
                .slot
                .state
                .lock()
                .unwrap()
                .pending
                .as_ref()
                .unwrap()
                .generation,
            25
        );
        assert_eq!(
            worker.coalesced_drop_count(),
            23,
            "单槽 latest-wins 应丢弃 23 个过期渲染请求"
        );
        gate_tx.send(()).unwrap();
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        let frame = worker.take_ready_frame().unwrap().unwrap().unwrap();
        assert_eq!(frame.generation, 25);
        assert_eq!(frame.actual_view.scale, 1.5);
        assert!(
            frame
                .image
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .all(|p| p[3] == 0)
        );
        assert!((frame.actual_view.origin.0 * 1.5).fract().abs() < 1e-8);
        gate_tx.send(()).unwrap();
        assert!(
            worker
                .submit(RenderJob {
                    generation: 24,
                    ..job
                })
                .is_err()
        );
    }

    #[test]
    fn page_default_background_preserves_beautify_page_color() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = RenderWorkerHandle::spawn(move || {
            // 通知合并；接收端释放后不再需要通知。
            let _ = tx.try_send(());
        })
        .unwrap();
        let session = core_session::CoreSession::new();
        let frame_id = session
            .inject_screenshot(
                &image::RgbaImage::from_pixel(16, 16, image::Rgba([20, 30, 40, 255])),
                1.0,
                [40.0, 40.0],
            )
            .unwrap();
        session
            .run_command(
                "capture.beautify",
                &format!(r#"{{"frame":{},"preset":"soft"}}"#, frame_id.0),
            )
            .unwrap();
        let input = session.current_render_input().unwrap();
        worker
            .submit(RenderJob {
                generation: 1,
                input,
                viewport: ViewportState {
                    origin_world: [0.0, 0.0],
                    zoom: 1.0,
                    viewport_px: [32, 32],
                    scale_factor: 1.0,
                },
                region_world: None,
                skip_nodes: Vec::new(),
                quality: RenderQuality::Full,
                alpha: AlphaMode::Straight,
                background: RenderBackground::PageDefault,
            })
            .unwrap();
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        let rendered = worker.take_ready_frame().unwrap().unwrap().unwrap();
        let bytes = rendered.image.as_bytes(0).unwrap();
        // (0, 0) is outside the screenshot frame -> rendered with #E8EDF5 (BGRA: F5, ED, E8, FF)
        assert_eq!(bytes[3], 255);
        assert!(bytes[0] > 235 && bytes[1] > 230 && bytes[2] > 220);
    }
}
