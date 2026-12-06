import { invoke } from "@tauri-apps/api/core";
import type { RuntimeLogSnapshot, RuntimeLogRecord } from "./runtimeLogs";
import ipcContract from "../../ipc-contract.json";
import { IPC_COMMAND_NAMES } from "./ipcCommandNames";
import type {
  LegacyMappingPreview,
  AnnotationOutlineConfig,
  ScreenshotAnnotationStyles,
  ColorPaletteConfig,
  KeyMapping,
  KeyVisualizerConfig,
  KeyVisualizerEffectsStatus,
  KeyVisualizerSession,
  KeyVisualizerStatus,
  RuntimeHealth,
  KeyMappingStatus,
  ScreenshotConfig,
  ShortcutRuntimeStatus,
  SupportedKey,
  WidgetConfig,
} from "../types";
import type {
  FullScreenshot,
  CaptureSelectionTrace,
  OcrResult,
  PinOptions,
  PinWindowGeometry,
  PinWindowGeometryRequest,
  QrDecodeResult,
  ScreenshotHistorySummary,
  WidgetLayoutBudget,
} from "./screenshotTypes";

export interface HistoryPreviewSession {
  id: string;
  generation: number;
  ids: string[];
}

export interface NativeStartupStatus {
  generation: number;
  phase: "initializing" | "ready" | "failed";
  stage: string;
  error: string | null;
  running: boolean;
}

interface CommandContract {
  create_screenshot_draft: {
    args: { resultImageId: string; draftImageId: string; baseImageId?: string };
    result: ScreenshotHistorySummary;
  };
  get_screenshot_draft: { args: { id: string }; result: ArrayBuffer };
  get_screenshot_draft_base: { args: { id: string }; result: ArrayBuffer };
  set_app_autostart: { args: { enabled: boolean }; result: void };
  reset_app_settings: { args: undefined; result: number };
  get_ui_font: { args: undefined; result: string };
  set_ui_font: { args: { font: string }; result: string };
  list_system_fonts: { args: undefined; result: string[] };
  translate_ocr_blocks: {
    args: { request: import("./translation").BlockTranslationRequest };
    result: import("./translation").TranslationBlock[];
  };
  get_translation_settings: {
    args: undefined;
    result: import("./translation").TranslationSettings;
  };
  update_translation_settings: {
    args: { draft: import("./translation").TranslationSettingsDraft };
    result: import("./translation").TranslationSettings;
  };
  test_translation_service: {
    args: { draft: import("./translation").TranslationSettingsDraft; text: string };
    result: string;
  };
  translate_text: { args: { request: import("./translation").TranslationRequest }; result: string };
  update_capture_preferences: {
    args: {
      experience?: import("../screenshots/screenshot/components/captureExperience").CaptureExperience;
      toolbarTools?: ScreenshotConfig["toolbar_tools"];
    };
    result: ScreenshotConfig;
  };
  get_pin_restore_error: { args: undefined; result: string | null };
  restore_closed_pin: { args: undefined; result: string };
  query_capture_elements: {
    args: { generation: number; x: number; y: number };
    result: import("./screenshotTypes").WindowCandidate[];
  };
  initialize_defaults: {
    args: { buildId: string; activate: boolean };
    result: { reset: boolean; identity: string; restartRequired: boolean; resetRevision: number };
  };
  application_ready: { args: undefined; result: boolean };
  get_startup_status: { args: undefined; result: NativeStartupStatus };
  get_runtime_logs: { args: undefined; result: RuntimeLogSnapshot };
  get_runtime_log_text: { args: undefined; result: string };
  clear_runtime_logs: { args: undefined; result: void };
  append_runtime_log: { args: RuntimeLogRecord; result: void };
  open_screenshot_history_preview: { args: { id: string; ids?: string[] }; result: void };
  navigate_screenshot_history_preview: {
    args: { generation: number; direction: -1 | 1 };
    result: HistoryPreviewSession;
  };
  get_screenshot_history_preview_session: { args: undefined; result: HistoryPreviewSession | null };
  get_supported_keys: { args: undefined; result: SupportedKey[] };
  get_key_mappings: { args: undefined; result: KeyMapping[] };
  get_key_mapping_status: { args: { forceRefresh?: boolean }; result: KeyMappingStatus };
  sync_key_mappings: { args: { mappings: KeyMapping[] }; result: void };
  set_key_mapping_enabled: { args: { enabled: boolean }; result: void };
  apply_scancode_map: {
    args: { expectedValue: string | null; expectedDraft: string };
    result: void;
  };
  get_legacy_key_mappings: { args: undefined; result: LegacyMappingPreview };
  clear_legacy_key_mappings: { args: { expectedValue: string | null }; result: void };
  list_screenshot_history: { args: undefined; result: ScreenshotHistorySummary[] };
  get_screenshot_history_image: { args: { id: string }; result: unknown };
  get_screenshot_history_thumbnail: { args: { id: string }; result: unknown };
  create_screenshot_history: { args: { resultImageId: string }; result: ScreenshotHistorySummary };
  set_screenshot_history_favorite: {
    args: { id: string; favorite: boolean };
    result: ScreenshotHistorySummary;
  };
  delete_screenshot_history: { args: { id: string }; result: boolean };
  copy_screenshot_history: { args: { id: string }; result: boolean };
  pin_screenshot_history: { args: { id: string }; result: string };
  clear_unfavorited_screenshot_history: { args: undefined; result: number };
  recognize_screenshot_history: { args: { id: string }; result: OcrResult };
  decode_qr_screenshot_history: { args: { id: string }; result: QrDecodeResult };
  get_screenshot_config: { args: undefined; result: ScreenshotConfig };
  update_screenshot_config: {
    args: { screenshotConfig: ScreenshotConfig };
    result: ScreenshotConfig;
  };
  update_screenshot_annotation_color: { args: { color: string }; result: string };
  update_screenshot_annotation_outline: {
    args: { outline: AnnotationOutlineConfig };
    result: AnnotationOutlineConfig;
  };
  update_screenshot_annotation_styles: {
    args: { styles: ScreenshotAnnotationStyles };
    result: ScreenshotAnnotationStyles;
  };
  get_screenshot_shortcut_statuses: { args: undefined; result: ShortcutRuntimeStatus[] };
  reset_screenshot_shortcuts: { args: undefined; result: ScreenshotConfig };
  choose_screenshot_save_directory: { args: undefined; result: string | null };
  start_screenshot: { args: undefined; result: number };
  start_quick_ocr: { args: undefined; result: number };
  get_color_palette: { args: undefined; result: ColorPaletteConfig };
  record_palette_color: { args: { color: string }; result: ColorPaletteConfig };
  set_palette_favorite: {
    args: { color: string; favorite: boolean };
    result: ColorPaletteConfig;
  };
  clear_recent_palette: { args: undefined; result: ColorPaletteConfig };
  get_minimize_to_tray: { args: undefined; result: boolean };
  set_minimize_to_tray: { args: { enabled: boolean }; result: void };
  export_diagnostics: { args: undefined; result: string | null };
  get_widget_config: { args: undefined; result: WidgetConfig };
  update_widget_config: { args: { config: WidgetConfig }; result: WidgetConfig };
  sync_widget_dynamic_width: {
    args: { preferredWidth: number; minimumWidth: number };
    result: WidgetLayoutBudget;
  };
  refresh_widget_position: { args: undefined; result: WidgetLayoutBudget };
  key_visualizer_ready: { args: { generation: number }; result: void };
  get_key_visualizer_session: { args: undefined; result: KeyVisualizerSession };
  get_key_visualizer_config: { args: undefined; result: KeyVisualizerConfig };
  update_key_visualizer_config: {
    args: { keyVisualizerConfig: KeyVisualizerConfig };
    result: KeyVisualizerConfig;
  };
  get_key_visualizer_status: { args: undefined; result: KeyVisualizerStatus };
  retry_key_visualizer: { args: undefined; result: KeyVisualizerStatus };
  get_key_visualizer_effects_status: { args: undefined; result: KeyVisualizerEffectsStatus };
  locate_key_visualizer_mouse: { args: undefined; result: void };
  key_visualizer_effects_ready: { args: undefined; result: KeyVisualizerEffectsStatus };
  get_runtime_health: { args: undefined; result: RuntimeHealth };
  close_overlay: { args: undefined; result: void };
  show_capture_overlay: { args: { generation?: number }; result: boolean };
  overlay_ready: { args: { label: string }; result: void };
  get_full_screenshot: { args: { label: string }; result: FullScreenshot };
  report_capture_rendered: {
    args: { generation: number; label: string; trace?: CaptureSelectionTrace };
    result: boolean;
  };
  report_capture_failed: {
    args: { label: string; generation?: number; error: string };
    result: boolean;
  };
  check_screen_permission: { args: undefined; result: { granted: boolean; status: string } };
  upload_image: { args: Uint8Array; result: string };
  release_image: { args: { imageId: string }; result: void };
  copy_image: { args: { imageId: string }; result: boolean };
  copy_capture_region: {
    args: { generation: number; x: number; y: number; width: number; height: number };
    result: boolean;
  };
  copy_text: { args: { value: string }; result: boolean };
  save_image: { args: { imageId: string }; result: boolean };
  save_capture_region: {
    args: { generation: number; x: number; y: number; width: number; height: number };
    result: boolean;
  };
  pin_image: { args: { imageId: string }; result: string };
  pin_capture_region: {
    args: { generation: number; x: number; y: number; width: number; height: number };
    result: string;
  };
  recognize_selection: { args: { imageId: string }; result: OcrResult };
  recognize_capture_region: {
    args: { generation: number; x: number; y: number; width: number; height: number };
    result: OcrResult;
  };
  decode_qr_selection: { args: { imageId: string }; result: QrDecodeResult };
  decode_qr_capture_region: {
    args: { generation: number; x: number; y: number; width: number; height: number };
    result: QrDecodeResult;
  };
  open_url: { args: { url: string }; result: boolean };
  get_pin_image: { args: { id: string }; result: unknown };
  pin_image_ready: { args: { id: string }; result: boolean };
  get_pin_options: { args: { id: string }; result: PinOptions };
  update_pin_options: {
    args: {
      id: string;
      opacity: number;
      locked: boolean;
      passthrough?: boolean;
      deferSave?: boolean;
    };
    result: PinOptions;
  };
  copy_pin_image: { args: { id: string }; result: boolean };
  save_pin_image: { args: { id: string }; result: boolean };
  close_pin_window: { args: { id: string }; result: void };
  get_pin_window_geometry: { args: { id: string }; result: PinWindowGeometry };
  set_pin_window_geometry: {
    args: { id: string; request: PinWindowGeometryRequest };
    result: PinWindowGeometry;
  };
  get_tray_menu_state: { args: undefined; result: { mappingEnabled: boolean } };
  run_tray_menu_action: { args: { action: string }; result: void };
  hide_tray_menu: { args: undefined; result: void };
  save_preset_png: { args: { imageId: string; generation: number }; result: string };
  quick_paste_item: { args: { id: string }; result: boolean };
  quick_paste_status: { args: undefined; result: string | null };
  list_clipboard_items: {
    args: { filter?: string; query?: string; limit?: number };
    result: import("../types").ClipboardItem[];
  };
  get_clipboard_config: { args: undefined; result: import("../types").ClipboardConfig };
  update_clipboard_config: {
    args: { config: import("../types").ClipboardConfig };
    result: import("../types").ClipboardConfig;
  };
  toggle_clipboard_favorite: { args: { id: string }; result: boolean };
  delete_clipboard_item: { args: { id: string }; result: void };
  clear_unfavorited_clipboard: { args: undefined; result: number };
  copy_clipboard_item: { args: { id: string }; result: boolean };
  record_ocr_clipboard_entry: {
    args: { text: string; sourceApp?: string };
    result: import("../types").ClipboardItem | null;
  };
  get_clipboard_thumbnail: { args: { id: string }; result: unknown };
  get_clipboard_image: { args: { id: string }; result: unknown };
  list_pin_groups: { args: undefined; result: import("../types").PinGroup[] };
  create_pin_group: { args: { name: string; color?: string }; result: import("../types").PinGroup };
  delete_pin_group: { args: { groupId: string }; result: void };
  assign_pin_group: { args: { pinId: string; groupId?: string | null }; result: void };
  set_pin_group_visibility: { args: { groupId: string; visible: boolean }; result: number };
  close_pin_group: { args: { groupId: string }; result: number };
  start_delayed_screenshot: { args: { delaySecs: number }; result: void };
  open_region_capture_bar: {
    args: {
      generation: number;
      mode: "long_screenshot" | "gif_record";
      x: number;
      y: number;
      width: number;
      height: number;
    };
    result: RegionCaptureStatus;
  };
  get_region_capture_status: { args: undefined; result: RegionCaptureStatus };
  start_region_capture: { args: undefined; result: RegionCaptureStatus };
  pause_region_capture: { args: undefined; result: RegionCaptureStatus };
  capture_region_step: { args: undefined; result: RegionCaptureStatus };
  set_region_capture_fps: { args: { fps: number }; result: RegionCaptureStatus };
  set_region_capture_preview_open: { args: { open: boolean }; result: void };
  get_region_capture_preview: { args: undefined; result: ArrayBuffer };
  reset_region_capture: { args: undefined; result: RegionCaptureStatus };
  finish_region_capture: { args: undefined; result: RegionCaptureStatus };
  save_region_capture: { args: undefined; result: boolean };
  copy_region_capture: { args: undefined; result: boolean };
  pin_region_capture: { args: undefined; result: string };
  cancel_region_capture: { args: undefined; result: void };
}

export interface RegionCaptureStatus {
  sessionId: number;
  mode: "long_screenshot" | "gif_record";
  phase: "idle" | "ready" | "running" | "paused" | "encoding" | "done" | "error";
  width: number;
  height: number;
  frameCount: number;
  elapsedMs: number;
  fps: number;
  previewRevision: number;
  byteSize: number | null;
  notice: string | null;
  error: string | null;
}

export type CommandName = keyof CommandContract;
export type PinActionCommand = "copy_pin_image" | "save_pin_image" | "close_pin_window";

const declaredCommands = new Set<string>(ipcContract.commands);

if (
  declaredCommands.size !== IPC_COMMAND_NAMES.length ||
  IPC_COMMAND_NAMES.some((command) => !declaredCommands.has(command))
) {
  throw new Error("IPC 共享契约与 TypeScript 命令表不一致");
}

export const IPC_CONTRACT_VERSION = ipcContract.version;

export function invokeCommand<Name extends CommandName>(
  command: Name,
  ...args: CommandContract[Name]["args"] extends undefined ? [] : [CommandContract[Name]["args"]]
): Promise<CommandContract[Name]["result"]> {
  if (!declaredCommands.has(command)) {
    return Promise.reject(new Error(`IPC 命令未在共享契约中声明：${command}`));
  }
  return invoke(command, args[0]);
}
