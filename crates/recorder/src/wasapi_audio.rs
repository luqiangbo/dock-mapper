//! Windows 原生 WASAPI 双轨音频采集（系统声音 Loopback + 麦克风独立采集，模块 R03）。
//!
//! 特性：
//! - 统一请求 48,000 Hz / 2 声道 / 16-bit PCM（启用 `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM` 由系统音频引擎硬件重采样）；
//! - 独立采集系统内录与麦克风双轨，支持实时混音写入 MP4 AAC 音轨，也支持普通录制分轨落盘供回放窗独立调音量/静音；
//! - 无音频设备或权限受限时返回友好中文提示，绝不阻断视频录制。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient,
    IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX,
    eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};

pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u16 = 2;
pub const AUDIO_BITS_PER_SAMPLE: u16 = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioCaptureConfig {
    pub capture_system: bool,
    pub capture_mic: bool,
}

impl AudioCaptureConfig {
    pub fn any_enabled(self) -> bool {
        self.capture_system || self.capture_mic
    }
}

#[derive(Debug, Clone, Default)]
pub struct AudioDeviceAvailability {
    pub has_system_output: bool,
    pub has_microphone: bool,
    pub warning: Option<String>,
}

/// 探测本机默认播放设备（用于系统音 Loopback）与默认麦克风设备，返回友好可用性提示（R03）。
pub fn probe_audio_devices() -> AudioDeviceAvailability {
    unsafe {
        let co_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let res = (|| -> AudioDeviceAvailability {
            let Ok(enumerator) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return AudioDeviceAvailability {
                    has_system_output: false,
                    has_microphone: false,
                    warning: Some("系统音频枚举服务不可用，将仅录制画面".into()),
                };
            };
            let has_sys = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .is_ok();
            let has_mic = enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .is_ok();
            let warning = match (has_sys, has_mic) {
                (false, false) => Some("未检测到可用扬声器与麦克风设备".into()),
                (false, true) => Some("未检测到默认音频输出设备，系统声音录制不可用".into()),
                (true, false) => Some("未检测到默认麦克风设备，麦克风录制不可用".into()),
                (true, true) => None,
            };
            AudioDeviceAvailability {
                has_system_output: has_sys,
                has_microphone: has_mic,
                warning,
            }
        })();
        if co_ok {
            CoUninitialize();
        }
        res
    }
}

/// 单路 WASAPI 音频采集线程句柄（将 48kHz 立体声 `i16` PCM 持续写入共享队列）。
pub struct WasapiTrackHandle {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    buffer: Arc<Mutex<Vec<i16>>>,
    join: Option<JoinHandle<()>>,
}

impl WasapiTrackHandle {
    pub fn start(loopback: bool, paused: Arc<AtomicBool>) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let buffer = Arc::new(Mutex::new(Vec::<i16>::with_capacity(48_000 * 2)));
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let stop_bg = Arc::clone(&stop);
        let paused_bg = Arc::clone(&paused);
        let buf_bg = Arc::clone(&buffer);
        let name = if loopback {
            "wasapi-loopback"
        } else {
            "wasapi-mic"
        };
        let join = thread::Builder::new()
            .name(name.into())
            .spawn(move || run_wasapi_loop(loopback, stop_bg, paused_bg, buf_bg, ready_tx))
            .map_err(|e| format!("启动 WASAPI 线程失败：{e}"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop,
                paused,
                buffer,
                join: Some(join),
            }),
            Ok(Err(msg)) => {
                let _ = join.join();
                Err(msg)
            }
            Err(_) => {
                let _ = join.join();
                Err("WASAPI 音频采集线程意外退出".into())
            }
        }
    }

    pub fn set_paused(&self, p: bool) {
        self.paused.store(p, Ordering::Release);
    }

    /// 取出当前已采集的全部 48kHz 立体声 `i16` PCM 样本（非阻塞）。
    pub fn drain_samples(&self) -> Vec<i16> {
        if let Ok(mut guard) = self.buffer.lock() {
            std::mem::take(&mut *guard)
        } else {
            Vec::new()
        }
    }

    pub fn stop_and_drain(mut self) -> Vec<i16> {
        self.stop.store(true, Ordering::Release);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.drain_samples()
    }
}

impl Drop for WasapiTrackHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn target_wave_format() -> WAVEFORMATEX {
    let block_align = AUDIO_CHANNELS * (AUDIO_BITS_PER_SAMPLE / 8);
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: AUDIO_CHANNELS,
        nSamplesPerSec: AUDIO_SAMPLE_RATE,
        nAvgBytesPerSec: AUDIO_SAMPLE_RATE * u32::from(block_align),
        nBlockAlign: block_align,
        wBitsPerSample: AUDIO_BITS_PER_SAMPLE,
        cbSize: 0,
    }
}

fn run_wasapi_loop(
    loopback: bool,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    buffer: Arc<Mutex<Vec<i16>>>,
    ready_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    let kind_label = if loopback { "系统音频(Loopback)" } else { "麦克风" };
    unsafe {
        if let Err(err) = CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
            let _ = ready_tx.send(Err(format!("{kind_label} COM 初始化失败：{err}")));
            return;
        }
        let res = (|| -> Result<(IAudioClient, IAudioCaptureClient), String> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("创建音频设备枚举器失败：{e}"))?;
            let flow = if loopback { eRender } else { eCapture };
            let device = enumerator
                .GetDefaultAudioEndpoint(flow, eConsole)
                .map_err(|_| format!("未检测到可用的{kind_label}设备"))?;
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("激活{kind_label}客户端失败：{e}"))?;

            let fmt = target_wave_format();
            let mut flags =
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if loopback {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            // 100ms 共享模式环形缓冲（10_000_000 HNS = 1s）
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &fmt, None)
                .map_err(|e| format!("初始化{kind_label}流失败：{e}"))?;
            let capture: IAudioCaptureClient = client
                .GetService()
                .map_err(|e| format!("获取{kind_label}采集接口失败：{e}"))?;
            client
                .Start()
                .map_err(|e| format!("启动{kind_label}采集失败：{e}"))?;
            Ok((client, capture))
        })();

        let (client, capture) = match res {
            Ok(pair) => {
                let _ = ready_tx.send(Ok(()));
                pair
            }
            Err(err) => {
                let _ = ready_tx.send(Err(err));
                CoUninitialize();
                return;
            }
        };

        let channels = AUDIO_CHANNELS as usize;
        while !stop.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(12));
            let is_paused = paused.load(Ordering::Acquire);
            loop {
                let Ok(packet_frames) = capture.GetNextPacketSize() else {
                    break;
                };
                if packet_frames == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                if capture
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                if !is_paused && num_frames > 0 {
                    let sample_count = (num_frames as usize) * channels;
                    if let Ok(mut guard) = buffer.lock() {
                        // 防止消费者滞后导致无限增长（上限 60 秒立体声缓冲）
                        if guard.len() < (AUDIO_SAMPLE_RATE as usize) * channels * 60 {
                            if (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0
                                || data_ptr.is_null()
                            {
                                let next_len = guard.len() + sample_count;
                                guard.resize(next_len, 0);
                            } else {
                                let samples = std::slice::from_raw_parts(
                                    data_ptr as *const i16,
                                    sample_count,
                                );
                                guard.extend_from_slice(samples);
                            }
                        }
                    }
                }
                let _ = capture.ReleaseBuffer(num_frames);
            }
        }

        let _ = client.Stop();
        drop(capture);
        drop(client);
        CoUninitialize();
    }
}

/// 将系统音与麦克风双轨 48kHz 立体声 PCM 按各自音量增益混合为单路 PCM（带软限幅防破音，R03/R04）。
pub fn mix_dual_tracks_pcm(
    sys_pcm: &[i16],
    sys_gain: f32,
    mic_pcm: &[i16],
    mic_gain: f32,
) -> Vec<i16> {
    let len = sys_pcm.len().max(mic_pcm.len());
    if len == 0 {
        return Vec::new();
    }
    let sg = sys_gain.clamp(0.0, 2.0);
    let mg = mic_gain.clamp(0.0, 2.0);
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let s = sys_pcm.get(i).copied().unwrap_or(0) as f32 * sg;
        let m = mic_pcm.get(i).copied().unwrap_or(0) as f32 * mg;
        let mixed = (s + m).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        out.push(mixed);
    }
    out
}

/// 按播放倍速（`0.2..=2.0`）对 48kHz 立体声 PCM 执行线性插值变速重采样（供 R04 回放剪辑导出使用）。
pub fn resample_stereo_pcm_for_speed(pcm: &[i16], speed: f32) -> Vec<i16> {
    let speed = speed.clamp(0.2, 2.0);
    let in_frames = pcm.len() / 2;
    if in_frames == 0 || (speed - 1.0).abs() < 1e-3 {
        return pcm.to_vec();
    }
    let out_frames = ((in_frames as f64) / (speed as f64)).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for of in 0..out_frames {
        let src_pos = (of as f64) * (speed as f64);
        let idx0 = (src_pos.floor() as usize).min(in_frames - 1);
        let idx1 = (idx0 + 1).min(in_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;
        for ch in 0..2 {
            let s0 = pcm[idx0 * 2 + ch] as f32;
            let s1 = pcm[idx1 * 2 + ch] as f32;
            let val = (s0 + (s1 - s0) * frac)
                .round()
                .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            out.push(val);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_track_mix_and_speed_resample_work_accurately() {
        let sys = vec![10_000i16, -10_000, 20_000, -20_000];
        let mic = vec![25_000i16, -5_000];
        let mixed = mix_dual_tracks_pcm(&sys, 1.0, &mic, 1.0);
        // 10000 + 25000 clamps to 32767
        assert_eq!(mixed, vec![32767, -15000, 20000, -20000]);

        // 静音某一轨
        let mic_only = mix_dual_tracks_pcm(&sys, 0.0, &mic, 0.5);
        assert_eq!(mic_only, vec![12500, -2500, 0, 0]);

        // 2.0x 倍速长度减半，0.5x 倍速长度翻倍
        let stereo = vec![1000i16, -1000, 2000, -2000, 3000, -3000, 4000, -4000];
        let fast = resample_stereo_pcm_for_speed(&stereo, 2.0);
        assert_eq!(fast.len(), 4);
        let slow = resample_stereo_pcm_for_speed(&stereo, 0.5);
        assert_eq!(slow.len(), 16);
    }
}
