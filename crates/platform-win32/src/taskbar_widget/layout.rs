//! Pure-Rust taskbar widget layout, safe-zone avoidance, fixed/compact width estimation,
//! 8-item group formatting, zero-speed dimming, and fullscreen false-positive protection.

use crate::events::TelemetryPoint;

pub const DEFAULT_TASK_LIST_GAP: f64 = 8.0;
pub const DEFAULT_TRAY_GAP: f64 = 8.0;
pub const HORIZONTAL_PADDING: f64 = 6.0;
pub const MAX_WIDGET_LOGICAL_HEIGHT: f64 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetItemKind {
    Upload,
    Download,
    Cpu,
    Memory,
    Gpu,
    Vram,
    DiskRead,
    DiskWrite,
}

impl WidgetItemKind {
    pub const ALL: &'static [Self] = &[
        Self::Upload,
        Self::Download,
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::Vram,
        Self::DiskRead,
        Self::DiskWrite,
    ];

    pub fn slot_index(self) -> usize {
        match self {
            Self::Upload => 0,
            Self::Download => 1,
            Self::Cpu => 2,
            Self::Memory => 3,
            Self::Gpu => 4,
            Self::Vram => 5,
            Self::DiskRead => 6,
            Self::DiskWrite => 7,
        }
    }

    pub fn is_percent_metric(self) -> bool {
        matches!(self, Self::Cpu | Self::Memory | Self::Gpu | Self::Vram)
    }

    pub fn is_rate_metric(self) -> bool {
        matches!(
            self,
            Self::Upload | Self::Download | Self::DiskRead | Self::DiskWrite
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetBottomVisual {
    #[default]
    None,
    Bar,
    Sparkline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetGroupSpec {
    pub items: Vec<WidgetItemKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetMemoryMode {
    #[default]
    Percent,
    UsedGb,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskbarWidgetSpec {
    pub enabled: bool,
    pub groups: Vec<WidgetGroupSpec>,
    pub memory_display_mode: WidgetMemoryMode,
    pub vram_display_mode: WidgetMemoryMode,
    pub bottom_visual: WidgetBottomVisual,
    pub dim_zero_speed: bool,
    pub compact_units: bool,
    pub single_row_font_size: f32,
    pub double_row_font_size: f32,
    pub font_weight: u16,
    pub group_gap: f32,
    pub horizontal_offset: i32,
}

impl Default for TaskbarWidgetSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            groups: vec![
                WidgetGroupSpec {
                    items: vec![WidgetItemKind::Upload, WidgetItemKind::Download],
                },
                WidgetGroupSpec {
                    items: vec![WidgetItemKind::Cpu, WidgetItemKind::Memory],
                },
                WidgetGroupSpec {
                    items: vec![WidgetItemKind::Gpu, WidgetItemKind::Vram],
                },
            ],
            memory_display_mode: WidgetMemoryMode::Percent,
            vram_display_mode: WidgetMemoryMode::Percent,
            bottom_visual: WidgetBottomVisual::None,
            dim_zero_speed: true,
            compact_units: true,
            single_row_font_size: 13.0,
            double_row_font_size: 10.5,
            font_weight: 500,
            group_gap: 6.0,
            horizontal_offset: 0,
        }
    }
}

/// Returns `true` when a rate metric is below 1 KB/s (eligible for zero-speed dimming).
pub fn is_zero_speed(bytes_per_sec: f64) -> bool {
    !bytes_per_sec.is_finite() || bytes_per_sec < 1024.0
}

/// Format bytes/sec into compact (`0K` / `45K` / `1.2M` / `1.1G`) or standard (`45.0 KB/s` / `1.2 MB/s`) units.
pub fn format_speed(bytes_per_sec: f64, compact_units: bool) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    let b = if bytes_per_sec.is_finite() && bytes_per_sec > 0.0 {
        bytes_per_sec
    } else {
        0.0
    };
    if compact_units {
        if b < KB {
            "0K".into()
        } else if b < MB {
            let kb = (b / KB).round();
            if kb >= 1000.0 {
                format!("{:.1}M", b / MB)
            } else {
                format!("{kb:.0}K")
            }
        } else if b < GB {
            let mb = b / MB;
            if mb >= 100.0 {
                format!("{mb:.0}M")
            } else {
                format!("{mb:.1}M")
            }
        } else {
            format!("{:.1}G", b / GB)
        }
    } else if b >= GB {
        format!("{:.1} GB/s", b / GB)
    } else if b >= MB {
        let mb = b / MB;
        if mb >= 100.0 {
            format!("{mb:.0} MB/s")
        } else {
            format!("{mb:.1} MB/s")
        }
    } else {
        let kb = b / KB;
        if kb >= 100.0 {
            format!("{kb:.0} KB/s")
        } else {
            format!("{kb:.1} KB/s")
        }
    }
}

/// Format bytes as compact GB string (e.g., `17.2G`, `4.2G`).
pub fn format_bytes_gb(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let gb = bytes as f64 / GB;
    if gb >= 100.0 {
        format!("{gb:.0}G")
    } else {
        format!("{gb:.1}G")
    }
}

/// Format bytes into human-readable session total (e.g., `12.4 MB`, `2.31 GB`).
pub fn format_total_bytes(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 将网速 / 磁盘速率（bytes/sec）按对数刻度平滑映射为 `0.0..=100.0` 视觉百分比，
/// 使小流量清晰可见、高速流量不至于过早顶满。
pub fn log_rate_percent(bytes_per_sec: f64, max_bps: f64) -> f32 {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 || max_bps <= 1024.0 {
        return 0.0;
    }
    let kb = bytes_per_sec / 1024.0;
    let max_kb = max_bps / 1024.0;
    ((1.0 + kb).ln() / (1.0 + max_kb).ln() * 100.0).clamp(0.0, 100.0) as f32
}

/// Format an item's display text, visual percentage (0..=100) for bottom bar/sparkline, and dim flag.
/// When `Gpu` or `Vram` is `None`, always returns `"--"` so the slot is preserved and drawn.
pub fn format_item_value(
    kind: WidgetItemKind,
    point: &TelemetryPoint,
    spec: &TaskbarWidgetSpec,
) -> (String, Option<f32>, bool) {
    const NET_MAX_BPS: f64 = 10.0 * 1024.0 * 1024.0; // 10 MB/s 满刻度
    const DISK_MAX_BPS: f64 = 500.0 * 1024.0 * 1024.0; // 500 MB/s 满刻度
    match kind {
        WidgetItemKind::Upload => {
            let bps = point.net_tx_bytes_per_sec as f64;
            let dim = spec.dim_zero_speed && is_zero_speed(bps);
            (
                format_speed(bps, spec.compact_units),
                Some(log_rate_percent(bps, NET_MAX_BPS)),
                dim,
            )
        }
        WidgetItemKind::Download => {
            let bps = point.net_rx_bytes_per_sec as f64;
            let dim = spec.dim_zero_speed && is_zero_speed(bps);
            (
                format_speed(bps, spec.compact_units),
                Some(log_rate_percent(bps, NET_MAX_BPS)),
                dim,
            )
        }
        WidgetItemKind::DiskRead => {
            let bps = point.disk_read_bytes_per_sec;
            let dim = spec.dim_zero_speed && is_zero_speed(bps);
            (
                format_speed(bps, spec.compact_units),
                Some(log_rate_percent(bps, DISK_MAX_BPS)),
                dim,
            )
        }
        WidgetItemKind::DiskWrite => {
            let bps = point.disk_write_bytes_per_sec;
            let dim = spec.dim_zero_speed && is_zero_speed(bps);
            (
                format_speed(bps, spec.compact_units),
                Some(log_rate_percent(bps, DISK_MAX_BPS)),
                dim,
            )
        }
        WidgetItemKind::Cpu => {
            let pct = point.cpu_percent.clamp(0.0, 100.0);
            (format!("{}%", pct.round() as u32), Some(pct), false)
        }
        WidgetItemKind::Memory => {
            let pct = if point.memory_total_bytes > 0 {
                ((point.memory_used_bytes as f64 / point.memory_total_bytes as f64) * 100.0)
                    .clamp(0.0, 100.0) as f32
            } else if point.mem_total_mb > 0 {
                ((point.mem_used_mb as f64 / point.mem_total_mb as f64) * 100.0)
                    .clamp(0.0, 100.0) as f32
            } else {
                point.memory_percent.clamp(0.0, 100.0)
            };
            let text = match spec.memory_display_mode {
                WidgetMemoryMode::Percent => format!("{}%", pct.round() as u32),
                WidgetMemoryMode::UsedGb => {
                    let bytes = if point.memory_used_bytes > 0 {
                        point.memory_used_bytes
                    } else {
                        point.mem_used_mb.saturating_mul(1_048_576)
                    };
                    format_bytes_gb(bytes)
                }
            };
            (text, Some(pct), false)
        }
        WidgetItemKind::Gpu => match point.gpu_percent {
            Some(v) if v.is_finite() => {
                let pct = v.clamp(0.0, 100.0);
                (format!("{}%", pct.round() as u32), Some(pct), false)
            }
            _ => ("--".into(), None, true),
        },
        WidgetItemKind::Vram => match (point.vram_used_bytes, point.vram_percent) {
            (Some(used), Some(pct)) if pct.is_finite() => {
                let pct = pct.clamp(0.0, 100.0);
                let text = match spec.vram_display_mode {
                    WidgetMemoryMode::Percent => format!("{}%", pct.round() as u32),
                    WidgetMemoryMode::UsedGb => format_bytes_gb(used),
                };
                (text, Some(pct), false)
            }
            _ => ("--".into(), None, true),
        },
    }
}

/// Tight fixed template character budget (guarantees zero horizontal jitter and fits 3 double-row groups cleanly).
fn fixed_template_chars(kind: WidgetItemKind, spec: &TaskbarWidgetSpec) -> f64 {
    match kind {
        WidgetItemKind::Upload | WidgetItemKind::Download => {
            if spec.compact_units {
                4.8 // "999.9M"
            } else {
                8.4 // "999.9 MB/s"
            }
        }
        WidgetItemKind::DiskRead | WidgetItemKind::DiskWrite => {
            if spec.compact_units {
                4.4 // "999M"
            } else {
                8.2 // "999.9 MB/s"
            }
        }
        WidgetItemKind::Memory => match spec.memory_display_mode {
            WidgetMemoryMode::Percent => 3.5, // "100%"
            WidgetMemoryMode::UsedGb => 4.5,  // "99.9G"
        },
        WidgetItemKind::Vram => match spec.vram_display_mode {
            WidgetMemoryMode::Percent => 3.5,
            WidgetMemoryMode::UsedGb => 4.5,
        },
        WidgetItemKind::Cpu | WidgetItemKind::Gpu => 3.5, // "100%"
    }
}

/// Compute stable fixed logical width (at 1.0x DPI) for a single item.
pub fn item_logical_width(
    kind: WidgetItemKind,
    is_double_row: bool,
    spec: &TaskbarWidgetSpec,
) -> f64 {
    let font_px = if is_double_row {
        spec.double_row_font_size as f64
    } else {
        spec.single_row_font_size as f64
    };
    let weight_factor = if spec.font_weight >= 600 { 1.04 } else { 1.0 };
    let icon_px = if is_double_row { 12.5 } else { 15.5 };
    let icon_gap = 2.5;
    let char_w = font_px * 0.56 * weight_factor;
    let chars = fixed_template_chars(kind, spec);
    (icon_px + icon_gap + chars * char_w + 1.5).ceil()
}

pub fn group_logical_width(group: &WidgetGroupSpec, spec: &TaskbarWidgetSpec) -> f64 {
    if group.items.is_empty() {
        return 0.0;
    }
    let is_double = group.items.len() >= 2;
    group
        .items
        .iter()
        .map(|&kind| item_logical_width(kind, is_double, spec))
        .fold(0.0_f64, f64::max)
}

/// Estimate preferred fixed logical width for all configured groups.
pub fn estimate_preferred_width(spec: &TaskbarWidgetSpec) -> f64 {
    if spec.groups.is_empty() {
        return 0.0;
    }
    let sum: f64 = spec.groups.iter().map(|g| group_logical_width(g, spec)).sum();
    let gap = (spec.group_gap as f64).clamp(2.0, 16.0);
    let gaps = gap * (spec.groups.len().saturating_sub(1) as f64);
    HORIZONTAL_PADDING * 2.0 + sum + gaps
}

/// Estimate minimum logical width (enough to display at least the first group cleanly).
pub fn estimate_minimum_width(spec: &TaskbarWidgetSpec) -> f64 {
    let Some(first) = spec.groups.first() else {
        return 0.0;
    };
    HORIZONTAL_PADDING * 2.0 + group_logical_width(first, spec)
}

/// 双行分组垂直居中几何：两行紧凑排布（逻辑行距 1.5px），整体垂直居中于任务栏高度，
/// 含进度条与不含进度条的分组共享完全一致的文字垂直基线。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoubleRowVerticalLayout {
    pub row1_top: i32,
    pub row1_bottom: i32,
    pub row2_top: i32,
    pub row2_bottom: i32,
    pub row1_bar_bottom: i32,
    pub row2_bar_bottom: i32,
}

pub fn compute_double_row_vertical_layout(
    top: i32,
    bottom: i32,
    scale: f64,
    double_font_logical: f32,
    visual: WidgetBottomVisual,
) -> DoubleRowVerticalLayout {
    let total_h = (bottom - top).max(1);
    let row_h = ((double_font_logical as f64 * 1.16) * scale)
        .round()
        .max(10.0) as i32;
    // 只有「极细底条」需要在行下方额外预留槽位；「关闭」与「迷你折线（叠在右侧数字区背景）」保持紧凑双行间距。
    let (bar_h, bar_gap) = match visual {
        WidgetBottomVisual::Bar => (
            (1.8 * scale).round().max(2.0) as i32,
            (1.5 * scale).round().max(1.0) as i32,
        ),
        WidgetBottomVisual::None | WidgetBottomVisual::Sparkline => (0, 0),
    };
    let inter_gap = if visual == WidgetBottomVisual::Bar {
        let desired = bar_gap + bar_h + bar_gap;
        let max_gap = (total_h - row_h * 2 - bar_gap - bar_h).max(bar_h + 1);
        desired.min(max_gap).max(bar_h + 1)
    } else {
        (1.5 * scale).round().max(1.0) as i32
    };
    let block_h = (row_h * 2 + inter_gap + bar_gap + bar_h).min(total_h);
    let start_y = top + ((total_h - block_h) / 2).max(0);
    let row1_top = start_y;
    let row1_bottom = row1_top + row_h;
    let row2_top = row1_bottom + inter_gap;
    let row2_bottom = (row2_top + row_h).min(bottom - bar_h);
    let row1_bar_bottom = (row1_bottom + bar_gap + bar_h).min(row2_top - 1);
    let row2_bar_bottom = (row2_bottom + bar_gap + bar_h).min(bottom);
    DoubleRowVerticalLayout {
        row1_top,
        row1_bottom,
        row2_top,
        row2_bottom,
        row1_bar_bottom,
        row2_bar_bottom,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarAlignment {
    Left,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafeSlotTarget {
    /// Physical screen coordinates `[left, top, right, bottom]`.
    pub screen_rect: [i32; 4],
    /// Physical width in pixels.
    pub width_px: i32,
    /// Physical height in pixels.
    pub height_px: i32,
    /// Physical available safe width in pixels.
    pub available_px: i32,
    /// True when available taskbar space is narrower than preferred width.
    pub constrained: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafeSlotProbe {
    ProbeFailed,
    InsufficientSpace,
    Ready(SafeSlotTarget),
}

/// Compute the physical screen-space safe slot on the Windows taskbar.
pub fn calculate_safe_slot(
    taskbar: [i32; 4],
    tray: [i32; 4],
    task_list: Option<[i32; 4]>,
    alignment: TaskbarAlignment,
    scale: f64,
    preferred_width: f64,
    minimum_width: f64,
    horizontal_offset_logical: i32,
) -> SafeSlotProbe {
    if !scale.is_finite()
        || scale <= 0.0
        || !preferred_width.is_finite()
        || !minimum_width.is_finite()
        || preferred_width <= 0.0
        || taskbar[2] <= taskbar[0]
        || taskbar[3] <= taskbar[1]
        || tray[2] <= tray[0]
        || tray[3] <= tray[1]
    {
        return SafeSlotProbe::ProbeFailed;
    }

    let taskbar_w = taskbar[2] - taskbar[0];
    let taskbar_h = taskbar[3] - taskbar[1];
    let tray_gap_px = (DEFAULT_TRAY_GAP * scale).ceil() as i32;
    let task_list_gap_px = (DEFAULT_TASK_LIST_GAP * scale).ceil() as i32;

    let base_right = tray[0].min(taskbar[2]) - tray_gap_px;

    let fallback_left = match alignment {
        // 放宽 Windows 11 居中任务栏可用左边界至 45%，确保全单行 5 组（含最右侧 GPU）完整显示不被截断。
        TaskbarAlignment::Center => taskbar[0] + ((taskbar_w as f64) * 0.45).round() as i32,
        TaskbarAlignment::Left => taskbar[0] + ((taskbar_w as f64) * 0.30).round() as i32,
    };

    let left = match task_list {
        Some(list) if list[2] > list[0] && list[3] > list[1] => {
            let spans_to_tray = list[2] >= base_right - (16.0 * scale).ceil() as i32;
            if spans_to_tray {
                fallback_left
            } else {
                list[2].max(taskbar[0]) + task_list_gap_px
            }
        }
        _ => fallback_left,
    };

    let available_px = (base_right - left).max(0);
    let preferred_px = (preferred_width * scale).ceil() as i32;
    let minimum_px = (minimum_width.min(preferred_width) * scale).ceil().max(1.0) as i32;
    let width_px = preferred_px.min(available_px);

    if width_px < minimum_px {
        return SafeSlotProbe::InsufficientSpace;
    }

    let target_h_px = ((MAX_WIDGET_LOGICAL_HEIGHT * scale).round() as i32)
        .min(taskbar_h)
        .max(taskbar_h.min(24));
    let height_px = target_h_px.min(taskbar_h).max(1);
    let top = taskbar[1] + ((taskbar_h - height_px) / 2).max(0);

    let offset_px = (horizontal_offset_logical as f64 * scale).round() as i32;
    let raw_left = base_right - width_px + offset_px;
    let slot_left = raw_left.clamp(left, (base_right - width_px).max(left));

    SafeSlotProbe::Ready(SafeSlotTarget {
        screen_rect: [slot_left, top, slot_left + width_px, top + height_px],
        width_px,
        height_px,
        available_px,
        constrained: width_px < preferred_px,
    })
}

/// Physical pixel slot for each rendered group inside the widget client area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedGroupSlot {
    pub group_index: usize,
    pub items: Vec<WidgetItemKind>,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Lay out groups left-to-right within `(width_px, height_px)` at `scale`.
/// Gracefully drops trailing groups if constrained so half-clipped glyphs never appear.
pub fn layout_group_slots(
    spec: &TaskbarWidgetSpec,
    width_px: i32,
    height_px: i32,
    scale: f64,
) -> Vec<RenderedGroupSlot> {
    if width_px <= 0 || height_px <= 0 || !scale.is_finite() || scale <= 0.0 {
        return Vec::new();
    }
    let pad_px = (HORIZONTAL_PADDING * scale).round() as i32;
    let gap_px = ((spec.group_gap as f64).clamp(2.0, 16.0) * scale).round() as i32;
    let mut x = pad_px;
    let max_x = (width_px - pad_px).max(pad_px);
    let mut out = Vec::new();

    for (idx, group) in spec.groups.iter().enumerate() {
        if group.items.is_empty() {
            continue;
        }
        let w = (group_logical_width(group, spec) * scale).round() as i32;
        // 容忍多组分别取整导致的 4px 以内累积舍入误差，避免第 5 组（如全单行 GPU）因差 1~3px 被误丢弃。
        if !out.is_empty() && x + w > max_x + 4 {
            break;
        }
        let right = (x + w).min(max_x);
        out.push(RenderedGroupSlot {
            group_index: idx,
            items: group.items.clone(),
            left: x,
            top: 0,
            right,
            bottom: height_px,
        });
        x = right + gap_px;
    }
    out
}

/// Strict fullscreen window check that excludes normal maximized apps (`WS_MAXIMIZE`),
/// captioned/framed windows (`WS_CAPTION` / `WS_THICKFRAME`), and desktop shell windows.
pub fn is_true_fullscreen_window(
    fg_rect: [i32; 4],
    monitor_rect: [i32; 4],
    window_style: u32,
    is_shell_window: bool,
) -> bool {
    const WS_MAXIMIZE: u32 = 0x0100_0000;
    const WS_CAPTION: u32 = 0x00C0_0000;
    const WS_THICKFRAME: u32 = 0x0004_0000;

    if is_shell_window {
        return false;
    }
    if (window_style & (WS_MAXIMIZE | WS_CAPTION | WS_THICKFRAME)) != 0 {
        return false;
    }
    fg_rect[0] <= monitor_rect[0]
        && fg_rect[1] <= monitor_rect[1]
        && fg_rect[2] >= monitor_rect[2]
        && fg_rect[3] >= monitor_rect[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_three_double_row_groups_fit_cleanly_in_1080p_win11_centered_taskbar() {
        let spec = TaskbarWidgetSpec::default();
        assert_eq!(spec.groups.len(), 3);
        assert_eq!(
            spec.groups[2].items,
            vec![WidgetItemKind::Gpu, WidgetItemKind::Vram]
        );
        let pref = estimate_preferred_width(&spec);
        let min_w = estimate_minimum_width(&spec);
        assert!(pref < 220.0, "default 3 groups should stay compact, got {pref}");

        let probe = calculate_safe_slot(
            [0, 1032, 1920, 1080],
            [1620, 1032, 1920, 1080],
            Some([0, 1032, 1620, 1080]),
            TaskbarAlignment::Center,
            1.0,
            pref,
            min_w,
            0,
        );
        let SafeSlotProbe::Ready(target) = probe else {
            panic!("expected Ready, got {probe:?}");
        };
        let slots = layout_group_slots(&spec, target.width_px, target.height_px, 1.0);
        assert_eq!(slots.len(), 3, "all 3 default groups including [GPU, VRAM] must fit");
        assert_eq!(slots[2].items, vec![WidgetItemKind::Gpu, WidgetItemKind::Vram]);
    }

    #[test]
    fn double_row_vertical_layout_is_tight_centered_and_bar_snugs_text() {
        let lay = compute_double_row_vertical_layout(0, 40, 1.0, 10.5, WidgetBottomVisual::Bar);
        // 第 1 行与第 2 行之间为底部进度条预留独立垂直槽位，零重叠
        let gap = lay.row2_top - lay.row1_bottom;
        assert!((4..=8).contains(&gap), "expected bar-safe gap 4..=8px, got {gap}");
        assert!(
            lay.row1_bar_bottom >= lay.row1_bottom + 2 && lay.row1_bar_bottom < lay.row2_top,
            "row1 bar must stay strictly between row1 and row2: {lay:?}"
        );
        let top_margin = lay.row1_top;
        let bottom_margin = 40 - lay.row2_bar_bottom;
        assert!(
            (top_margin - bottom_margin).abs() <= 2,
            "expected vertically centered double rows + bars: top={top_margin}, bottom={bottom_margin}"
        );
        // 进度条紧贴第 2 行下方，不越界
        assert!(lay.row2_bar_bottom <= 40 && lay.row2_bar_bottom >= lay.row2_bottom + 2);

        // 迷你折线模式叠在数字区背景，保持紧凑双行间距不额外占高
        let spark =
            compute_double_row_vertical_layout(0, 40, 1.0, 10.5, WidgetBottomVisual::Sparkline);
        let spark_gap = spark.row2_top - spark.row1_bottom;
        assert!((1..=2).contains(&spark_gap), "sparkline should keep compact gap, got {spark_gap}");
        assert!(spark.row2_bottom <= 40);

        // 对数网速映射单调递增且 0 -> 0
        assert_eq!(log_rate_percent(0.0, 10_485_760.0), 0.0);
        let p10k = log_rate_percent(10_240.0, 10_485_760.0);
        let p1m = log_rate_percent(1_048_576.0, 10_485_760.0);
        assert!(p10k > 15.0 && p10k < 35.0, "10KB/s -> {p10k}%");
        assert!(p1m > p10k && p1m < 90.0, "1MB/s -> {p1m}%");
    }
}
