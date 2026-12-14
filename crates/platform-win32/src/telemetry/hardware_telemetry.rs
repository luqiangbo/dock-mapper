use windows::{
    Win32::{
        Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
            DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory1,
        },
        System::Performance::{
            PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER,
            PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
            PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhOpenQueryW,
        },
    },
    core::{Interface, PCWSTR, w},
};

#[derive(Clone, Copy, Debug, Default)]
pub struct HardwareSample {
    pub gpu_usage: Option<f32>,
    pub gpu_vram_used_mb: Option<u64>,
    pub gpu_vram_total_mb: Option<u64>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
    pub gpu_vram_percent: Option<f32>,
    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
}

#[derive(Clone, Debug)]
struct PrimaryGpuInfo {
    luid_prefix: String,
    total_bytes: u64,
    use_shared: bool,
    adapter_index: u32,
}

pub struct HardwareSampler {
    pdh_query: isize,
    gpu_counter: isize,
    vram_dedicated_counter: isize,
    vram_shared_counter: isize,
    disk_read_counter: isize,
    disk_write_counter: isize,
    pdh_primed: bool,
    primary_gpu: Option<PrimaryGpuInfo>,
}

impl Default for HardwareSampler {
    fn default() -> Self {
        let mut pdh_query = 0isize;
        let mut gpu_counter = 0isize;
        let mut vram_dedicated_counter = 0isize;
        let mut vram_shared_counter = 0isize;
        let mut disk_read_counter = 0isize;
        let mut disk_write_counter = 0isize;
        unsafe {
            let mut query_handle = Default::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query_handle) == 0 {
                let mut added_any = false;

                // 使用语言无关的 PdhAddEnglishCounterW 采集全部 GPU 引擎（3D / Compute / VideoDecode 等），
                // 避免中文 Windows 本地化名称不匹配或仅 3D 引擎空闲时漏报。
                let mut counter_handle = Default::default();
                if PdhAddEnglishCounterW(
                    query_handle,
                    w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut counter_handle,
                ) == 0
                {
                    gpu_counter = counter_handle.0 as isize;
                    added_any = true;
                }

                let mut dedicated_handle = Default::default();
                if PdhAddEnglishCounterW(
                    query_handle,
                    w!("\\GPU Adapter Memory(*)\\Dedicated Usage"),
                    0,
                    &mut dedicated_handle,
                ) == 0
                {
                    vram_dedicated_counter = dedicated_handle.0 as isize;
                    added_any = true;
                }

                let mut shared_handle = Default::default();
                if PdhAddEnglishCounterW(
                    query_handle,
                    w!("\\GPU Adapter Memory(*)\\Shared Usage"),
                    0,
                    &mut shared_handle,
                ) == 0
                {
                    vram_shared_counter = shared_handle.0 as isize;
                    added_any = true;
                }

                let mut disk_r_handle = Default::default();
                if PdhAddEnglishCounterW(
                    query_handle,
                    w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"),
                    0,
                    &mut disk_r_handle,
                ) == 0
                {
                    disk_read_counter = disk_r_handle.0 as isize;
                    added_any = true;
                }

                let mut disk_w_handle = Default::default();
                if PdhAddEnglishCounterW(
                    query_handle,
                    w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec"),
                    0,
                    &mut disk_w_handle,
                ) == 0
                {
                    disk_write_counter = disk_w_handle.0 as isize;
                    added_any = true;
                }

                if added_any {
                    if (PdhCollectQueryData(query_handle)) != 0 {
                        tracing::warn!("PdhCollectQueryData failed");
                    }
                    pdh_query = query_handle.0 as isize;
                } else if (PdhCloseQuery(query_handle)) != 0 {
                    tracing::warn!("PdhCloseQuery failed");
                }
            }
        }
        Self {
            pdh_query,
            gpu_counter,
            vram_dedicated_counter,
            vram_shared_counter,
            disk_read_counter,
            disk_write_counter,
            pdh_primed: false,
            primary_gpu: detect_primary_gpu(),
        }
    }
}

impl Drop for HardwareSampler {
    fn drop(&mut self) {
        if self.pdh_query != 0 {
            unsafe {
                if (PdhCloseQuery(PDH_HQUERY(self.pdh_query as *mut std::ffi::c_void))) != 0 {
                    tracing::warn!("PdhCloseQuery failed");
                }
            }
            self.pdh_query = 0;
        }
    }
}

impl HardwareSampler {
    pub fn sample(&mut self) -> HardwareSample {
        let pdh_ok = self.collect_pdh_query();
        let gpu_usage = if pdh_ok {
            self.sample_gpu_usage()
        } else {
            None
        };
        let (vram_used_bytes, vram_total_bytes, gpu_vram_percent) =
            self.sample_gpu_vram(pdh_ok);
        let disk_read_bytes_per_sec = if pdh_ok && self.pdh_primed {
            read_pdh_double_scalar(self.disk_read_counter).unwrap_or(0.0)
        } else {
            0.0
        };
        let disk_write_bytes_per_sec = if pdh_ok && self.pdh_primed {
            read_pdh_double_scalar(self.disk_write_counter).unwrap_or(0.0)
        } else {
            0.0
        };
        HardwareSample {
            gpu_usage,
            gpu_vram_used_mb: vram_used_bytes.map(|b| b / (1024 * 1024)),
            gpu_vram_total_mb: vram_total_bytes.map(|b| (b / (1024 * 1024)).max(1)),
            vram_used_bytes,
            vram_total_bytes,
            gpu_vram_percent,
            disk_read_bytes_per_sec,
            disk_write_bytes_per_sec,
        }
    }

    fn collect_pdh_query(&mut self) -> bool {
        if self.pdh_query == 0 {
            return false;
        }
        unsafe {
            let query = PDH_HQUERY(self.pdh_query as *mut std::ffi::c_void);
            PdhCollectQueryData(query) == 0
        }
    }

    fn sample_gpu_usage(&mut self) -> Option<f32> {
        if self.gpu_counter == 0 {
            return self.primary_gpu.as_ref().map(|_| 0.0);
        }
        if !self.pdh_primed {
            self.pdh_primed = true;
            return self.primary_gpu.as_ref().map(|_| 0.0);
        }
        let Some(items) = read_pdh_double_array(self.gpu_counter) else {
            // 物理 GPU 存在但当前无活动 3D/Compute 引擎实例（空载）时明确上报 0.0%，避免误判为 None。
            return self.primary_gpu.as_ref().map(|_| 0.0);
        };
        // 按引擎类型（engtype_3d / engtype_compute / engtype_videodecode 等）分组求和后取最大值，
        // 与 Windows 任务管理器 GPU 总占用口径一致，并兼容集显+独显多适配器。
        let mut by_engine = std::collections::HashMap::<String, f64>::new();
        for (name, val) in items {
            let engine_key = name
                .rsplit_once("engtype_")
                .map(|(_, tail)| tail.to_string())
                .unwrap_or_else(|| "other".to_string());
            *by_engine.entry(engine_key).or_insert(0.0) += val;
        }
        let peak = by_engine.into_values().fold(0.0_f64, f64::max);
        Some(clamp_percent(peak as f32))
    }

    fn sample_gpu_vram(&self, pdh_ok: bool) -> (Option<u64>, Option<u64>, Option<f32>) {
        let Some(primary) = self.primary_gpu.as_ref() else {
            return (None, None, None);
        };
        // 优先使用 DXGI IDXGIAdapter3::QueryVideoMemoryInfo(LOCAL) 获取原生本地显存；
        // 若不可用则回退 PDH GPU Adapter Memory 计数器。
        if let Some((used_bytes, total_bytes)) =
            query_dxgi_local_vram(primary.adapter_index, primary.total_bytes)
        {
            let percent = clamp_percent((used_bytes as f64 / total_bytes.max(1) as f64 * 100.0) as f32);
            return (Some(used_bytes), Some(total_bytes), Some(percent));
        }
        if !pdh_ok {
            return (None, None, None);
        }
        let counter = if primary.use_shared {
            self.vram_shared_counter
        } else {
            self.vram_dedicated_counter
        };
        if counter == 0 {
            return (None, None, None);
        }
        let Some(items) = read_pdh_double_array(counter) else {
            return (None, None, None);
        };
        let used_bytes = select_adapter_vram_bytes(&items, &primary.luid_prefix);
        let total_bytes = primary.total_bytes.max(1);
        let percent = clamp_percent((used_bytes as f64 / total_bytes as f64 * 100.0) as f32);
        (Some(used_bytes), Some(total_bytes), Some(percent))
    }
}

fn read_pdh_double_scalar(counter_handle: isize) -> Option<f64> {
    if counter_handle == 0 {
        return None;
    }
    unsafe {
        let counter = PDH_HCOUNTER(counter_handle as *mut std::ffi::c_void);
        let mut value = PDH_FMT_COUNTERVALUE::default();
        if PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut value) == 0
            && value.CStatus == 0
        {
            let v = value.Anonymous.doubleValue;
            if v.is_finite() && v >= 0.0 {
                return Some(v);
            }
        }
    }
    None
}

fn query_dxgi_local_vram(adapter_index: u32, fallback_total: u64) -> Option<(u64, u64)> {
    unsafe {
        let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
        let adapter1 = factory.EnumAdapters1(adapter_index).ok()?;
        let adapter3: IDXGIAdapter3 = adapter1.cast().ok()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        adapter3
            .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
            .ok()?;
        let total = fallback_total.max(info.Budget).max(1);
        Some((info.CurrentUsage, total))
    }
}

fn read_pdh_double_array(counter_handle: isize) -> Option<Vec<(String, f64)>> {
    if counter_handle == 0 {
        return None;
    }
    unsafe {
        let counter = PDH_HCOUNTER(counter_handle as *mut std::ffi::c_void);
        let mut buffer_size = 0u32;
        let mut item_count = 0u32;
        let status = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut buffer_size,
            &mut item_count,
            None,
        );
        if status != PDH_MORE_DATA || buffer_size == 0 || item_count == 0 {
            return None;
        }
        let elem_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let cap = (buffer_size as usize).div_ceil(elem_size);
        let mut buffer: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = vec![std::mem::zeroed(); cap];
        let status = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut buffer_size,
            &mut item_count,
            Some(buffer.as_mut_ptr()),
        );
        if status != 0 {
            return None;
        }
        let mut out = Vec::with_capacity(item_count as usize);
        for item in buffer.iter().take(item_count as usize) {
            if item.FmtValue.CStatus == 0 {
                let val = item.FmtValue.Anonymous.doubleValue;
                if val.is_finite() && val >= 0.0 {
                    let name = item
                        .szName
                        .to_string()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    out.push((name, val));
                }
            }
        }
        Some(out)
    }
}

fn select_adapter_vram_bytes(items: &[(String, f64)], luid_prefix: &str) -> u64 {
    let mut matched = 0.0f64;
    let mut found_match = false;
    let mut max_val = 0.0f64;
    for (name, val) in items {
        if *val > max_val {
            max_val = *val;
        }
        if !luid_prefix.is_empty() && name.starts_with(luid_prefix) {
            matched += *val;
            found_match = true;
        }
    }
    let chosen = if found_match { matched } else { max_val };
    chosen.max(0.0).round() as u64
}

fn detect_primary_gpu() -> Option<PrimaryGpuInfo> {
    unsafe {
        let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
        let mut best_dedicated: Option<PrimaryGpuInfo> = None;
        let mut best_shared: Option<PrimaryGpuInfo> = None;
        let mut index = 0u32;
        while let Ok(adapter1) = factory.EnumAdapters1(index) {
            let current_index = index;
            index += 1;
            let Ok(desc) = adapter1.GetDesc1() else {
                continue;
            };
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                continue;
            }
            let luid_prefix = format!(
                "luid_0x{:08x}_0x{:08x}",
                desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
            );
            let dedicated = desc.DedicatedVideoMemory as u64;
            if dedicated > 0
                && best_dedicated
                    .as_ref()
                    .is_none_or(|prev| dedicated > prev.total_bytes)
            {
                best_dedicated = Some(PrimaryGpuInfo {
                    luid_prefix: luid_prefix.clone(),
                    total_bytes: dedicated,
                    use_shared: false,
                    adapter_index: current_index,
                });
            }
            let shared = desc.SharedSystemMemory as u64;
            if shared > 0
                && best_shared
                    .as_ref()
                    .is_none_or(|prev| shared > prev.total_bytes)
            {
                best_shared = Some(PrimaryGpuInfo {
                    luid_prefix,
                    total_bytes: shared,
                    use_shared: true,
                    adapter_index: current_index,
                });
            }
        }
        best_dedicated.or(best_shared)
    }
}

pub fn clamp_percent(value: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    (value.clamp(0.0, 100.0) * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_percentages_to_valid_range() {
        assert_eq!(clamp_percent(142.8), 100.0);
        assert_eq!(clamp_percent(-3.2), 0.0);
        assert_eq!(clamp_percent(47.36), 47.4);
    }

    #[test]
    fn selects_matching_adapter_luid_vram_and_falls_back_to_max() {
        let items = vec![
            (
                "luid_0x00000000_0x00010001_phys_0".to_string(),
                512.0 * 1024.0 * 1024.0,
            ),
            (
                "luid_0x00000000_0x00020002_phys_0".to_string(),
                3072.0 * 1024.0 * 1024.0,
            ),
        ];
        assert_eq!(
            select_adapter_vram_bytes(&items, "luid_0x00000000_0x00020002"),
            3072 * 1024 * 1024
        );
        assert_eq!(
            select_adapter_vram_bytes(&items, "luid_0x00000000_0x99999999"),
            3072 * 1024 * 1024
        );
    }
}
