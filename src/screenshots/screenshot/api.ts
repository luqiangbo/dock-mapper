import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AnnotationOutlineConfig,
  ScreenshotAnnotationStyles,
  ScreenshotConfig,
} from "../../types";
import { invokeCommand } from "../../api/ipc";
import type {
  CaptureSelectionTrace,
  FullScreenshot,
  OcrResult,
  QrDecodeResult,
  ScreenshotHistorySummary,
} from "../../api/screenshotTypes";

export type {
  FullScreenshot,
  OcrResult,
  OcrTextBlock,
  QrDecodeResult,
  ScreenshotHistorySummary,
  WindowCandidate,
} from "../../api/screenshotTypes";

export interface CaptureRegionCrop {
  generation: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Api {
  closeOverlay: () => Promise<void>;
  showCaptureOverlay: (generation?: number) => Promise<boolean>;
  overlayReady: (label: string) => Promise<void>;
  getFullScreenshot: (label: string) => Promise<FullScreenshot>;
  reportCaptureRendered: (
    generation: number,
    label: string,
    trace?: CaptureSelectionTrace,
  ) => Promise<boolean>;
  onCaptureReady: (callback: (label: string) => void) => Promise<() => void>;
  reportCaptureFailed: (label: string, error: string, generation?: number) => Promise<boolean>;
  checkScreenPermission: () => Promise<{ granted: boolean; status: string }>;
  uploadImage: (png: Uint8Array) => Promise<string>;
  releaseImage: (imageId: string) => Promise<void>;
  copyImage: (imageId: string) => Promise<boolean>;
  copyCaptureRegion: (crop: CaptureRegionCrop) => Promise<boolean>;
  copyText: (value: string) => Promise<boolean>;
  saveImage: (imageId: string) => Promise<boolean>;
  saveCaptureRegion: (crop: CaptureRegionCrop) => Promise<boolean>;
  pinImage: (imageId: string) => Promise<string>;
  pinCaptureRegion: (crop: CaptureRegionCrop) => Promise<string>;
  recognizeSelection: (imageId: string) => Promise<OcrResult>;
  recognizeCaptureRegion: (crop: CaptureRegionCrop) => Promise<OcrResult>;
  decodeQrSelection: (imageId: string) => Promise<QrDecodeResult>;
  decodeQrCaptureRegion: (crop: CaptureRegionCrop) => Promise<QrDecodeResult>;
  openUrl: (url: string) => Promise<boolean>;
  getScreenshotConfig: () => Promise<ScreenshotConfig>;
  updateScreenshotConfig: (config: ScreenshotConfig) => Promise<ScreenshotConfig>;
  updateScreenshotAnnotationColor: (color: string) => Promise<string>;
  updateScreenshotAnnotationOutline: (
    outline: AnnotationOutlineConfig,
  ) => Promise<AnnotationOutlineConfig>;
  updateScreenshotAnnotationStyles: (
    styles: ScreenshotAnnotationStyles,
  ) => Promise<ScreenshotAnnotationStyles>;
  createScreenshotHistory: (resultImageId: string) => Promise<ScreenshotHistorySummary>;
}

function subscribe<T>(event: string, callback: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(event, ({ payload }) => callback(payload));
}

export const api: Api = {
  closeOverlay: () => invokeCommand("close_overlay"),
  showCaptureOverlay: (generation) => invokeCommand("show_capture_overlay", { generation }),
  overlayReady: (label) => invokeCommand("overlay_ready", { label }),
  getFullScreenshot: (label) => invokeCommand("get_full_screenshot", { label }),
  reportCaptureRendered: (generation, label, trace) =>
    invokeCommand("report_capture_rendered", { generation, label, trace }),
  onCaptureReady: (callback) => subscribe("capture-ready", callback),
  reportCaptureFailed: (label, error, generation) =>
    invokeCommand("report_capture_failed", { label, error, generation }),
  checkScreenPermission: () => invokeCommand("check_screen_permission"),
  uploadImage: (png) => invokeCommand("upload_image", png),
  releaseImage: (imageId) => invokeCommand("release_image", { imageId }),
  copyImage: (imageId) => invokeCommand("copy_image", { imageId }),
  copyCaptureRegion: (crop) =>
    invokeCommand("copy_capture_region", {
      generation: crop.generation,
      x: crop.x,
      y: crop.y,
      width: crop.width,
      height: crop.height,
    }),
  copyText: (value) => invokeCommand("copy_text", { value }),
  saveImage: (imageId) => invokeCommand("save_image", { imageId }),
  saveCaptureRegion: (crop) =>
    invokeCommand("save_capture_region", {
      generation: crop.generation,
      x: crop.x,
      y: crop.y,
      width: crop.width,
      height: crop.height,
    }),
  pinImage: (imageId) => invokeCommand("pin_image", { imageId }),
  pinCaptureRegion: (crop) =>
    invokeCommand("pin_capture_region", {
      generation: crop.generation,
      x: crop.x,
      y: crop.y,
      width: crop.width,
      height: crop.height,
    }),
  recognizeSelection: (imageId) => invokeCommand("recognize_selection", { imageId }),
  recognizeCaptureRegion: (crop) =>
    invokeCommand("recognize_capture_region", {
      generation: crop.generation,
      x: crop.x,
      y: crop.y,
      width: crop.width,
      height: crop.height,
    }),
  decodeQrSelection: (imageId) => invokeCommand("decode_qr_selection", { imageId }),
  decodeQrCaptureRegion: (crop) =>
    invokeCommand("decode_qr_capture_region", {
      generation: crop.generation,
      x: crop.x,
      y: crop.y,
      width: crop.width,
      height: crop.height,
    }),
  openUrl: (url) => invokeCommand("open_url", { url }),
  getScreenshotConfig: () => invokeCommand("get_screenshot_config"),
  updateScreenshotConfig: (config) =>
    invokeCommand("update_screenshot_config", { screenshotConfig: config }),
  updateScreenshotAnnotationColor: (color) =>
    invokeCommand("update_screenshot_annotation_color", { color }),
  updateScreenshotAnnotationOutline: (outline) =>
    invokeCommand("update_screenshot_annotation_outline", { outline }),
  updateScreenshotAnnotationStyles: (styles) =>
    invokeCommand("update_screenshot_annotation_styles", { styles }),
  createScreenshotHistory: (resultImageId) =>
    invokeCommand("create_screenshot_history", { resultImageId }),
};

declare global {
  interface Window {
    api: Api;
  }
}

window.api = api;
