export type KeyCode = string & { readonly __keyCode: unique symbol };
export type MemoryScheme = "capsule" | "ring" | "number";
export type UsageScheme = MemoryScheme;
export type WidgetIconStyle = "outline" | "filled" | "text";
export interface WidgetLayoutSettings {
  mode: "auto" | "standard" | "compact";
  metric_gap: number;
  horizontal_padding: number;
  task_list_gap: number;
  tray_gap: number;
  vertical_offset: number;
  font_size: number;
  icon_size: number;
}
export type SpeedUnit = "auto" | "kb" | "mb";
export type WidgetMetricKind =
  | "network"
  | "upload"
  | "download"
  | "cpu"
  | "memory"
  | "gpu_usage"
  | "gpu_vram";
export type ThemeMode = "light" | "dark" | "system";
export type KeyVisualizerCategory = "modifier" | "combination" | "character" | "other";

export interface KeyMapping {
  id: string;
  source_key: KeyCode;
  target_key: KeyCode;
  enabled: boolean;
}

export interface SupportedKey {
  code: KeyCode;
  label: string;
  group: string;
}

export interface LegacyMappingPreview {
  present: boolean;
  value: string | null;
  rules: { source: string; target: string }[];
  parse_error: string | null;
  waiting_restart: boolean;
}
export interface KeyMappingStatus {
  state:
    | "no_rules"
    | "running"
    | "paused"
    | "pending_write"
    | "legacy_blocked"
    | "restart_required"
    | "error";
  enabled: boolean;
  rule_count: number;
  error: string | null;
  legacy: LegacyMappingPreview | null;
  registry_applied: boolean;
  pending_restart: boolean;
  pending_write: boolean;
  draft_value: string;
}

export interface ScreenshotConfig {
  experience?: import("./screenshots/screenshot/components/captureExperience").CaptureExperience;
  toolbar_tools: import("./utils/screenshotTools").ScreenshotToolbarTool[];
  shortcut: string;
  pin_shortcut: string;
  history_shortcut: string;
  toggle_pin_shortcut: string;
  quick_ocr_shortcut: string;
  save_path_shortcut: string;
  markdown_shortcut: string;
  save_directory: string | null;
  filename_prefix: string;
  color_copy_format: "hex" | "rgb" | "hsl" | "hsv" | "css";
  annotation_color: string;
  annotation_outline: AnnotationOutlineConfig;
  annotation_styles: ScreenshotAnnotationStyles;
  /** Internal migration marker round-tripped by settings updates. */
  _annotation_styles_initialized?: boolean;
  capture_size_unit: "px" | "dip";
  text_font_favorites?: string[];
}

export type AnnotationStrokeStyle = "solid" | "dashed" | "dotted";
export type AnnotationFillStyle = "none" | "solid" | "hachure" | "cross_hatch" | "zigzag";
export type AnnotationArrowType = "sharp" | "round" | "elbow";
export type AnnotationArrowhead =
  | "none"
  | "arrow"
  | "triangle"
  | "triangle_outline"
  | "circle"
  | "circle_outline"
  | "dot"
  | "diamond"
  | "diamond_outline"
  | "bar"
  | "crowfoot_one"
  | "crowfoot_many"
  | "crowfoot_one_or_many";

/**
 * One persisted tool preset. Fields that are not meaningful for a given tool
 * are retained so the native config has one forward-compatible wire shape.
 */
export type MosaicEffect = "pixelate" | "random_pixelate" | "blur";

export interface AnnotationToolStyleConfig {
  stroke_color: string;
  background_color: string;
  stroke_width: number;
  stroke_style: AnnotationStrokeStyle;
  fill_style: AnnotationFillStyle;
  roughness: 0 | 1 | 2;
  opacity: number;
  arrow_type: AnnotationArrowType;
  start_arrowhead: AnnotationArrowhead;
  end_arrowhead: AnnotationArrowhead;
  pressure: boolean;
  block_size: number;
  mosaic_effect: MosaicEffect;
  blur_radius: number;
  font_size: number;
  font_family?: string;
  marker_size: number;
  outline_enabled: boolean;
  outline_color: string;
  outline_width: number;
}

export interface ScreenshotAnnotationStyles {
  shape: AnnotationToolStyleConfig;
  line: AnnotationToolStyleConfig;
  arrow: AnnotationToolStyleConfig;
  pen: AnnotationToolStyleConfig;
  highlight: AnnotationToolStyleConfig;
  text: AnnotationToolStyleConfig;
  number: AnnotationToolStyleConfig;
  mosaic: AnnotationToolStyleConfig;
}

export interface AnnotationOutlineConfig {
  enabled: boolean;
  color: string;
  width: number;
}

export interface WidgetConfig {
  layout: WidgetLayoutSettings;
  memory_scheme: MemoryScheme;
  metrics: WidgetMetricConfig[];
  refresh_interval_secs: number;
  network_interface: string | null;
  speed_unit: SpeedUnit;
  presets: WidgetPreset[];
}

export interface WidgetPreset {
  layout: WidgetLayoutSettings;
  name: string;
  metrics: WidgetMetricConfig[];
  refresh_interval_secs: number;
  speed_unit: SpeedUnit;
}

export interface WidgetMetricConfig {
  pair_with?: WidgetMetricKind | null;
  /** Legacy field; complete metric rows now combine through pair_with. */
  row_layout: "single" | "double";
  icon_style: WidgetIconStyle;
  kind: WidgetMetricKind;
  enabled: boolean;
  usage_scheme: UsageScheme;
}

export interface ColorPaletteConfig {
  recent: string[];
  favorites: string[];
}

export interface KeyVisualizerConfig {
  enabled: boolean;
  show_modifiers: boolean;
  show_combinations: boolean;
  show_characters: boolean;
  show_other: boolean;
  clicks: boolean;
  highlight: boolean;
  lock_keys: boolean;
  font_size: number;
  scale_percent: number;
  text_opacity: number;
}

export interface KeyVisualizerStatus {
  enabled: boolean;
  suspended: boolean;
  generation: number;
  phase: "off" | "starting" | "running";
  listening: boolean;
  error: string | null;
}

export interface KeyVisualizerInput {
  generation: number;
  label: string;
  category: KeyVisualizerCategory;
  repeat: number;
  timestamp_ms: number;
}

export interface KeyVisualizerSession {
  config: KeyVisualizerConfig;
  generation: number;
}

export interface KeyVisualizerScreen {
  label: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scale: number;
}

export interface KeyVisualizerEffectsStatus {
  enabled: boolean;
  suspended: boolean;
  generation: number;
  phase: "off" | "starting" | "running";
  error: string | null;
  config: KeyVisualizerConfig;
  screens: KeyVisualizerScreen[];
  locks: KeyVisualizerLocks | null;
}

export interface KeyVisualizerMouse {
  generation: number;
  x: number;
  y: number;
  kind: "move" | "left" | "right" | "middle" | "locate" | "leave";
  timestamp_ms: number;
}

export interface KeyVisualizerLocks {
  generation: number;
  caps: boolean;
  num: boolean;
  timestamp_ms: number;
}

export interface SysStatus {
  upload_speed: number;
  download_speed: number;
  memory_usage: number;
  network_available: boolean;
  cpu_usage?: number;
  gpu_usage?: number | null;
  gpu_vram_used_mb?: number | null;
  gpu_vram_total_mb?: number | null;
  gpu_vram_percent?: number | null;
}

export type ClipboardItemKind = "text" | "image" | "code" | "ocr";

export interface ClipboardItem {
  id: string;
  kind: ClipboardItemKind;
  content: string;
  preview: string;
  language: string | null;
  has_image: boolean;
  width: number | null;
  height: number | null;
  byte_size: number;
  favorite: boolean;
  pinned: boolean;
  source_app: string | null;
  created_at: number;
  updated_at: number;
}

export interface ClipboardConfig {
  enabled: boolean;
  record_images: boolean;
  max_items: number;
  max_age_days: number;
  shortcut: string;
}

export interface PinGroup {
  id: string;
  name: string;
  color: string;
  member_pin_ids: string[];
  created_at: number;
}

export interface RuntimeHealth {
  sampling: {
    measuredSeconds: number;
    system: SamplingTimingStats;
  };
  screenshot: {
    shortcuts: ShortcutRuntimeStatus[];
    recentCaptureBackend: string | null;
    recentCaptureMs: number | null;
    captureP95Ms: number | null;
    dxgiFallbackCount: number;
    pinCount: number;
  };
  historyCount: number;
  transientImageCount: number;
  transientImageBytes: number;
}

export interface SamplingTimingStats {
  count: number;
  totalMs: number;
  averageMs: number;
  lastMs: number;
  maxMs: number;
}

export interface ShortcutRuntimeStatus {
  actionId:
    | "capture"
    | "pin_recent"
    | "open_history"
    | "toggle_latest_pin"
    | "quick_ocr"
    | "save_path"
    | "ocr_markdown";
  action: string;
  shortcut: string;
  registered: boolean;
  error: string | null;
}
