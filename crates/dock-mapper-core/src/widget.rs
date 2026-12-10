use crate::{config as app_config, events::{DomainEvent, EventBus}, sys_monitor::SysMonitorControl, AppState};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScheme {
    #[default]
    Capsule,
    Ring,
    #[serde(alias = "gauge", alias = "bar")]
    Number,
}

pub type UsageScheme = MemoryScheme;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetIconStyle {
    #[default]
    Outline,
    Filled,
    Text,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetLayoutMode {
    #[default]
    Auto,
    Standard,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetLayoutSettings {
    pub mode: WidgetLayoutMode,
    pub metric_gap: u8,
    pub horizontal_padding: u8,
    pub task_list_gap: u8,
    pub tray_gap: u8,
    pub vertical_offset: i8,
    pub font_size: u8,
    pub icon_size: u8,
}

impl Default for WidgetLayoutSettings {
    fn default() -> Self {
        Self {
            mode: WidgetLayoutMode::Auto,
            metric_gap: 6,
            horizontal_padding: 4,
            task_list_gap: 6,
            tray_gap: 6,
            vertical_offset: 0,
            font_size: 12,
            icon_size: 14,
        }
    }
}

impl WidgetLayoutSettings {
    pub fn normalize(&mut self) {
        self.metric_gap = self.metric_gap.min(20);
        self.horizontal_padding = self.horizontal_padding.min(16);
        self.task_list_gap = self.task_list_gap.min(40);
        self.tray_gap = self.tray_gap.min(40);
        self.vertical_offset = self.vertical_offset.clamp(-12, 12);
        self.font_size = self.font_size.clamp(12, 18);
        self.icon_size = self.icon_size.clamp(14, 22);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedUnit {
    #[default]
    Auto,
    Kb,
    Mb,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetMetricKind {
    #[default]
    Network,
    Upload,
    Download,
    Cpu,
    CpuTemperature,
    GpuUsage,
    GpuVram,
    Memory,
    Battery,
    #[doc(hidden)]
    #[serde(rename = "disk_io")]
    DiskIoLegacy,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetRowLayout {
    #[default]
    Auto,
    Single,
    Double,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetMetricConfig {
    pub pair_with: Option<WidgetMetricKind>,
    pub row_layout: WidgetRowLayout,
    pub kind: WidgetMetricKind,
    pub enabled: bool,
    pub usage_scheme: UsageScheme,
    pub icon_style: WidgetIconStyle,
}

impl Default for WidgetMetricConfig {
    fn default() -> Self {
        Self {
            pair_with: None,
            row_layout: WidgetRowLayout::Auto,
            kind: WidgetMetricKind::Network,
            enabled: true,
            usage_scheme: UsageScheme::Capsule,
            icon_style: WidgetIconStyle::Outline,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetPreset {
    pub layout: WidgetLayoutSettings,
    pub name: String,
    pub metrics: Vec<WidgetMetricConfig>,
    pub refresh_interval_secs: u8,
    pub speed_unit: SpeedUnit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetConfig {
    pub layout: WidgetLayoutSettings,
    pub memory_scheme: MemoryScheme,
    pub metrics: Vec<WidgetMetricConfig>,
    pub refresh_interval_secs: u8,
    /// Optional explicit adapter alias/LUID; `None` selects the active default-route physical link.
    pub network_interface: Option<String>,
    pub speed_unit: SpeedUnit,
    pub presets: Vec<WidgetPreset>,
}

impl Default for WidgetConfig {
    fn default() -> Self {
        Self {
            layout: WidgetLayoutSettings::default(),
            memory_scheme: MemoryScheme::Capsule,
            metrics: vec![
                WidgetMetricConfig {
                    kind: WidgetMetricKind::Upload,
                    pair_with: Some(WidgetMetricKind::Download),
                    row_layout: WidgetRowLayout::Single,
                    ..WidgetMetricConfig::default()
                },
                WidgetMetricConfig {
                    kind: WidgetMetricKind::Download,
                    pair_with: Some(WidgetMetricKind::Upload),
                    row_layout: WidgetRowLayout::Single,
                    ..WidgetMetricConfig::default()
                },
                WidgetMetricConfig {
                    pair_with: Some(WidgetMetricKind::Memory),
                    row_layout: WidgetRowLayout::Single,
                    kind: WidgetMetricKind::Cpu,
                    enabled: true,
                    usage_scheme: UsageScheme::Capsule,
                    icon_style: WidgetIconStyle::Outline,
                },
                WidgetMetricConfig {
                    pair_with: Some(WidgetMetricKind::Cpu),
                    row_layout: WidgetRowLayout::Single,
                    kind: WidgetMetricKind::Memory,
                    enabled: true,
                    usage_scheme: MemoryScheme::Capsule,
                    icon_style: WidgetIconStyle::Outline,
                },
                WidgetMetricConfig {
                    pair_with: Some(WidgetMetricKind::GpuVram),
                    row_layout: WidgetRowLayout::Single,
                    kind: WidgetMetricKind::GpuUsage,
                    enabled: false,
                    usage_scheme: UsageScheme::Capsule,
                    icon_style: WidgetIconStyle::Outline,
                },
                WidgetMetricConfig {
                    pair_with: Some(WidgetMetricKind::GpuUsage),
                    row_layout: WidgetRowLayout::Single,
                    kind: WidgetMetricKind::GpuVram,
                    enabled: false,
                    usage_scheme: UsageScheme::Capsule,
                    icon_style: WidgetIconStyle::Outline,
                },
            ],
            refresh_interval_secs: 1,
            network_interface: None,
            speed_unit: SpeedUnit::Auto,
            presets: Vec::new(),
        }
    }
}

impl WidgetConfig {
    pub fn normalize(&mut self) {
        self.layout.normalize();
        let mut names = std::collections::HashSet::new();
        self.presets.retain_mut(|preset| {
            preset.name = preset.name.trim().chars().take(24).collect();
            !preset.name.is_empty() && names.insert(preset.name.to_lowercase())
        });
        self.presets.truncate(8);
        for preset in &mut self.presets {
            let mut normalized = WidgetConfig {
                layout: preset.layout,
                metrics: preset.metrics.clone(),
                refresh_interval_secs: preset.refresh_interval_secs,
                speed_unit: preset.speed_unit,
                ..WidgetConfig::default()
            };
            normalized.normalize();
            preset.metrics = normalized.metrics;
            preset.layout = normalized.layout;
            preset.refresh_interval_secs = normalized.refresh_interval_secs;
        }
        self.refresh_interval_secs = match self.refresh_interval_secs {
            1 | 2 | 3 | 5 => self.refresh_interval_secs,
            0 => 1,
            4 => 3,
            _ => 5,
        };
        self.network_interface = self
            .network_interface
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let mut normalized = Vec::new();
        let previous = std::mem::take(&mut self.metrics);
        let has_split = previous.iter().any(|m| {
            matches!(
                m.kind,
                WidgetMetricKind::Upload | WidgetMetricKind::Download
            )
        });
        let expanded = previous.into_iter().flat_map(|metric| {
            if metric.kind != WidgetMetricKind::Network {
                return vec![metric];
            }
            if has_split {
                return Vec::new();
            }
            let paired = metric.row_layout != WidgetRowLayout::Single;
            [WidgetMetricKind::Upload, WidgetMetricKind::Download]
                .into_iter()
                .map(|kind| {
                    let mut split = metric.clone();
                    split.kind = kind;
                    split.row_layout = WidgetRowLayout::Single;
                    split.pair_with = paired.then_some(if kind == WidgetMetricKind::Upload {
                        WidgetMetricKind::Download
                    } else {
                        WidgetMetricKind::Upload
                    });
                    split
                })
                .collect()
        });
        for metric in expanded {
            if matches!(
                metric.kind,
                WidgetMetricKind::DiskIoLegacy
                    | WidgetMetricKind::Battery
                    | WidgetMetricKind::CpuTemperature
            ) {
                continue;
            }
            if !normalized
                .iter()
                .any(|item: &WidgetMetricConfig| item.kind == metric.kind)
            {
                normalized.push(metric);
            }
        }
        let had_metric_config = !normalized.is_empty();
        if normalized.is_empty() {
            normalized = Self::default().metrics;
        }
        for metric in &mut normalized {
            metric.row_layout = WidgetRowLayout::Single;
            if metric.icon_style == WidgetIconStyle::None {
                metric.icon_style = WidgetIconStyle::Outline;
            }
        }
        let missing_gpu_pair = !normalized.iter().any(|item| {
            matches!(
                item.kind,
                WidgetMetricKind::GpuUsage | WidgetMetricKind::GpuVram
            )
        });
        for kind in [
            WidgetMetricKind::Upload,
            WidgetMetricKind::Download,
            WidgetMetricKind::Cpu,
            WidgetMetricKind::Memory,
            WidgetMetricKind::GpuUsage,
            WidgetMetricKind::GpuVram,
        ] {
            if !normalized.iter().any(|item| item.kind == kind) {
                let default_pair = if missing_gpu_pair {
                    match kind {
                        WidgetMetricKind::GpuUsage => Some(WidgetMetricKind::GpuVram),
                        WidgetMetricKind::GpuVram => Some(WidgetMetricKind::GpuUsage),
                        _ => None,
                    }
                } else {
                    None
                };
                normalized.push(WidgetMetricConfig {
                    pair_with: default_pair,
                    row_layout: WidgetRowLayout::Single,
                    kind,
                    enabled: false,
                    usage_scheme: self.memory_scheme,
                    icon_style: WidgetIconStyle::Outline,
                });
            }
        }
        if !normalized.iter().any(|item| item.enabled) {
            let defaults = Self::default().metrics;
            for metric in &mut normalized {
                metric.enabled = defaults
                    .iter()
                    .any(|item| item.kind == metric.kind && item.enabled);
            }
        }
        let pairs: Vec<_> = normalized.iter().map(|m| (m.kind, m.pair_with)).collect();
        for metric in &mut normalized {
            if metric.pair_with.is_some_and(|other| {
                other == metric.kind || !pairs.contains(&(other, Some(metric.kind)))
            }) {
                metric.pair_with = None;
            }
        }
        if let Some(memory) = normalized
            .iter_mut()
            .find(|item| item.kind == WidgetMetricKind::Memory)
        {
            if had_metric_config {
                self.memory_scheme = memory.usage_scheme;
            } else {
                memory.usage_scheme = self.memory_scheme;
            }
        }
        self.metrics = normalized;
    }
}

pub fn update_widget_config(
    state: &AppState,
    monitor: &SysMonitorControl,
    events: &EventBus,
    mut config: WidgetConfig,
) -> Result<WidgetConfig, String> {
    let _mutation = state.lock_mutation()?;
    config.normalize();
    {
        let mut current = state.config.lock().map_err(|_| "配置状态已损坏")?;
        let mut next = current.clone();
        next.widget_config = config.clone();
        app_config::save(&state.config_path, &next)?;
        *current = next;
    }
    monitor.set_interval(config.refresh_interval_secs);
    monitor.set_network_interface(config.network_interface.clone());
    events.publish(DomainEvent::WidgetConfigChanged(config.clone()));
    Ok(config)
}
