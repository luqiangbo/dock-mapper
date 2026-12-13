//! Pure-Rust taskbar widget layout, safe-zone avoidance, dynamic width estimation,
//! compact value formatting, and hit-testing.

use crate::events::TelemetryPoint;

pub const DEFAULT_TASK_LIST_GAP: f64 = 8.0;
pub const DEFAULT_TRAY_GAP: f64 = 8.0;
pub const HORIZONTAL_PADDING: f64 = 6.0;
pub const ITEM_GAP: f64 = 6.0;
pub const MAX_WIDGET_LOGICAL_HEIGHT: f64 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetItemKind {
    Network,
    Cpu,
    Memory,
    Gpu,
    ScreenshotAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetItemSpec {
    pub kind: WidgetItemKind,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskbarWidgetSpec {
    pub enabled: bool,
    pub items: Vec<WidgetItemSpec>,
}

impl Default for TaskbarWidgetSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            items: vec![
                WidgetItemSpec {
                    kind: WidgetItemKind::Network,
                    visible: true,
                },
                WidgetItemSpec {
                    kind: WidgetItemKind::Cpu,
                    visible: true,
                },
                WidgetItemSpec {
                    kind: WidgetItemKind::Memory,
                    visible: true,
                },
                WidgetItemSpec {
                    kind: WidgetItemKind::Gpu,
                    visible: true,
                },
                WidgetItemSpec {
                    kind: WidgetItemKind::ScreenshotAction,
                    visible: true,
                },
            ],
        }
    }
}

impl TaskbarWidgetSpec {
    pub fn visible_items(&self) -> Vec<WidgetItemKind> {
        self.items
            .iter()
            .filter(|item| item.visible)
            .map(|item| item.kind)
            .collect()
    }
}

/// Logical width (at 1.0x DPI) reserved for each item so numeric values never jitter.
pub fn item_logical_width(kind: WidgetItemKind) -> f64 {
    match kind {
        WidgetItemKind::Network => 88.0,
        WidgetItemKind::Cpu => 62.0,
        WidgetItemKind::Memory => 66.0,
        WidgetItemKind::Gpu => 62.0,
        WidgetItemKind::ScreenshotAction => 28.0,
    }
}

/// Estimate preferred logical width for the currently visible items.
pub fn estimate_preferred_width(items: &[WidgetItemSpec]) -> f64 {
    let visible: Vec<WidgetItemKind> = items
        .iter()
        .filter(|item| item.visible)
        .map(|item| item.kind)
        .collect();
    if visible.is_empty() {
        return 0.0;
    }
    let sum: f64 = visible.iter().map(|&kind| item_logical_width(kind)).sum();
    let gaps = ITEM_GAP * (visible.len().saturating_sub(1) as f64);
    HORIZONTAL_PADDING * 2.0 + sum + gaps
}

/// Estimate minimum logical width (enough to display at least the first visible item cleanly).
pub fn estimate_minimum_width(items: &[WidgetItemSpec]) -> f64 {
    let Some(first) = items.iter().find(|item| item.visible) else {
        return 0.0;
    };
    HORIZONTAL_PADDING * 2.0 + item_logical_width(first.kind)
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
///
/// Mirrors the proven `main` branch `widget_layout.rs` geometry:
/// - Places the widget immediately to the left of `TrayNotifyWnd` with `DEFAULT_TRAY_GAP`;
/// - Respects `MSTaskListWClass` right edge + `DEFAULT_TASK_LIST_GAP` when available;
/// - On Windows 11 centered/XAML taskbars where `MSTaskListWClass` may be absent or span
///   all the way to `TrayNotifyWnd`, falls back to a conservative right-hand safe zone
///   that avoids centered taskbar icons.
pub fn calculate_safe_slot(
    taskbar: [i32; 4],
    tray: [i32; 4],
    task_list: Option<[i32; 4]>,
    alignment: TaskbarAlignment,
    scale: f64,
    preferred_width: f64,
    minimum_width: f64,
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

    let right = tray[0].min(taskbar[2]) - tray_gap_px;

    let fallback_left = match alignment {
        // Windows 11 centered taskbar: keep clear of centered icons (conservative 58% mark).
        TaskbarAlignment::Center => taskbar[0] + ((taskbar_w as f64) * 0.58).round() as i32,
        // Windows 10 / Windows 11 left-aligned taskbar: keep clear of Start/Search/pinned apps.
        TaskbarAlignment::Left => taskbar[0] + ((taskbar_w as f64) * 0.35).round() as i32,
    };

    let left = match task_list {
        Some(list) if list[2] > list[0] && list[3] > list[1] => {
            // In Windows 11 XAML taskbar, MSTaskListWClass can stretch right up to TrayNotifyWnd.
            // If it spans past 90% of the tray left edge, treat it as full-span container and use alignment fallback.
            let spans_to_tray = list[2] >= right - (16.0 * scale).ceil() as i32;
            if spans_to_tray {
                fallback_left
            } else {
                list[2].max(taskbar[0]) + task_list_gap_px
            }
        }
        _ => fallback_left,
    };

    let available_px = (right - left).max(0);
    let preferred_px = (preferred_width * scale).ceil() as i32;
    let minimum_px = (minimum_width.min(preferred_width) * scale).ceil().max(1.0) as i32;
    let width_px = preferred_px.min(available_px);

    if width_px < minimum_px {
        return SafeSlotProbe::InsufficientSpace;
    }

    // Match taskbar height cleanly (leave at most 4 logical px vertical breathing room, clamped to taskbar_h).
    let target_h_px = ((MAX_WIDGET_LOGICAL_HEIGHT * scale).round() as i32)
        .min(taskbar_h)
        .max(taskbar_h.min(24));
    let height_px = target_h_px.min(taskbar_h).max(1);
    let top = taskbar[1] + ((taskbar_h - height_px) / 2).max(0);
    let slot_left = right - width_px;

    SafeSlotProbe::Ready(SafeSlotTarget {
        screen_rect: [slot_left, top, right, top + height_px],
        width_px,
        height_px,
        constrained: width_px < preferred_px,
    })
}

/// Physical pixel slot for each rendered item inside the widget client area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderedItemSlot {
    pub kind: WidgetItemKind,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Lay out visible items from left to right within `(width_px, height_px)` at `scale`.
/// Stops adding items that would overflow `width_px` so clipped halves never appear.
pub fn layout_item_slots(
    items: &[WidgetItemSpec],
    width_px: i32,
    height_px: i32,
    scale: f64,
) -> Vec<RenderedItemSlot> {
    if width_px <= 0 || height_px <= 0 || !scale.is_finite() || scale <= 0.0 {
        return Vec::new();
    }
    let pad_px = (HORIZONTAL_PADDING * scale).round() as i32;
    let gap_px = (ITEM_GAP * scale).round() as i32;
    let mut x = pad_px;
    let max_x = (width_px - pad_px).max(pad_px);
    let mut out = Vec::new();

    for item in items.iter().filter(|item| item.visible) {
        let w = (item_logical_width(item.kind) * scale).round() as i32;
        if !out.is_empty() && x + w > max_x {
            break;
        }
        let right = (x + w).min(max_x);
        out.push(RenderedItemSlot {
            kind: item.kind,
            left: x,
            top: 0,
            right,
            bottom: height_px,
        });
        x = right + gap_px;
    }
    out
}

/// Format bytes/sec into a compact fixed-width-friendly string (`KB/s` or `MB/s`).
pub fn format_compact_speed(bytes_per_sec: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    let b = bytes_per_sec as f64;
    if b >= MB {
        let mb = b / MB;
        if mb >= 100.0 {
            format!("{mb:>4.0} MB/s")
        } else if mb >= 10.0 {
            format!("{mb:>4.1} MB/s")
        } else {
            format!("{mb:>4.2} MB/s")
        }
    } else {
        let kb = b / KB;
        if kb >= 100.0 {
            format!("{kb:>4.0} KB/s")
        } else {
            format!("{kb:>4.1} KB/s")
        }
    }
}

pub fn format_cpu_percent(point: &TelemetryPoint) -> String {
    let pct = point.cpu_percent.clamp(0.0, 100.0).round() as u32;
    format!("CPU {pct:>2}%")
}

pub fn format_memory_percent(point: &TelemetryPoint) -> String {
    let pct = if point.mem_total_mb > 0 {
        ((point.mem_used_mb as f64 / point.mem_total_mb as f64) * 100.0)
            .clamp(0.0, 100.0)
            .round() as u32
    } else {
        0
    };
    format!("MEM {pct:>2}%")
}

pub fn format_gpu_percent(point: &TelemetryPoint) -> String {
    match point.gpu_percent {
        Some(v) if v.is_finite() => {
            let pct = v.clamp(0.0, 100.0).round() as u32;
            format!("GPU {pct:>2}%")
        }
        _ => "GPU --%".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_width_updates_with_visible_item_count() {
        let mut spec = TaskbarWidgetSpec::default();
        let full_w = estimate_preferred_width(&spec.items);
        assert!(full_w > 300.0);

        spec.items[3].visible = false; // hide GPU
        let without_gpu = estimate_preferred_width(&spec.items);
        assert!(without_gpu < full_w);

        for item in &mut spec.items {
            item.visible = false;
        }
        assert_eq!(estimate_preferred_width(&spec.items), 0.0);
        assert_eq!(estimate_minimum_width(&spec.items), 0.0);
    }

    #[test]
    fn safe_slot_avoids_tray_and_task_list_at_standard_and_high_dpi() {
        // 1080p @ 100% DPI with classic task list & tray
        let probe = calculate_safe_slot(
            [0, 1032, 1920, 1080],
            [1680, 1032, 1920, 1080],
            Some([640, 1032, 1280, 1080]),
            TaskbarAlignment::Left,
            1.0,
            320.0,
            80.0,
        );
        let SafeSlotProbe::Ready(slot) = probe else {
            panic!("expected Ready, got {probe:?}");
        };
        assert_eq!(slot.width_px, 320);
        assert_eq!(slot.screen_rect[2], 1672); // 1680 - 8px tray gap
        assert_eq!(slot.screen_rect[0], 1352);
        assert!(slot.screen_rect[0] >= 1288); // clears task_list right + 8px
        assert!(!slot.constrained);

        // 4K @ 200% DPI
        let probe_4k = calculate_safe_slot(
            [0, 2064, 3840, 2160],
            [3300, 2064, 3840, 2160],
            Some([1200, 2064, 2400, 2160]),
            TaskbarAlignment::Left,
            2.0,
            320.0,
            80.0,
        );
        let SafeSlotProbe::Ready(slot_4k) = probe_4k else {
            panic!("expected Ready at 200% DPI, got {probe_4k:?}");
        };
        assert_eq!(slot_4k.width_px, 640);
        assert_eq!(slot_4k.screen_rect[2], 3284); // 3300 - 16px
        assert!(slot_4k.screen_rect[1] >= 2064 && slot_4k.screen_rect[3] <= 2160);
    }

    #[test]
    fn centered_win11_taskbar_avoids_center_icons_when_task_list_spans_full_width() {
        // Win11 XAML: MSTaskListWClass stretches right up to TrayNotifyWnd
        let probe = calculate_safe_slot(
            [0, 1032, 1920, 1080],
            [1680, 1032, 1920, 1080],
            Some([0, 1032, 1680, 1080]),
            TaskbarAlignment::Center,
            1.0,
            320.0,
            80.0,
        );
        let SafeSlotProbe::Ready(slot) = probe else {
            panic!("expected Ready for Win11 centered taskbar, got {probe:?}");
        };
        // Conservative center avoidance starts at ~58% of 1920 = 1114
        assert!(slot.screen_rect[0] >= 1114);
        assert_eq!(slot.screen_rect[2], 1672);
        assert_eq!(slot.width_px, 320);
    }

    #[test]
    fn insufficient_space_hides_widget_cleanly() {
        let probe = calculate_safe_slot(
            [0, 1032, 1920, 1080],
            [1680, 1032, 1920, 1080],
            Some([0, 1032, 1650, 1080]),
            TaskbarAlignment::Left,
            1.0,
            320.0,
            100.0,
        );
        assert_eq!(probe, SafeSlotProbe::InsufficientSpace);
    }

    #[test]
    fn compact_speed_formats_kb_and_mb() {
        assert_eq!(format_compact_speed(0), " 0.0 KB/s");
        assert_eq!(format_compact_speed(15_360), "15.0 KB/s");
        assert_eq!(format_compact_speed(512 * 1024), " 512 KB/s");
        assert_eq!(format_compact_speed(2 * 1024 * 1024), "2.00 MB/s");
    }
}
