import CaptureNotice, { CaptureNoticeScope } from "./CaptureNotice";
import { saveDraft } from "../../../components/screenshotDraft";
import type { QrDecodeResult } from "../../../api/screenshotTypes";
import { QrResultOverlay } from "./QrResultOverlay";
import { translationExportBackground } from "./translationAppearance";
import { useScreenshotTranslation } from "../hooks/useScreenshotTranslation";
import { useAutomaticOcr } from "../hooks/useAutomaticOcr";
import { OcrSelectionLayer, selectedOcrText } from "./OcrSelectionLayer";
import {
  useCallback,
  useEffect,
  Suspense,
  useLayoutEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCaptureBootstrap } from "../hooks/useCaptureBootstrap";
import { waitForOverlayPaint } from "./waitForOverlayPaint";
import { paintCaptureBackground } from "./captureBackground";
import { EMPTY_EDITOR_HISTORY } from "./editorHistory";
import { Button, Spin } from "antd";
import type { CaptureSelectionTrace, WindowCandidate } from "../../../api/screenshotTypes";
import type { AnnotationOutlineConfig, MosaicEffect } from "../../../types";
import { supportsCanvasBlur } from "./mosaicRenderer";
import { useI18n } from "../i18n";
import { paletteApi } from "../../../api/commands";
import AnnotationToolbar, { type AnnotTool } from "./AnnotationToolbar";
import { TranslationQuickBar } from "./TranslationQuickBar";
import type {
  AnnotationCrop,
  AnnotationEditorStatus,
  AnnotationEditorHandle,
  AnnotationSelectionState,
} from "../engine/ScreenshotAnnotationEditor";
import { loadImageFromUrl } from "../utils/imageLoad";
import ToolOptionsBar from "./ToolOptionsBar";
import { isAnnotationStyleTool, isSameAnnotationSelection } from "../engine/annotationModel";
import { useOcr } from "../hooks/useOcr";
import { RequestGeneration } from "../hooks/requestGeneration";
import { useCaptureLifecycle, type Selection } from "../hooks/useCaptureLifecycle";
import { useCommittedImageAction } from "../hooks/useCommittedImageAction";
import { useQrDecoder } from "../hooks/useQrDecoder";
import { invokeCommand } from "../../../api/ipc";
import { decorateCapturePng } from "./outputDecoration";
import { rememberRegion } from "./captureExperience";
import { useSelectionDrag } from "../hooks/useSelectionDrag";
import { moveCaptureSelection } from "./selectionDrag";
import { useCaptureControls, useCaptureGuides } from "../hooks/useCaptureControls";
import { useCapturedCursor } from "../hooks/useCapturedCursor";
import { useElementCandidates } from "../hooks/useElementCandidates";
import { useCaptureNavigation } from "../hooks/useCaptureNavigation";
import { useCaptureLoupe } from "../hooks/useCaptureLoupe";
import { fullScreenCandidate } from "./captureInteraction";
import { useOverlayKeyboard } from "../hooks/useOverlayKeyboard";
import {
  calculateSelectionCrop,
  HANDLE_CURSORS,
  moveRect,
  RESIZE_HANDLES,
  resizeRect,
  type SelectionCrop,
} from "./selectionGeometry";
import SelectionSizePanel, {
  SELECTION_SIZE_PANEL_SIZE,
  SELECTION_SIZE_CUSTOM_PANEL_SIZE,
  SELECTION_SIZE_BADGE_SIZE,
  type AspectPreset,
} from "./SelectionSizePanel";
import { SelectionRuler } from "./SelectionRuler";
import { SavePathPreset } from "./SavePathPreset";
import type { FullScreenshot } from "../../../api/screenshotTypes";
import { copyRecognizedOutput } from "./copyRecognizedOutput";
import {
  calculateSelectionSizePanelPosition,
  fitSelectionToAspectRatio,
  getSelectionSize,
  getSelectionSizeLimits,
  normalizeAspectRatio,
  resizeSelectionToSize,
  resizeSelectionWithAspectRatio,
  selectWithAspectRatio,
  type AspectRatio,
  type OutputSize,
} from "./selectionSizeGeometry";
import {
  DEFAULT_NUMBER_STYLE,
  DEFAULT_LINE_STYLE,
  DEFAULT_TEXT_STYLE,
  normalizeArrowStyle,
  normalizeExcalidrawStrokeWidth,
  type ArrowStyle,
  type Arrowhead,
  type FillStyle,
  type FrameShape,
  type Roughness,
  type ToolSettings,
} from "./annotationTypes";
import { calculateToolbarLayout } from "./toolbarLayout";
import { useOverlayPreferences } from "../hooks/useOverlayPreferences";
import { useOverlayToolbarLayout } from "../hooks/useOverlayToolbarLayout";
import { resolveToolbarModeAction, resolveToolbarToolSelection } from "./toolbarToolState";
import { advanceWindowSelectionDragMode, type WindowSelectionDragMode } from "./windowCandidates";
import { formatPaletteColor, formatPickerColor } from "./pickerColor";
import { useAnnotationController, visualToolFor } from "../hooks/useAnnotationController";

import ScreenshotAnnotationEditor, { loadAnnotationEditor } from "./ScreenshotEditorLoader";

const MIN_SIZE = 8;

function isFrameAnnotationKind(tool: AnnotTool | string | null | undefined): tool is FrameShape {
  return tool === "rect" || tool === "ellipse" || tool === "diamond";
}

interface NativeCanvasPoint {
  clientX: number;
  clientY: number;
  pressure?: number;
  shiftKey?: boolean;
  ctrlKey?: boolean;
  detail?: number;
}

interface SelectionRecropBaseline {
  baseCrop: SelectionCrop;
}

function normalizeRect(x1: number, y1: number, x2: number, y2: number): Selection {
  return {
    x: Math.min(x1, x2),
    y: Math.min(y1, y2),
    width: Math.abs(x2 - x1),
    height: Math.abs(y2 - y1),
  };
}

function clampPoint(x: number, y: number): { x: number; y: number } {
  return {
    x: Math.max(0, Math.min(x, window.innerWidth)),
    y: Math.max(0, Math.min(y, window.innerHeight)),
  };
}

function clampSelection(rect: Selection): Selection {
  const maxW = window.innerWidth;
  const maxH = window.innerHeight;
  const x = Math.max(0, Math.min(rect.x, maxW - MIN_SIZE));
  const y = Math.max(0, Math.min(rect.y, maxH - MIN_SIZE));
  const width = Math.max(MIN_SIZE, Math.min(rect.width, maxW - x));
  const height = Math.max(MIN_SIZE, Math.min(rect.height, maxH - y));
  return { x, y, width, height };
}

function syncImageScale(image: HTMLImageElement): { scaleX: number; scaleY: number } {
  return {
    scaleX: image.naturalWidth / Math.max(1, window.innerWidth),
    scaleY: image.naturalHeight / Math.max(1, window.innerHeight),
  };
}

function selectionToImageCrop(
  rect: Selection,
  image: HTMLImageElement,
  heightOverride?: number,
): SelectionCrop {
  return calculateSelectionCrop(
    rect,
    image.naturalWidth,
    image.naturalHeight,
    window.innerWidth,
    window.innerHeight,
    heightOverride,
  );
}

function ScreenshotOverlay(): React.JSX.Element {
  const { t } = useI18n();
  const overlayLabel = getCurrentWindow().label;
  const bgRef = useRef<HTMLCanvasElement>(null);
  const shotRef = useRef<HTMLCanvasElement>(null);
  const translationCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const excalidrawEditorRef = useRef<AnnotationEditorHandle>(null);
  const shotBaseRef = useRef<HTMLCanvasElement | null>(null);
  const shotViewportRef = useRef<HTMLDivElement>(null);
  const fullImageRef = useRef<HTMLImageElement | null>(null);
  const ocrAutoCopy = useRef<number | null>(null);
  const captureMode = useRef<FullScreenshot["mode"]>("screenshot");
  const [ocrPanelOpen, setOcrPanelOpen] = useState(false);
  const [capturedCursor, setCapturedCursor] =
    useState<import("../../../api/screenshotTypes").FullScreenshot["cursor"]>(null);
  const enteredEditAt = useRef(0);
  const historyImageRef = useRef(false);
  const captureScreenRef = useRef("");
  const lastRegionSaveRef = useRef("");
  const autoCopyRef = useRef<number | null>(null);
  const origin = useRef({ x: 0, y: 0 });
  const pendingWindowSelection = useRef<Selection | null>(null);
  const pendingWindowCandidateIdRef = useRef<string | null>(null);
  const captureGenerationRef = useRef(0);
  const [editorHistoryState, setEditorHistoryState] = useState(EMPTY_EDITOR_HISTORY);
  const backgroundMoveFrame = useRef<number | null>(null);
  const pendingBackgroundPoint = useRef<NativeCanvasPoint | null>(null);
  const draggingRef = useRef(false);
  const selectionPointerIdRef = useRef<number | null>(null);
  const windowSelectionDragModeRef = useRef<WindowSelectionDragMode>("manual");
  const pendingAction = useRef(0);
  const qrRequest = useRef(new RequestGeneration());
  // 递增令牌使得选区变化、关闭或新截图后的迟到 OCR 结果立即失效。
  const imageScaleRef = useRef({ scaleX: 1, scaleY: 1 });

  const [dragging, setDragging] = useState(false);
  const [editorReady, setEditorReady] = useState(false);
  const [editorStatus, setEditorStatus] = useState<AnnotationEditorStatus>("loading");
  const [editorSelection, setEditorSelection] = useState<AnnotationSelectionState>({
    tool: null,
    tools: [],
    count: 0,
  });
  const [windowCandidates, setWindowCandidates] = useState<WindowCandidate[]>([]);
  const [hoveredWindow, setHoveredWindow] = useState<Selection | null>(null);
  const {
    phase,
    busy,
    shotReady,
    error,
    setBusy,
    setShotReady,
    setError,
    beginCapture,
    captureReady,
    beginEditing,
    beginCommit,
    restoreEditing,
    fail,
    reset,
    selection,
    setSelection,
    selectionRef,
  } = useCaptureLifecycle();
  const visibleErrorRef = useRef(error);
  visibleErrorRef.current = error;
  const handleEditorReady = useCallback(() => {
    setEditorReady(true);
    setEditorStatus("ready");
  }, []);
  const handleEditorSelectionChange = useCallback((next: AnnotationSelectionState) => {
    setEditorSelection((previous) => (isSameAnnotationSelection(previous, next) ? previous : next));
  }, []);
  const handleEditorError = useCallback(
    (message: string) => {
      setEditorReady(false);
      setDraftSaving(false);
      setDraftSaved(false);
      setEditorHistoryState(EMPTY_EDITOR_HISTORY);
      setEditorStatus("failed");
      setError(`${message}；仍可复制、保存或贴出未标注的原始截图`);
    },
    [setError],
  );
  const [tool, setTool] = useState<AnnotTool>("select");
  const { visuals, updateVisual, updateSharedColor } = useAnnotationController();
  const [strokeWidth, setStrokeWidth] = useState(6);
  const [shapeKind, setShapeKind] = useState<FrameShape>("rect");
  const [fillStyle, setFillStyle] = useState<FillStyle>("none");
  const [fillColor, setFillColor] = useState("#e03131");
  const [roughness, setRoughness] = useState<Roughness>(2);
  const [roundness, setRoundness] = useState<ToolSettings["roundness"]>("round");
  const [opacity, setOpacity] = useState(100);
  const [startArrowhead, setStartArrowhead] = useState<Arrowhead>("none");
  const [endArrowhead, setEndArrowhead] = useState<Arrowhead>("arrow");
  const [penWidth, setPenWidth] = useState(6);
  const [penPressure, setPenPressure] = useState(true);
  const [highlightWidth, setHighlightWidth] = useState(24);
  const [highlightOpacity, setHighlightOpacity] = useState(0.32);
  const [mosaicBlock, setMosaicBlock] = useState(12);
  const [mosaicEffect, setMosaicEffect] = useState<MosaicEffect>("pixelate");
  const [blurRadius, setBlurRadius] = useState(12);
  const [mosaicBlurSupported] = useState(supportsCanvasBlur);
  const [textStyle, setTextStyle] = useState(DEFAULT_TEXT_STYLE);
  const [numberStyle, setNumberStyle] = useState(DEFAULT_NUMBER_STYLE);
  const [outlineStyle, setOutlineStyle] = useState<AnnotationOutlineConfig>({
    enabled: true,
    color: "#ffffff",
    width: 1,
  });

  const [aspectPreset, setAspectPreset] = useState<AspectPreset>("free");
  const [aspectRatio, setAspectRatio] = useState<AspectRatio | null>(null);
  const [qrResult, setQrResult] = useState<QrDecodeResult | null>(null);
  const [qrPending, setQrPending] = useState(false);
  const [qrError, setQrError] = useState("");
  const [ocrCopyState, setOcrCopyState] = useState<"idle" | "copied" | "failed">("idle");
  const [draftSaving, setDraftSaving] = useState(false);
  const [draftSaved, setDraftSaved] = useState(false);
  const ocrCopyResetTimer = useRef<number | null>(null);
  const [arrowStyle, setArrowStyle] = useState<ArrowStyle>("straight");
  const activeVisual = visuals[visualToolFor(tool) ?? "frame"];
  const lineStyle = "lineStyle" in activeVisual ? activeVisual.lineStyle : DEFAULT_LINE_STYLE;
  const selectedStyleTool = tool === "select" ? editorSelection.tool : tool;
  const optionsTool =
    selectedStyleTool === "mosaic" ||
    selectedStyleTool === "number" ||
    selectedStyleTool === "picker" ||
    isAnnotationStyleTool(selectedStyleTool)
      ? selectedStyleTool
      : null;
  const {
    primaryRef: primaryToolbarRef,
    secondaryRef: secondaryToolbarRef,
    viewportSize,
    primarySize: primaryToolbarSize,
    secondarySize: secondaryToolbarSize,
    compact: compactToolbar,
    popupOpen: toolbarPopupOpen,
    reportPopup: reportToolbarPopup,
    closePopups: closeToolbarPopups,
  } = useOverlayToolbarLayout(phase === "editing", optionsTool);

  useEffect(
    () => () => {
      if (backgroundMoveFrame.current !== null) cancelAnimationFrame(backgroundMoveFrame.current);
      backgroundMoveFrame.current = null;
      pendingBackgroundPoint.current = null;
    },
    [],
  );

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void loadAnnotationEditor().catch((error) => {
        setError(`标注工具预加载失败，可在选区内重试：${String(error)}`);
      });
    }, 50);
    return () => window.clearTimeout(timer);
  }, []);

  useEffect(() => {
    qrRequest.current.cancel();
    setQrResult(null);
    setQrPending(false);
    setQrError("");
  }, [phase, selection?.x, selection?.y, selection?.width, selection?.height]);

  const reportPrimaryPopup = useCallback(
    (open: boolean) => reportToolbarPopup("primary", open),
    [reportToolbarPopup],
  );
  const {
    experience,
    palette,
    paletteBusy,
    paletteLoading,
    paletteError,
    pickerFormat,
    annotationStyles,
    fontFavorites,
    captureSizeUnit,
    toolbarTools,
    configSaving: screenshotConfigSaving,
    styleSaveFailed,
    styleSaveAttempted,
    reloadPalette: loadPalette,
    mutatePalette,
    updateConfig: updateScreenshotConfig,
    updateAnnotationStyles,
  } = useOverlayPreferences({
    onError: setError,
    getGeneration: () => captureGenerationRef.current,
  });

  useEffect(() => {
    const sharedColor = annotationStyles.shape.stroke_color;
    if (experience.shared_color) updateSharedColor(sharedColor);
    else {
      updateVisual("frame", { color: annotationStyles.shape.stroke_color });
      updateVisual("line", { color: annotationStyles.line.stroke_color });
      updateVisual("arrow", { color: annotationStyles.arrow.stroke_color });
      updateVisual("pen", { color: annotationStyles.pen.stroke_color });
    }
    updateVisual("frame", { lineStyle: annotationStyles.shape.stroke_style });
    updateVisual("line", { lineStyle: annotationStyles.line.stroke_style });
    updateVisual("arrow", { lineStyle: annotationStyles.arrow.stroke_style });
    updateVisual("pen", { lineStyle: annotationStyles.pen.stroke_style });
    updateVisual("highlight", {
      color: annotationStyles.highlight.stroke_color,
      lineStyle: annotationStyles.highlight.stroke_style,
    });
    setTextStyle((current) => ({
      ...current,
      color: experience.shared_color ? sharedColor : annotationStyles.text.stroke_color,
      fontSize: annotationStyles.text.font_size,
      font: annotationStyles.text.font_family ?? "microsoft-yahei",
      strokeColor: annotationStyles.text.outline_color,
      strokeWidth: annotationStyles.text.outline_enabled ? annotationStyles.text.outline_width : 0,
    }));
    setArrowStyle(annotationStyles.arrow.arrow_type);
    setStartArrowhead(annotationStyles.arrow.start_arrowhead);
    setEndArrowhead(annotationStyles.arrow.end_arrowhead);
    setPenWidth(normalizeExcalidrawStrokeWidth(annotationStyles.pen.stroke_width));
    setPenPressure(annotationStyles.pen.pressure);
    setHighlightWidth(annotationStyles.highlight.stroke_width);
    setHighlightOpacity(annotationStyles.highlight.opacity);
    setNumberStyle((current) => ({
      ...current,
      backgroundColor: annotationStyles.number.background_color,
      textColor: annotationStyles.number.stroke_color,
      appearance: experience.number_appearance,
      palette: experience.number_palette,
      start: experience.number_start,
      format: experience.number_format,
      renumber: experience.number_renumber,
      comment: experience.number_comment,
      size: annotationStyles.number.marker_size,
    }));
    setMosaicBlock(annotationStyles.mosaic.block_size);
    setMosaicEffect(annotationStyles.mosaic.mosaic_effect);
    setBlurRadius(annotationStyles.mosaic.blur_radius);
  }, [
    annotationStyles,
    experience.shared_color,
    experience.number_appearance,
    experience.number_palette,
    experience.number_start,
    experience.number_format,
    experience.number_renumber,
    experience.number_comment,
    updateSharedColor,
    updateVisual,
  ]);

  useEffect(() => {
    const key = isFrameAnnotationKind(tool)
      ? "shape"
      : tool === "line" ||
          tool === "arrow" ||
          tool === "pen" ||
          tool === "highlight" ||
          tool === "text" ||
          tool === "number" ||
          tool === "mosaic"
        ? tool
        : null;
    if (!key) return;
    const style = annotationStyles[key];
    setStrokeWidth(normalizeExcalidrawStrokeWidth(style.stroke_width));
    setFillStyle(style.fill_style);
    setFillColor(style.background_color);
    setRoughness(style.roughness);
    setOpacity(Math.round(style.opacity * 100));
    setOutlineStyle({
      enabled: style.outline_enabled,
      color: style.outline_color,
      width: style.outline_width,
    });
  }, [annotationStyles, tool]);

  const strokeColor = visuals.frame.color;
  const activeOutline = outlineStyle;

  useEffect(() => {
    if (phase === "capturing") {
      setAspectPreset("free");
      setAspectRatio(null);
    }
  }, [phase]);

  const copyPaletteColor = useCallback(
    async (color: string) => {
      const generation = captureGenerationRef.current;
      const action = pendingAction.current;
      const copied = await window.api.copyText(formatPaletteColor(color, pickerFormat));
      if (!copied) throw new Error("剪贴板未接受颜色文本");
      if (generation !== captureGenerationRef.current || action !== pendingAction.current) return;
      await mutatePalette(() => {
        if (generation !== captureGenerationRef.current || action !== pendingAction.current)
          throw new Error("截图已结束");
        return paletteApi.record(color);
      }, "最近颜色保存失败");
    },
    [mutatePalette, pickerFormat],
  );

  const setPaletteFavorite = useCallback(
    async (color: string, favorite: boolean) => {
      const generation = captureGenerationRef.current;
      const action = pendingAction.current;
      return mutatePalette(
        () => {
          if (generation !== captureGenerationRef.current || action !== pendingAction.current)
            throw new Error("截图已结束");
          return paletteApi.favorite(color, favorite);
        },
        favorite ? "颜色收藏失败" : "取消收藏失败",
      );
    },
    [mutatePalette],
  );

  const displayHeight = selection?.height ?? 0;
  const canAdjustRegion =
    phase === "editing" &&
    shotReady &&
    !busy &&
    (!tool || (tool === "select" && editorSelection.count === 0));
  const selectionSizePanel = (() => {
    const image = fullImageRef.current;
    if (!selection || !image || selection.width <= 0 || selection.height <= 0) return null;
    const viewport = { width: window.innerWidth, height: window.innerHeight };
    return {
      size: getSelectionSize(
        selection,
        image.naturalWidth,
        image.naturalHeight,
        viewport.width,
        viewport.height,
        captureSizeUnit,
      ),
      limits: getSelectionSizeLimits(
        selection,
        image.naturalWidth,
        image.naturalHeight,
        viewport.width,
        viewport.height,
        captureSizeUnit,
      ),
      position: calculateSelectionSizePanelPosition(
        selection,
        phase === "selecting"
          ? SELECTION_SIZE_BADGE_SIZE
          : aspectPreset === "custom"
            ? SELECTION_SIZE_CUSTOM_PANEL_SIZE
            : SELECTION_SIZE_PANEL_SIZE,
        viewport,
      ),
    };
  })();

  const paintBackground = useCallback(
    (rect: Selection | null, holeHeight?: number, _scrollTop = 0, showStroke = true) => {
      const canvas = bgRef.current;
      const image = fullImageRef.current;
      if (!canvas || !image) return;
      imageScaleRef.current = syncImageScale(image);
      paintCaptureBackground(
        canvas,
        image,
        rect ? selectionToImageCrop(rect, image, holeHeight ?? rect.height) : null,
        showStroke,
      );
    },
    [],
  );

  const exportRawPng = useCallback(
    async (background?: HTMLCanvasElement | null): Promise<Uint8Array> => {
      if (editorReady && excalidrawEditorRef.current)
        return excalidrawEditorRef.current.exportPng(background ?? undefined);
      const canvas = shotRef.current;
      if (!canvas) throw new Error("No canvas");

      // A failed editor initialization must not make the capture unusable.
      // The visible canvas is the untouched physical-pixel crop in this state.
      if (editorStatus === "loading") throw new Error("标注编辑器仍在加载，请稍候");
      const base = background ?? shotBaseRef.current;
      if (!base) throw new Error("Screenshot base is unavailable");
      const exportCanvas = document.createElement("canvas");
      exportCanvas.width = base.width;
      exportCanvas.height = base.height;
      const ctx = exportCanvas.getContext("2d");
      if (!ctx) throw new Error("Canvas unavailable");
      ctx.imageSmoothingEnabled = false;
      ctx.drawImage(base, 0, 0);

      const blob = await new Promise<Blob>((resolve, reject) => {
        exportCanvas.toBlob(
          (b) => (b ? resolve(b) : reject(new Error("toBlob failed"))),
          "image/png",
        );
      });
      return new Uint8Array(await blob.arrayBuffer());
    },
    [editorReady, editorStatus],
  );

  const cursorCapture = useCapturedCursor({
    cursor: capturedCursor,
    generation: captureGenerationRef.current,
    enabled: phase === "selecting" || phase === "editing",
    blocked: toolbarPopupOpen,
    imageWidth: fullImageRef.current?.naturalWidth ?? window.innerWidth,
    imageHeight: fullImageRef.current?.naturalHeight ?? window.innerHeight,
    selection,
    onError: setError,
  });
  const exportPng = async () => {
    // Freeze the displayed background before any encoding/annotation awaits.
    const background = translationCanvasRef.current ?? shotBaseRef.current;
    return decorateCapturePng(
      await cursorCapture.composite(
        await exportRawPng(background),
        selection && fullImageRef.current
          ? selectionToImageCrop(selection, fullImageRef.current)
          : null,
      ),
      experience,
    );
  };

  const exportOcrPng = useCallback(async (): Promise<Uint8Array> => {
    const canvas = shotRef.current;
    const source = document.createElement("canvas");
    const ctx = source.getContext("2d");
    if (!ctx) throw new Error("Canvas unavailable");
    ctx.imageSmoothingEnabled = false;
    const frozenImage = fullImageRef.current;
    // 始终从冻结原图重新裁切，避免矩形、画笔、文字等标注影响 OCR。
    if (frozenImage && selection) {
      const crop = selectionToImageCrop(selection, frozenImage);
      source.width = crop.outputWidth;
      source.height = crop.outputHeight;
      ctx.drawImage(
        frozenImage,
        crop.sourceX,
        crop.sourceY,
        crop.sourceWidth,
        crop.sourceHeight,
        0,
        0,
        crop.outputWidth,
        crop.outputHeight,
      );
    } else if (canvas) {
      source.width = canvas.width;
      source.height = canvas.height;
      ctx.drawImage(canvas, 0, 0);
    } else {
      throw new Error("No canvas");
    }
    const blob = await new Promise<Blob>((resolve, reject) => {
      source.toBlob(
        (value) => (value ? resolve(value) : reject(new Error("toBlob failed"))),
        "image/png",
      );
    });
    return new Uint8Array(await blob.arrayBuffer());
  }, [selection]);

  const runCommittedImageAction = useCommittedImageAction({
    pendingAction,
    exportPng,
    beginCommit,
    restoreEditing,
    setBusy,
    fail,
  });

  const getCaptureCrop = useCallback(() => {
    const frozenImage = fullImageRef.current;
    const generation = captureGenerationRef.current;
    if (!frozenImage || !selection || generation <= 0) return null;
    const crop = selectionToImageCrop(selection, frozenImage);
    const x = Math.max(0, Math.round(crop.sourceX));
    const y = Math.max(0, Math.round(crop.sourceY));
    const width = Math.max(1, Math.min(frozenImage.naturalWidth - x, Math.round(crop.sourceWidth)));
    const height = Math.max(
      1,
      Math.min(frozenImage.naturalHeight - y, Math.round(crop.sourceHeight)),
    );
    if (width <= 0 || height <= 0) return null;
    return { generation, x, y, width, height };
  }, [selection]);

  const directFastPathCrop = useCallback(() => {
    if (excalidrawEditorRef.current?.hasElements?.()) return null;
    if (translationCanvasRef.current) return null;
    if (cursorCapture.preview) return null;
    if (experience.radius || experience.border || experience.shadow) return null;
    return getCaptureCrop();
  }, [cursorCapture.preview, experience.border, experience.radius, experience.shadow, getCaptureCrop]);

  const commitCaptureAction = useCallback(
    (
      kind: "copy" | "save" | "pin",
      fallbackConsume: (imageId: string) => Promise<unknown>,
      fallbackError: string,
    ) => {
      const crop = directFastPathCrop();
      const fastFn =
        kind === "copy"
          ? window.api.copyCaptureRegion
          : kind === "save"
            ? window.api.saveCaptureRegion
            : window.api.pinCaptureRegion;
      if (crop && typeof fastFn === "function") {
        const action = ++pendingAction.current;
        setBusy(true);
        beginCommit();
        return Promise.resolve(fastFn(crop))
          .then((result) => {
            if (result === false && action === pendingAction.current) {
              restoreEditing();
            }
            return result;
          })
          .catch((error) => {
            if (action === pendingAction.current) {
              fail(error instanceof Error ? error.message : String(error) || fallbackError, "editing");
            }
            return false;
          })
          .finally(() => {
            if (action === pendingAction.current) setBusy(false);
          });
      }
      return runCommittedImageAction(fallbackConsume, fallbackError);
    },
    [beginCommit, directFastPathCrop, fail, restoreEditing, runCommittedImageAction],
  );

  const {
    panel: ocrPanel,
    running: ocrRunning,
    recognize: recognizeSelection,
    dismiss: dismissOcr,
  } = useOcr({
    enabled: Boolean(selection && shotReady),
    exportPng: exportOcrPng,
    getCaptureCrop,
    engineFailed: t.ocr.engineFailed,
  });

  const ocrResultRef = useRef(ocrPanel.result);
  ocrResultRef.current = ocrPanel.result;

  const { decode: decodeQr } = useQrDecoder({
    exportPng: exportOcrPng,
    getCaptureCrop,
    request: qrRequest,
    onStart: () => {
      setQrResult({ contents: [], codes: [], width: 0, height: 0 });
      setQrPending(true);
      setQrError("");
    },
    onResult: (result) => {
      setQrResult(result);
      setQrPending(false);
    },
    onError: (message) => {
      setQrError(message);
      setQrPending(false);
    },
  });

  const runOcr = useCallback(() => {
    setOcrCopyState("idle");
    setOcrPanelOpen(true);
    if (!ocrPanel.result && !ocrRunning) recognizeSelection();
  }, [recognizeSelection, ocrPanel.result, ocrRunning]);

  useEffect(() => {
    if (ocrAutoCopy.current !== captureGenerationRef.current || !ocrPanel.result || ocrRunning)
      return;
    ocrAutoCopy.current = null;
    const generation = captureGenerationRef.current;
    const result = ocrPanel.result;
    const markdown = captureMode.current === "ocr_markdown";
    void copyRecognizedOutput(result, markdown, window.api.copyText)
      .then(() => {
        if (generation !== captureGenerationRef.current || result !== ocrResultRef.current) return;
        setOcrCopyState("copied");
      })
      .catch((error) => {
        if (generation === captureGenerationRef.current && result === ocrResultRef.current) {
          setOcrCopyState("failed");
          setError(String(error));
        }
      });
  }, [ocrPanel.result, ocrRunning, setError]);

  const closeOcr = useCallback(() => {
    setOcrPanelOpen(false);
    setOcrCopyState("idle");
  }, []);

  const copyOcrResult = useCallback(async () => {
    const text = ocrPanel.result?.text.trim();
    if (!text) return;
    const result = ocrPanel.result;
    const generation = captureGenerationRef.current;
    const isCurrent = () =>
      generation === captureGenerationRef.current && result === ocrResultRef.current;
    if (ocrCopyResetTimer.current !== null) window.clearTimeout(ocrCopyResetTimer.current);
    try {
      const copied = await window.api.copyText(ocrPanel.result!.text);
      if (!isCurrent()) return;
      if (!copied) throw new Error("clipboard rejected OCR text");
      setOcrCopyState("copied");
    } catch {
      if (!isCurrent()) return;
      setOcrCopyState("failed");
    }
    ocrCopyResetTimer.current = window.setTimeout(() => {
      if (isCurrent()) setOcrCopyState("idle");
      ocrCopyResetTimer.current = null;
    }, 1400);
  }, [ocrPanel.result]);

  useEffect(
    () => () => {
      if (ocrCopyResetTimer.current !== null) window.clearTimeout(ocrCopyResetTimer.current);
    },
    [],
  );

  useLayoutEffect(() => {
    dismissOcr();
    setOcrCopyState("idle");
    setOcrPanelOpen(false);
  }, [dismissOcr, selection?.x, selection?.y, selection?.width, selection?.height]);

  const cancelOverlay = useCallback(() => {
    // Invalidate an export that is still waiting for canvas encoding before it
    // reaches the native pin/save/copy command.
    pendingAction.current += 1;
    dismissOcr();
    qrRequest.current.cancel();
    void window.api
      .closeOverlay()
      .then(() => reset())
      .catch((error) => fail(`关闭截图失败，请重试：${String(error)}`, "selecting"));
  }, [dismissOcr, reset, fail]);

  useCaptureBootstrap({
    label: overlayLabel,
    onCapture: async (shot, isCurrent) => {
      pendingAction.current += 1;
      beginCapture();
      historyImageRef.current = false;
      dismissOcr();
      setOcrPanelOpen(false);
      captureMode.current = shot.mode;
      captureGenerationRef.current = shot.generation;
      setCapturedCursor(shot.cursor ?? null);
      captureScreenRef.current = String(shot.screenId ?? shot.overlayLabel);
      lastRegionSaveRef.current = "";
      autoCopyRef.current = null;
      ocrAutoCopy.current = null;
      setEditorReady(false);
      setDraftSaving(false);
      setDraftSaved(false);
      setEditorHistoryState(EMPTY_EDITOR_HISTORY);
      setEditorStatus("loading");
      setEditorSelection({ tool: null, tools: [], count: 0 });
      const img = await loadImageFromUrl(shot.url);
      if (!isCurrent()) return;
      void loadPalette();
      draggingRef.current = false;
      selectionPointerIdRef.current = null;
      windowSelectionDragModeRef.current = "manual";
      pendingWindowSelection.current = null;
      pendingWindowCandidateIdRef.current = null;
      pendingBackgroundPoint.current = null;
      setDragging(false);
      setSelection(null);
      setWindowCandidates(shot.windowCandidates ?? []);
      setHoveredWindow(fullScreenCandidate(window.innerWidth, window.innerHeight));
      setTool(null);
      fullImageRef.current = img;
      imageScaleRef.current = syncImageScale(img);
      if (!bgRef.current)
        await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
      if (!isCurrent()) return;
      const canvas = bgRef.current;
      if (!canvas) throw new Error("截图背景画布尚未挂载");
      canvas.width = shot.imageWidth;
      canvas.height = shot.imageHeight;
      imageScaleRef.current = syncImageScale(img);
      const initial = shot.initialSelection ? clampSelection(shot.initialSelection) : null;
      paintBackground(
        initial ?? fullScreenCandidate(window.innerWidth, window.innerHeight),
        undefined,
        0,
        !!initial,
      );
      captureReady();
      if (initial) enterEditMode(initial);
      await waitForOverlayPaint();
    },
    onError: (message) => fail(message, "selecting"),
  });

  useEffect(() => {
    if (phase === "idle" || phase === "capturing") return;
    if (phase === "editing" && selection) {
      paintBackground(selection, selection.height);
      return;
    }
    const candidate = phase === "selecting" && !dragging ? hoveredWindow : null;
    paintBackground(selection ?? candidate, undefined, 0, !candidate || !!selection);
  }, [selection, phase, dragging, hoveredWindow, paintBackground]);

  const enterEditMode = useCallback(
    (rect: Selection, allowDoubleClickCopy = false) => {
      const image = fullImageRef.current;
      const bg = bgRef.current;
      if (!image || !bg) {
        setError("Screenshot not ready");
        return;
      }

      const clamped = moveCaptureSelection(
        clampSelection(rect),
        0,
        0,
        image.naturalWidth,
        image.naturalHeight,
        window.innerWidth,
        window.innerHeight,
      );
      imageScaleRef.current = syncImageScale(image);
      enteredEditAt.current = allowDoubleClickCopy ? performance.now() : -Infinity;

      beginEditing();
      setEditorReady(false);
      setEditorStatus("loading");
      const initialTool =
        experience.remember_tool && toolbarTools.some((item) => item.id === experience.last_tool)
          ? (experience.last_tool as AnnotTool)
          : "select";
      setTool(initialTool);
      setSelection(clamped);
      setHoveredWindow(null);
      paintBackground(clamped, clamped.height, 0, true);

      // A later capture must not receive this crop callback.
      const generation = captureGenerationRef.current;
      requestAnimationFrame(() => {
        if (generation !== captureGenerationRef.current || fullImageRef.current !== image) return;
        const canvas = shotRef.current;
        if (!canvas) {
          setError("Editor canvas missing");
          return;
        }
        const crop = selectionToImageCrop(clamped, image);

        canvas.width = crop.outputWidth;
        canvas.height = crop.outputHeight;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        const base = document.createElement("canvas");
        base.width = crop.outputWidth;
        base.height = crop.outputHeight;
        const baseContext = base.getContext("2d", { willReadFrequently: true });
        if (!baseContext) return;
        baseContext.imageSmoothingEnabled = false;
        baseContext.drawImage(
          image,
          crop.sourceX,
          crop.sourceY,
          crop.sourceWidth,
          crop.sourceHeight,
          0,
          0,
          crop.outputWidth,
          crop.outputHeight,
        );
        shotBaseRef.current = base;
        // Excalidraw is a transparent annotation layer. Keep the immutable
        // crop on the visible canvas underneath it instead of clearing the
        // only on-screen copy of the screenshot.
        ctx.clearRect(0, 0, canvas.width, canvas.height);
        ctx.imageSmoothingEnabled = false;
        ctx.drawImage(base, 0, 0);
        setShotReady(true);
        setError(null);
      });
    },
    [
      beginEditing,
      paintBackground,
      setSelection,
      experience.remember_tool,
      experience.last_tool,
      toolbarTools,
    ],
  );

  const createRecropBaseline = useCallback((): SelectionRecropBaseline | null => {
    const image = fullImageRef.current;
    const canvas = shotRef.current;
    if (!image || !canvas || !selection) return null;
    return {
      baseCrop: selectionToImageCrop(selection, image),
    };
  }, [selection]);

  // Re-derives the crop for a new region from the immutable screenshot.
  const recropSelection = useCallback(
    (next: Selection, _baseline: SelectionRecropBaseline) => {
      const image = fullImageRef.current;
      const canvas = shotRef.current;
      if (!image || !canvas) return;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;

      next = moveCaptureSelection(
        next,
        0,
        0,
        image.naturalWidth,
        image.naturalHeight,
        window.innerWidth,
        window.innerHeight,
      );
      const crop = selectionToImageCrop(next, image);
      if (canvas.width !== crop.outputWidth) canvas.width = crop.outputWidth;
      if (canvas.height !== crop.outputHeight) canvas.height = crop.outputHeight;
      const base = shotBaseRef.current ?? document.createElement("canvas");
      if (base.width !== crop.outputWidth) base.width = crop.outputWidth;
      if (base.height !== crop.outputHeight) base.height = crop.outputHeight;
      const baseContext = base.getContext("2d", { willReadFrequently: true });
      if (!baseContext) return;
      baseContext.imageSmoothingEnabled = false;
      baseContext.drawImage(
        image,
        crop.sourceX,
        crop.sourceY,
        crop.sourceWidth,
        crop.sourceHeight,
        0,
        0,
        crop.outputWidth,
        crop.outputHeight,
      );
      shotBaseRef.current = base;
      ctx.imageSmoothingEnabled = false;
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      ctx.drawImage(base, 0, 0);

      paintBackground(next, next.height, 0, true);
      setSelection(next);
    },
    [paintBackground, setSelection],
  );

  const translationVisibleRef = useRef(false);
  const selectionDrag = useSelectionDrag({
    enabled: phase === "editing" && shotReady && !busy && editorStatus !== "loading",
    blocked: toolbarPopupOpen || Boolean(excalidrawEditorRef.current?.isEditingText()),
    spaceBlocked: () => tool === "picker" || translationVisibleRef.current,
    generation: captureGenerationRef.current,
    selection,
    createBaseline: createRecropBaseline,
    resolve: (origin, handle, dx, dy) => {
      const image = fullImageRef.current;
      if (!image) return origin;
      if (handle === "move")
        return moveCaptureSelection(
          origin,
          dx,
          dy,
          image.naturalWidth,
          image.naturalHeight,
          window.innerWidth,
          window.innerHeight,
        );
      return aspectRatio && !["n", "e", "s", "w"].includes(handle)
        ? resizeSelectionWithAspectRatio(
            origin,
            handle as "nw" | "ne" | "sw" | "se",
            dx,
            dy,
            aspectRatio,
            image.naturalWidth,
            image.naturalHeight,
            window.innerWidth,
            window.innerHeight,
          )
        : resizeRect(origin, handle, dx, dy);
    },
    commit: recropSelection,
    clickBlank: () => excalidrawEditorRef.current?.clearSelection(),
  });
  const adjustingRegion = Boolean(selectionDrag.preview);
  const automaticOcrKey =
    (phase === "editing" || phase === "committing") && shotReady && selection && !adjustingRegion
      ? `${captureGenerationRef.current}:${selection.x}:${selection.y}:${selection.width}:${selection.height}`
      : null;
  useAutomaticOcr(
    automaticOcrKey,
    () => {
      if (captureMode.current === "quick_ocr" || captureMode.current === "ocr_markdown") {
        ocrAutoCopy.current = captureGenerationRef.current;
        if (captureMode.current === "ocr_markdown") setOcrPanelOpen(true);
      }
      if (!ocrPanel.result) recognizeSelection();
    },
    dismissOcr,
  );
  const translation = useScreenshotTranslation(
    automaticOcrKey,
    ocrPanel,
    shotBaseRef.current,
    recognizeSelection,
  );
  translationVisibleRef.current = translation.visible;
  const autoTranslatedGenRef = useRef<number | null>(null);
  useEffect(() => {
    if (
      !experience.auto_translate_after_ocr ||
      phase !== "editing" ||
      !ocrPanel.result?.text.trim() ||
      ocrRunning ||
      translation.visible ||
      translation.running
    )
      return;
    const generation = captureGenerationRef.current;
    if (autoTranslatedGenRef.current === generation) return;
    autoTranslatedGenRef.current = generation;
    translation.toggle();
  }, [experience.auto_translate_after_ocr, ocrPanel.result, ocrRunning, phase, translation]);
  const hoveredTranslationPairRef = useRef<{ original: string; translated: string } | null>(null);
  if (!translation.showingTranslated) hoveredTranslationPairRef.current = null;
  translationCanvasRef.current = translationExportBackground(
    null,
    translation.exportAppearance,
    translation.visible,
  );
  const canSelectOcr =
    !busy &&
    shotReady &&
    editorStatus !== "loading" &&
    !adjustingRegion &&
    (!tool || tool === "select") &&
    editorSelection.count === 0;
  const viewSelection = selectionDrag.preview ?? selection;
  useLayoutEffect(() => {
    const next = selectionDrag.preview ?? selection,
      image = fullImageRef.current,
      canvas = shotRef.current;
    if (phase !== "editing" || !next || !image || !canvas || !shotReady) return;
    const crop = selectionToImageCrop(next, image);
    if (canvas.width !== crop.outputWidth) canvas.width = crop.outputWidth;
    if (canvas.height !== crop.outputHeight) canvas.height = crop.outputHeight;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    canvas.style.width = next.width + "px";
    canvas.style.height = next.height + "px";
    canvas.style.left = "0px";
    canvas.style.top = "0px";
    ctx.imageSmoothingEnabled = false;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(
      image,
      crop.sourceX,
      crop.sourceY,
      crop.sourceWidth,
      crop.sourceHeight,
      0,
      0,
      crop.outputWidth,
      crop.outputHeight,
    );
    if (!selectionDrag.preview && translation.appearance)
      ctx.drawImage(translation.appearance.canvas, 0, 0);
    paintBackground(next, next.height, 0, true);
  }, [selectionDrag.preview, selection, phase, shotReady, paintBackground, translation.appearance]);

  const applySelectionOutputSize = useCallback(
    (requested: Partial<OutputSize>) => {
      const image = fullImageRef.current;
      const baseline = createRecropBaseline();
      if (!canAdjustRegion || !image || !selection || !baseline) return false;
      const next = resizeSelectionToSize(
        selection,
        requested,
        captureSizeUnit,
        image.naturalWidth,
        image.naturalHeight,
        window.innerWidth,
        window.innerHeight,
        aspectRatio,
      );
      if (!next) return false;
      if (next.width === selection.width && next.height === selection.height) return true;

      recropSelection(next, baseline);
      return true;
    },
    [
      canAdjustRegion,
      createRecropBaseline,
      recropSelection,
      selection,
      aspectRatio,
      captureSizeUnit,
    ],
  );

  const changeAspectPreset = useCallback(
    (preset: AspectPreset, custom?: AspectRatio) => {
      const image = fullImageRef.current;
      if (!selection || !image) return;
      if (preset === "free") {
        setAspectPreset("free");
        setAspectRatio(null);
        return;
      }
      if (preset === "custom" && !custom) {
        setAspectPreset("custom");
        setAspectRatio(null);
        return;
      }
      const currentCrop = selectionToImageCrop(selection, image);
      const presets: Record<Exclude<AspectPreset, "free" | "current" | "custom">, AspectRatio> = {
        "1:1": { width: 1, height: 1 },
        "4:3": { width: 4, height: 3 },
        "16:9": { width: 16, height: 9 },
        "9:16": { width: 9, height: 16 },
      };
      const nextRatio =
        preset === "current"
          ? normalizeAspectRatio(currentCrop.outputWidth, currentCrop.outputHeight)
          : preset === "custom"
            ? custom && normalizeAspectRatio(custom.width, custom.height)
            : presets[preset];
      if (!nextRatio) {
        setError("自定义比例必须是大于零的数字");
        return;
      }
      if (preset === "current") {
        setAspectPreset(preset);
        setAspectRatio(nextRatio);
        return;
      }
      const fitted = fitSelectionToAspectRatio(
        selection,
        nextRatio,
        image.naturalWidth,
        image.naturalHeight,
        window.innerWidth,
        window.innerHeight,
      );
      if (!fitted) {
        setError("当前选区无法容纳该比例");
        return;
      }
      setAspectPreset(preset);
      setAspectRatio(nextRatio);
      if (fitted.width !== selection.width || fitted.height !== selection.height) {
        const baseline = createRecropBaseline();
        if (!baseline) return;
        recropSelection(fitted, baseline);
      }
    },
    [createRecropBaseline, recropSelection, selection, setError],
  );

  function cancelArrowGesture() {
    return Boolean(excalidrawEditorRef.current?.cancelArrow());
  }

  useOverlayKeyboard({
    blocked: toolbarPopupOpen,
    tool,
    phase,
    hasSelectedText: false,
    hasSelectedNumber: false,
    hasSelectedRaster: false,
    shotReady,
    busy,
    editorActive: editorReady,
    hasEditorSelection: editorSelection.count > 0,
    isEditingText: () => excalidrawEditorRef.current?.isEditingText() ?? false,
    dismissTransientPanel: () => {
      if (qrResult !== null) {
        qrRequest.current.cancel();
        setQrResult(null);
        setQrPending(false);
        setQrError("");
        return true;
      }
      if (translation.visible || translation.running) {
        translation.hide();
        return true;
      }
      if (ocrRunning || ocrPanel.result || ocrPanel.error) {
        closeOcr();
        return true;
      }
      return false;
    },
    selectedOcrText: () => (canSelectOcr ? selectedOcrText() : ""),
    copyOcrSelection: (text) => {
      const key = automaticOcrKey;
      const generation = captureGenerationRef.current;
      const result = ocrPanel.result;
      void window.api
        .copyText(text)
        .then((copied) => {
          if (generation !== captureGenerationRef.current || result !== ocrResultRef.current)
            return;
          if (!copied) throw new Error("剪贴板未接受文字");
          setOcrCopyState("copied");
          if (ocrCopyResetTimer.current !== null) window.clearTimeout(ocrCopyResetTimer.current);
          ocrCopyResetTimer.current = window.setTimeout(() => {
            if (generation === captureGenerationRef.current && result === ocrResultRef.current)
              setOcrCopyState("idle");
          }, 1400);
        })
        .catch((error) => {
          if (key && generation === captureGenerationRef.current && result === ocrResultRef.current)
            setError(`复制文字失败：${String(error)}`);
        });
    },
    hoveredTranslationPair: () =>
      canSelectOcr && translation.showingTranslated ? hoveredTranslationPairRef.current : null,
    copyHoveredTranslation: (text, kind) => {
      translation.copyHoveredPair(text, kind, window.api.copyText);
    },
    canCopyAllTranslation: translation.visible && translation.hasTranslatedBlocks,
    copyAllTranslation: () => {
      translation.copyAllTranslated(window.api.copyText);
    },
    canPeekOriginal: phase === "editing" && shotReady && translation.visible,
    onPeekOriginalChange: translation.setPeekingOriginal,
    copyPickerHex: () => {},
    exitPicker: () => {
      setTool(null);
    },
    cancelArrow: cancelArrowGesture,
    clearSelection: () => {
      excalidrawEditorRef.current?.clearSelection();
    },
    returnToSelect: () => {
      setTool("select");
      excalidrawEditorRef.current?.setTool("select");
    },
    deleteSelection: () => {},
    cancel: cancelOverlay,
    undo: () => excalidrawEditorRef.current?.undo(),
    redo: () => excalidrawEditorRef.current?.redo(),
    save: () => {
      void commitCaptureAction("save", window.api.saveImage, "保存截图失败");
    },
    pin: () => {
      void commitCaptureAction("pin", window.api.pinImage, "贴图失败");
    },
    ocr: () => {
      if (ocrPanel.result) {
        setOcrPanelOpen(true);
        void copyOcrResult();
        return;
      }
      ocrAutoCopy.current = captureGenerationRef.current;
      runOcr();
    },
    changeTool: (next) => {
      const transition = resolveToolbarToolSelection(tool, next as AnnotTool, false);
      if (transition.dismissQr && qrResult !== null) {
        qrRequest.current.cancel();
        setQrResult(null);
        setQrPending(false);
        setQrError("");
      }
      if (transition.hideTranslation) translation.hide();
      if (isFrameAnnotationKind(transition.nextTool)) setShapeKind(transition.nextTool);
      setTool(transition.nextTool);
      excalidrawEditorRef.current?.setTool(transition.nextTool);
    },
    confirm: () => {
      void commitCaptureAction("copy", window.api.copyImage, "复制截图失败");
    },
  });

  useEffect(() => {
    const adjustWindowSelection = (event: KeyboardEvent): void => {
      if (phase !== "selecting" || busy || !hoveredWindow) return;
      if (event.key === "Enter") {
        event.preventDefault();
        enterEditMode(clampSelection(hoveredWindow));
        return;
      }
      const offsets: Record<string, [number, number]> = {
        ArrowLeft: [-1, 0],
        ArrowRight: [1, 0],
        ArrowUp: [0, -1],
        ArrowDown: [0, 1],
      };
      const offset = offsets[event.key];
      if (!offset) return;
      event.preventDefault();
      setHoveredWindow((current) => (current ? moveRect(current, offset[0], offset[1]) : current));
    };
    window.addEventListener("keydown", adjustWindowSelection);
    return () => window.removeEventListener("keydown", adjustWindowSelection);
  }, [busy, enterEditMode, hoveredWindow, phase]);

  const reportSelectionTrace = useCallback(
    (
      stage: CaptureSelectionTrace["stage"],
      point: { x: number; y: number },
      currentSelection: Selection | null,
      candidateId: string | null,
      dragMode: WindowSelectionDragMode,
    ) => {
      const generation = captureGenerationRef.current;
      if (!generation) return;
      const trace: CaptureSelectionTrace = {
        stage,
        pointerX: point.x,
        pointerY: point.y,
        selection: currentSelection ? { ...currentSelection } : null,
        candidateId,
        dragMode,
        viewportWidth: window.innerWidth,
        viewportHeight: window.innerHeight,
        devicePixelRatio: window.devicePixelRatio,
      };
      void window.api.reportCaptureRendered(generation, overlayLabel, trace).catch((cause) => {
        console.warn("截图区域诊断日志写入失败", cause);
      });
    },
    [overlayLabel],
  );

  const resolveCandidate = useElementCandidates({
    enabled: phase === "selecting" && !dragging && !toolbarPopupOpen,
    generation: captureGenerationRef.current,
    mode: experience.detection,
    windows: windowCandidates,
    onCandidate: (candidate) => {
      if (phase === "selecting" && !draggingRef.current)
        setHoveredWindow(candidate ?? fullScreenCandidate(window.innerWidth, window.innerHeight));
    },
  });
  const flushBackgroundMove = useCallback(() => {
    if (backgroundMoveFrame.current !== null) {
      cancelAnimationFrame(backgroundMoveFrame.current);
      backgroundMoveFrame.current = null;
    }
    const pending = pendingBackgroundPoint.current;
    pendingBackgroundPoint.current = null;
    if (!pending || phase !== "selecting") return;

    const point = clampPoint(pending.clientX, pending.clientY);
    if (!draggingRef.current) {
      const candidate = resolveCandidate(point.x, point.y);
      const next = candidate
        ? { x: candidate.x, y: candidate.y, width: candidate.width, height: candidate.height }
        : fullScreenCandidate(window.innerWidth, window.innerHeight);
      setHoveredWindow((current) => {
        if (
          current?.x === next?.x &&
          current?.y === next?.y &&
          current?.width === next?.width &&
          current?.height === next?.height
        )
          return current;
        return next;
      });
      return;
    }

    const previousMode = windowSelectionDragModeRef.current;
    windowSelectionDragModeRef.current = advanceWindowSelectionDragMode(
      previousMode,
      origin.current,
      point,
    );
    if (windowSelectionDragModeRef.current === "candidate" && pendingWindowSelection.current)
      return;
    const candidateId = pendingWindowCandidateIdRef.current;
    pendingWindowSelection.current = null;
    pendingWindowCandidateIdRef.current = null;
    const nextSelection = aspectRatio
      ? selectWithAspectRatio(
          origin.current,
          point,
          aspectRatio,
          fullImageRef.current?.naturalWidth ?? window.innerWidth,
          fullImageRef.current?.naturalHeight ?? window.innerHeight,
          window.innerWidth,
          window.innerHeight,
        )
      : clampSelection(normalizeRect(origin.current.x, origin.current.y, point.x, point.y));
    setSelection(nextSelection);
    if (previousMode === "candidate")
      reportSelectionTrace("manual-selection-start", point, nextSelection, candidateId, "manual");
  }, [aspectRatio, phase, reportSelectionTrace, setSelection, windowCandidates, resolveCandidate]);

  const onBgPointerDown = useCallback(
    (event: ReactPointerEvent<HTMLCanvasElement>) => {
      if (phase !== "selecting" || busy || event.button !== 0) return;
      event.preventDefault();
      if (backgroundMoveFrame.current !== null) {
        cancelAnimationFrame(backgroundMoveFrame.current);
        backgroundMoveFrame.current = null;
      }
      pendingBackgroundPoint.current = null;
      event.currentTarget.setPointerCapture(event.pointerId);
      selectionPointerIdRef.current = event.pointerId;
      draggingRef.current = true;
      setDragging(true);
      const point = clampPoint(event.clientX, event.clientY);
      origin.current = point;
      const candidate = resolveCandidate(point.x, point.y);
      const candidateSelection = candidate
        ? { x: candidate.x, y: candidate.y, width: candidate.width, height: candidate.height }
        : fullScreenCandidate(window.innerWidth, window.innerHeight);
      pendingWindowSelection.current = candidateSelection;
      pendingWindowCandidateIdRef.current = candidate?.id ?? null;
      windowSelectionDragModeRef.current = candidateSelection ? "candidate" : "manual";
      setHoveredWindow(null);
      setSelection(candidateSelection ?? { x: point.x, y: point.y, width: 0, height: 0 });
      reportSelectionTrace(
        "pointer-down",
        point,
        candidateSelection,
        candidate?.id ?? null,
        windowSelectionDragModeRef.current,
      );
    },
    [busy, phase, reportSelectionTrace, setSelection, windowCandidates, resolveCandidate],
  );

  const onBgPointerMove = useCallback(
    (event: ReactPointerEvent<HTMLCanvasElement>) => {
      if (
        draggingRef.current &&
        selectionPointerIdRef.current !== null &&
        event.pointerId !== selectionPointerIdRef.current
      )
        return;
      pendingBackgroundPoint.current = { clientX: event.clientX, clientY: event.clientY };
      if (backgroundMoveFrame.current === null) {
        backgroundMoveFrame.current = requestAnimationFrame(flushBackgroundMove);
      }
    },
    [flushBackgroundMove],
  );

  const onBgPointerUp = useCallback(
    (event: ReactPointerEvent<HTMLCanvasElement>) => {
      if (selectionPointerIdRef.current !== event.pointerId) return;
      pendingBackgroundPoint.current = { clientX: event.clientX, clientY: event.clientY };
      flushBackgroundMove();
      if (event.currentTarget.hasPointerCapture(event.pointerId))
        event.currentTarget.releasePointerCapture(event.pointerId);
      selectionPointerIdRef.current = null;
      const wasDragging = draggingRef.current;
      draggingRef.current = false;
      setDragging(false);
      if (!wasDragging || phase !== "selecting") return;
      const completedMode = windowSelectionDragModeRef.current;
      const completedCandidateId = pendingWindowCandidateIdRef.current;
      pendingWindowSelection.current = null;
      pendingWindowCandidateIdRef.current = null;
      windowSelectionDragModeRef.current = "manual";
      const current = selectionRef.current;
      reportSelectionTrace(
        "pointer-up",
        clampPoint(event.clientX, event.clientY),
        current,
        completedCandidateId,
        completedMode,
      );
      if (current && current.width >= MIN_SIZE && current.height >= MIN_SIZE) {
        enterEditMode(clampSelection(current), completedMode === "candidate");
      } else {
        setSelection(null);
      }
    },
    [enterEditMode, flushBackgroundMove, phase, reportSelectionTrace, setSelection, selectionRef],
  );

  const onBgPointerCancel = useCallback(
    (event: ReactPointerEvent<HTMLCanvasElement>) => {
      if (selectionPointerIdRef.current !== event.pointerId) return;
      if (event.currentTarget.hasPointerCapture(event.pointerId))
        event.currentTarget.releasePointerCapture(event.pointerId);
      selectionPointerIdRef.current = null;
      draggingRef.current = false;
      pendingWindowSelection.current = null;
      pendingWindowCandidateIdRef.current = null;
      windowSelectionDragModeRef.current = "manual";
      pendingBackgroundPoint.current = null;
      setDragging(false);
      setSelection(null);
      setHoveredWindow(null);
    },
    [setSelection],
  );

  const shotViewportHeight = displayHeight;
  const editorCrop: AnnotationCrop | null =
    selection && fullImageRef.current
      ? selectionToImageCrop(selection, fullImageRef.current)
      : null;

  const secondarySize =
    optionsTool && secondaryToolbarSize.width > 0 ? secondaryToolbarSize : undefined;
  const toolbarLayout =
    selection && phase === "editing" && primaryToolbarSize.width > 0
      ? calculateToolbarLayout(selection, viewportSize, primaryToolbarSize, secondarySize)
      : undefined;
  const primaryToolbarMeasured = Boolean(toolbarLayout);
  const secondaryToolbarMeasured = Boolean(
    optionsTool && secondarySize && toolbarLayout?.secondary,
  );

  // Tools usable as soon as crop is on canvas — only lock while an action is running
  const toolsLocked = busy || !shotReady || editorStatus !== "ready";
  const actionsLocked = busy || !shotReady || editorStatus === "loading";
  const toolSettings: ToolSettings = {
    mixedProperties: editorSelection.mixedProperties ?? [],
    strokeColor:
      tool === "highlight"
        ? visuals.highlight.color
        : tool === "text"
          ? textStyle.color
          : strokeColor,
    outline: activeOutline,
    strokeWidth,
    shapeKind,
    lineStyle,
    fillStyle,
    fillColor,
    roughness,
    roundness,
    opacity,
    arrowStyle,
    startArrowhead,
    endArrowhead,
    penWidth,
    penPressure,
    highlightWidth,
    highlightOpacity,
    mosaicBlock,
    mosaicEffect,
    blurRadius,
    pickerFormat,
    textStyle,
    numberStyle,
  };
  const displayedToolSettings: ToolSettings =
    editorSelection.count > 0
      ? {
          ...toolSettings,
          ...(editorSelection.strokeColor === undefined
            ? {}
            : { strokeColor: editorSelection.strokeColor }),
          ...(editorSelection.strokeWidth === undefined
            ? {}
            : { strokeWidth: editorSelection.strokeWidth }),
          ...(editorSelection.tool === "pen" && editorSelection.strokeWidth !== undefined
            ? { penWidth: editorSelection.strokeWidth }
            : {}),
          ...(editorSelection.lineStyle === undefined
            ? {}
            : { lineStyle: editorSelection.lineStyle }),
          ...(editorSelection.fillColor === undefined
            ? {}
            : { fillColor: editorSelection.fillColor }),
          ...(editorSelection.fillStyle === undefined
            ? {}
            : { fillStyle: editorSelection.fillStyle }),
          ...(editorSelection.roughness === undefined
            ? {}
            : { roughness: editorSelection.roughness }),
          ...(editorSelection.roundness === undefined
            ? {}
            : { roundness: editorSelection.roundness }),
          ...(editorSelection.opacity === undefined ? {} : { opacity: editorSelection.opacity }),
          mixedProperties: editorSelection.mixedProperties ?? [],
          ...(editorSelection.arrowStyle === undefined
            ? {}
            : { arrowStyle: editorSelection.arrowStyle }),
          ...(editorSelection.startArrowhead === undefined
            ? {}
            : { startArrowhead: editorSelection.startArrowhead }),
          ...(editorSelection.endArrowhead === undefined
            ? {}
            : { endArrowhead: editorSelection.endArrowhead }),
          ...(editorSelection.textStyle === undefined
            ? {}
            : {
                textStyle: editorSelection.textStyle,
                outline: {
                  enabled: editorSelection.textStyle.strokeWidth > 0,
                  color: editorSelection.textStyle.strokeColor,
                  width:
                    editorSelection.textStyle.strokeWidth || annotationStyles.text.outline_width,
                },
              }),
          ...(editorSelection.numberStyle === undefined
            ? {}
            : { numberStyle: editorSelection.numberStyle }),
          ...(editorSelection.tool === "highlight"
            ? {
                highlightWidth: editorSelection.strokeWidth ?? highlightWidth,
                highlightOpacity: (editorSelection.opacity ?? 32) / 100,
              }
            : {}),
        }
      : toolSettings;
  const updateToolSettings = (
    initialChanges: Partial<ToolSettings>,
    styleTool: AnnotTool = tool,
    persist = true,
  ): void => {
    const editingTextStyle = styleTool === "text";
    const textOutline = editingTextStyle ? initialChanges.outline : undefined;
    const textColor = editingTextStyle ? initialChanges.strokeColor : undefined;
    const textChanges =
      initialChanges.textStyle || textOutline || textColor !== undefined
        ? {
            ...initialChanges.textStyle,
            ...(textColor === undefined ? {} : { color: textColor }),
            ...(textOutline === undefined
              ? {}
              : {
                  strokeColor: textOutline.color,
                  strokeWidth: textOutline.enabled ? textOutline.width : 0,
                }),
          }
        : undefined;
    let changes = initialChanges;
    if (initialChanges.outline && tool === "number") {
      changes = {
        ...changes,
        numberStyle: {
          ...numberStyle,
          outline: { ...initialChanges.outline },
        },
      };
    }
    const styleSource = styleTool;
    const visualTool = visualToolFor(styleSource);
    const usesSharedColor =
      experience.shared_color &&
      (isFrameAnnotationKind(styleSource) ||
        styleSource === "line" ||
        styleSource === "arrow" ||
        styleSource === "pen" ||
        styleSource === "text");
    if (changes.strokeColor !== undefined) {
      if (usesSharedColor) {
        updateSharedColor(changes.strokeColor);
        setTextStyle((current) => ({ ...current, color: changes.strokeColor! }));
      } else if (visualTool) {
        updateVisual(visualTool, { color: changes.strokeColor });
      }
    }
    if (changes.outline !== undefined) setOutlineStyle(changes.outline);
    if (changes.lineStyle !== undefined && visualTool)
      updateVisual(visualTool, { lineStyle: changes.lineStyle });
    if (changes.strokeWidth !== undefined) setStrokeWidth(changes.strokeWidth);
    if (changes.shapeKind !== undefined) {
      setShapeKind(changes.shapeKind);
      if (isFrameAnnotationKind(styleTool)) setTool(changes.shapeKind);
    }
    if (changes.arrowStyle !== undefined) setArrowStyle(changes.arrowStyle);
    if (changes.fillStyle !== undefined) setFillStyle(changes.fillStyle);
    if (changes.fillColor !== undefined) setFillColor(changes.fillColor);
    if (changes.roughness !== undefined) setRoughness(changes.roughness);
    if (changes.roundness !== undefined) setRoundness(changes.roundness);
    if (changes.opacity !== undefined) {
      setOpacity(changes.opacity);
      setTextStyle((current) => ({ ...current, opacity: changes.opacity! }));
    }
    if (changes.startArrowhead !== undefined) setStartArrowhead(changes.startArrowhead);
    if (changes.endArrowhead !== undefined) setEndArrowhead(changes.endArrowhead);
    if (changes.penWidth !== undefined) setPenWidth(changes.penWidth);
    if (changes.penPressure !== undefined) setPenPressure(changes.penPressure);
    if (changes.highlightWidth !== undefined) setHighlightWidth(changes.highlightWidth);
    if (changes.highlightOpacity !== undefined) setHighlightOpacity(changes.highlightOpacity);
    if (changes.mosaicBlock !== undefined) setMosaicBlock(changes.mosaicBlock);
    if (changes.mosaicEffect !== undefined) setMosaicEffect(changes.mosaicEffect);
    if (changes.blurRadius !== undefined) setBlurRadius(changes.blurRadius);
    if (changes.numberStyle !== undefined) {
      setNumberStyle(changes.numberStyle);
    }
    if (textChanges) {
      setTextStyle((current) => ({ ...current, ...textChanges }));
    }
    if (persist && changes.pickerFormat !== undefined) {
      void updateScreenshotConfig(
        { color_copy_format: changes.pickerFormat },
        "取色复制格式保存失败",
      );
    }
    const styleKey = isFrameAnnotationKind(styleSource)
      ? "shape"
      : styleSource === "line" ||
          styleSource === "arrow" ||
          styleSource === "pen" ||
          styleSource === "highlight" ||
          styleSource === "text" ||
          styleSource === "number" ||
          styleSource === "mosaic"
        ? styleSource
        : null;
    if (persist && styleKey) {
      const current = annotationStyles[styleKey];
      const next = {
        ...annotationStyles,
        [styleKey]: {
          ...current,
          ...(changes.strokeColor !== undefined ? { stroke_color: changes.strokeColor } : {}),
          ...(changes.strokeWidth !== undefined ? { stroke_width: changes.strokeWidth } : {}),
          ...(changes.penWidth !== undefined ? { stroke_width: changes.penWidth } : {}),
          ...(changes.penPressure !== undefined ? { pressure: changes.penPressure } : {}),
          ...(changes.highlightWidth !== undefined ? { stroke_width: changes.highlightWidth } : {}),
          ...(changes.lineStyle !== undefined ? { stroke_style: changes.lineStyle } : {}),
          ...(changes.fillStyle !== undefined ? { fill_style: changes.fillStyle } : {}),
          ...(changes.fillColor !== undefined ? { background_color: changes.fillColor } : {}),
          ...(changes.roughness !== undefined ? { roughness: changes.roughness } : {}),
          ...(changes.opacity !== undefined ? { opacity: changes.opacity / 100 } : {}),
          ...(changes.arrowStyle !== undefined
            ? { arrow_type: normalizeArrowStyle(changes.arrowStyle) }
            : {}),
          ...(changes.startArrowhead !== undefined
            ? { start_arrowhead: changes.startArrowhead }
            : {}),
          ...(changes.endArrowhead !== undefined ? { end_arrowhead: changes.endArrowhead } : {}),
          ...(changes.highlightOpacity !== undefined ? { opacity: changes.highlightOpacity } : {}),
          ...(changes.mosaicBlock !== undefined ? { block_size: changes.mosaicBlock } : {}),
          ...(changes.mosaicEffect !== undefined ? { mosaic_effect: changes.mosaicEffect } : {}),
          ...(changes.blurRadius !== undefined ? { blur_radius: changes.blurRadius } : {}),
          ...(changes.textStyle !== undefined
            ? {
                stroke_color: changes.textStyle.color,
                font_size: changes.textStyle.fontSize,
                font_family: changes.textStyle.font,
              }
            : {}),
          ...(changes.numberStyle !== undefined
            ? {
                stroke_color: changes.numberStyle.textColor,
                background_color: changes.numberStyle.backgroundColor,
                marker_size: changes.numberStyle.size,
              }
            : {}),
          ...(changes.outline !== undefined
            ? {
                outline_enabled: changes.outline.enabled,
                outline_color: changes.outline.color,
                outline_width: changes.outline.width,
              }
            : {}),
        },
      };
      if (changes.strokeColor !== undefined && usesSharedColor) {
        (["shape", "line", "arrow", "pen", "text"] as const).forEach((key) => {
          next[key] = { ...next[key], stroke_color: changes.strokeColor! };
        });
      }
      void updateAnnotationStyles(next, "标注样式保存失败；本次截图仍保留当前样式");
    }
  };

  useCaptureNavigation({
    enabled: (phase === "selecting" || phase === "editing") && !busy && !toolbarPopupOpen,
    generation: captureGenerationRef.current,
    screen: captureScreenRef.current,
    experience,
    scaleX: imageScaleRef.current.scaleX,
    scaleY: imageScaleRef.current.scaleY,
    enter: enterEditMode,
    loadImage: (image) => {
      dismissOcr();
      captureMode.current = "screenshot";
      ocrAutoCopy.current = null;
      setOcrPanelOpen(false);
      historyImageRef.current = true;
      setCapturedCursor(null);
      fullImageRef.current = image;
      enterEditMode(fullScreenCandidate(window.innerWidth, window.innerHeight));
    },
    onError: setError,
  });
  useEffect(() => {
    if (phase !== "editing" || !selection || !experience.region_limit || historyImageRef.current)
      return;
    const next = {
      x: Math.round(selection.x * imageScaleRef.current.scaleX),
      y: Math.round(selection.y * imageScaleRef.current.scaleY),
      width: Math.round(selection.width * imageScaleRef.current.scaleX),
      height: Math.round(selection.height * imageScaleRef.current.scaleY),
      physical: true,
      screen: captureScreenRef.current,
    };
    const key = JSON.stringify(next);
    if (lastRegionSaveRef.current === key) return;
    const timer = window.setTimeout(() => {
      lastRegionSaveRef.current = key;
      void updateScreenshotConfig(
        {
          experience: {
            regions: rememberRegion(experience.regions, next, experience.region_limit),
          },
        },
        "截图区域保存失败",
      );
    }, 250);
    return () => window.clearTimeout(timer);
  }, [phase, selection, experience, updateScreenshotConfig]);
  useEffect(() => {
    if (
      phase !== "editing" ||
      !experience.remember_tool ||
      !tool ||
      tool === "select" ||
      tool === experience.last_tool
    )
      return;
    const timer = window.setTimeout(() => {
      void updateScreenshotConfig({ experience: { last_tool: tool } }, "上次工具保存失败");
    }, 300);
    return () => window.clearTimeout(timer);
  }, [tool, phase, experience, updateScreenshotConfig]);
  useEffect(() => {
    if (autoCopyRef.current !== captureGenerationRef.current || !shotReady || !editorReady || busy)
      return;
    autoCopyRef.current = null;
    void commitCaptureAction("copy", window.api.copyImage, "复制截图失败");
  }, [shotReady, editorReady, busy, commitCaptureAction]);

  useCaptureControls({
    enabled: phase === "editing" && !busy && editorReady,
    generation: captureGenerationRef.current,
    blocked: toolbarPopupOpen || (excalidrawEditorRef.current?.isEditingText() ?? false),
    selected: editorSelection.count > 0,
    tool,
    selectedTool: editorSelection.tool,
    settings: displayedToolSettings,
    selection,
    ratio: aspectRatio ? aspectRatio.width / aspectRatio.height : null,
    getImage: () => fullImageRef.current,
    createBaseline: createRecropBaseline,
    recrop: recropSelection,
    update: updateToolSettings,
    apply: (patch, commit) => excalidrawEditorRef.current?.applyStyle(patch, commit),
    experience,
  });
  const guidesRef = useCaptureGuides(
    experience.guides && (phase === "selecting" || adjustingRegion),
  );
  const captureLoupe = useCaptureLoupe({
    enabled: phase === "selecting" && !dragging && !adjustingRegion && !busy && !toolbarPopupOpen,
    allowArrowNudge: true,
    generation: captureGenerationRef.current,
    image: fullImageRef.current,
    initialPoint: capturedCursor
      ? {
          x: (capturedCursor.sampleX ?? capturedCursor.x) / imageScaleRef.current.scaleX,
          y: (capturedCursor.sampleY ?? capturedCursor.y) / imageScaleRef.current.scaleY,
        }
      : undefined,
    format: pickerFormat,
    grid: experience.grid,
    magnification: experience.zoom,
    hints: experience.hints,
    copy: async (sample) => {
      const generation = captureGenerationRef.current;
      const copied = await window.api.copyText(formatPickerColor(sample, pickerFormat));
      if (!copied) throw new Error("剪贴板未接受颜色文本");
      if (generation !== captureGenerationRef.current) return;
      await mutatePalette(() => paletteApi.record(`#${sample.hex}`), "最近颜色保存失败");
    },
    changeFormat: (format) => {
      void updateScreenshotConfig({ color_copy_format: format }, "取色格式保存失败");
    },
    onError: setError,
  });

  const rulerVisible = Boolean(
    experience.ruler &&
    selectionSizePanel &&
    viewSelection &&
    viewSelection.width >= 40 &&
    viewSelection.height >= 40 &&
    (phase === "selecting" || phase === "editing"),
  );
  const noticeBounds =
    viewSelection && rulerVisible
      ? {
          x: viewSelection.x,
          y: Math.max(0, viewSelection.y - 22),
          width: viewSelection.width,
          height: viewSelection.height + Math.min(viewSelection.y, 22),
        }
      : viewSelection;

  return (
    <CaptureNoticeScope
      bounds={noticeBounds}
      moving={adjustingRegion}
      className="screenshot-overlay"
      data-region-drag={selectionDrag.cursor ? "true" : undefined}
      style={{ cursor: selectionDrag.cursor ?? undefined }}
      onContextMenuCapture={(event) => {
        event.preventDefault();
        event.stopPropagation();
        cancelArrowGesture();
      }}
      onPointerDownCapture={(event) => {
        if (event.button === 2) {
          event.preventDefault();
          event.stopPropagation();
          cancelArrowGesture();
        }
      }}
      onMouseDownCapture={(event) => {
        if (event.button === 2) {
          event.preventDefault();
          event.stopPropagation();
          cancelArrowGesture();
          return;
        }
        if (
          selectionDrag.suppressDoubleClick() ||
          event.detail < 2 ||
          event.button !== 0 ||
          phase !== "editing" ||
          busy ||
          (event.target instanceof Element &&
            event.target.closest(
              ".wx-toolbar,.tool-options,.special-tool-feedback,.capture-notice,[data-translation-panel],input,textarea,[contenteditable=true],[data-ocr-selection]",
            ))
        )
          return;
        if (performance.now() - enteredEditAt.current < 650) {
          event.preventDefault();
          event.stopPropagation();
          autoCopyRef.current = captureGenerationRef.current;
          if (editorReady && shotReady) {
            autoCopyRef.current = null;
            void commitCaptureAction("copy", window.api.copyImage, "复制截图失败");
          }
        }
      }}
    >
      {cursorCapture.preview}
      {experience.guides && (phase === "selecting" || adjustingRegion) && (
        <div
          ref={guidesRef}
          style={{ position: "fixed", inset: 0, pointerEvents: "none", zIndex: 25 }}
        >
          <div
            style={{
              position: "absolute",
              left: "var(--guide-x, 50%)",
              top: 0,
              bottom: 0,
              borderLeft: "1px dashed #45b8ff",
            }}
          />
          <div
            style={{
              position: "absolute",
              top: "var(--guide-y, 50%)",
              left: 0,
              right: 0,
              borderTop: "1px dashed #45b8ff",
            }}
          />
        </div>
      )}
      {captureLoupe}
      {phase === "selecting" && experience.hints && (
        <div
          style={{
            position: "fixed",
            left: 16,
            bottom: 16,
            color: "white",
            background: "rgba(0,0,0,.75)",
            padding: "8px 12px",
            borderRadius: 6,
            pointerEvents: "none",
            zIndex: 50,
          }}
        >
          单击选择 · 拖拽框选
        </div>
      )}
      <canvas
        ref={bgRef}
        className="screenshot-canvas"
        style={{ pointerEvents: phase === "selecting" ? "auto" : "none" }}
        onPointerDown={onBgPointerDown}
        onPointerMove={onBgPointerMove}
        onPointerUp={onBgPointerUp}
        onPointerCancel={onBgPointerCancel}
        onPointerLeave={() => {
          if (!draggingRef.current)
            setHoveredWindow(fullScreenCandidate(window.innerWidth, window.innerHeight));
        }}
      />

      {(phase === "editing" || phase === "committing") && selection && (
        <div
          ref={shotViewportRef}
          className="shot-viewport shot-viewport--excalidraw"
          data-region-move={
            !actionsLocked &&
            (selectionDrag.space || ((tool === "select" || !tool) && selectionDrag.moveHovered))
              ? "true"
              : undefined
          }
          onPointerMoveCapture={(event) => {
            if (event.target instanceof Element && event.target.closest("[data-ocr-selection]")) {
              selectionDrag.hoverMove(false);
              return;
            }
            if (event.buttons) return;
            selectionDrag.hoverMove(
              !actionsLocked &&
                (selectionDrag.spaceHeld() || tool === "select" || !tool) &&
                !excalidrawEditorRef.current?.hitTest(event.clientX, event.clientY),
            );
          }}
          onPointerLeave={() => selectionDrag.hoverMove(false)}
          onPointerDownCapture={(event) => {
            if (
              event.target instanceof Element &&
              event.target.closest(
                'input,textarea,[contenteditable="true"],button,.ant-popover,[data-ocr-selection]',
              )
            )
              return;
            if (selectedOcrText()) window.getSelection()?.removeAllRanges();
            if (
              selectionDrag.spaceHeld() ||
              ((tool === "select" || !tool) &&
                !excalidrawEditorRef.current?.hitTest(event.clientX, event.clientY))
            )
              selectionDrag.start("move", event);
          }}
          style={{
            left: viewSelection?.x ?? selection.x,
            top: viewSelection?.y ?? selection.y,
            width: viewSelection?.width ?? selection.width,
            height: viewSelection?.height ?? shotViewportHeight,
          }}
        >
          <canvas
            ref={shotRef}
            className={`shot-canvas${canAdjustRegion ? " shot-canvas--movable" : ""}${tool === "picker" ? " shot-canvas--picker" : ""}`}
            style={{
              width: selection.width,
              height: displayHeight,
            }}
          />
          <div
            style={{
              position: "absolute",
              inset: 0,
              width: selection.width,
              height: selection.height,
              transform: selectionDrag.preview
                ? `translate(${selection.x - selectionDrag.preview.x}px, ${selection.y - selectionDrag.preview.y}px)`
                : undefined,
              pointerEvents: adjustingRegion ? "none" : undefined,
            }}
          >
            <Suspense fallback={<div className="excalidraw-editor-loading">标注工具加载中…</div>}>
              {shotReady && shotBaseRef.current ? (
                <ScreenshotAnnotationEditor
                  ref={excalidrawEditorRef}
                  baseCanvas={shotBaseRef.current}
                  displayCanvas={adjustingRegion ? null : shotRef.current}
                  captureKey={`capture-${captureGenerationRef.current}`}
                  crop={editorCrop}
                  strokeColor={
                    tool === "highlight"
                      ? visuals.highlight.color
                      : tool === "text"
                        ? textStyle.color
                        : strokeColor
                  }
                  strokeWidth={
                    tool === "pen" || (tool === "select" && editorSelection.tool === "pen")
                      ? penWidth
                      : tool === "highlight"
                        ? highlightWidth
                        : strokeWidth
                  }
                  fillColor={fillColor}
                  fillStyle={fillStyle}
                  lineStyle={lineStyle}
                  roughness={roughness}
                  roundness={roundness}
                  opacity={tool === "highlight" ? Math.round(highlightOpacity * 100) : opacity}
                  arrowStyle={arrowStyle}
                  startArrowhead={startArrowhead}
                  endArrowhead={endArrowhead}
                  textStyle={textStyle}
                  numberStyle={numberStyle}
                  pickerFormat={pickerFormat}
                  pickerKeyboardBlocked={toolbarPopupOpen}
                  onHistoryChange={setEditorHistoryState}
                  onCopyColor={async (color, formatted) => {
                    const generation = captureGenerationRef.current;
                    const action = pendingAction.current;
                    const copied = await window.api.copyText(formatted);
                    if (!copied) throw new Error("剪贴板写入失败，请重试");
                    if (
                      generation !== captureGenerationRef.current ||
                      action !== pendingAction.current
                    )
                      return;
                    const saved = await mutatePalette(() => {
                      if (
                        generation !== captureGenerationRef.current ||
                        action !== pendingAction.current
                      )
                        throw new Error("截图已结束");
                      return paletteApi.record(color);
                    }, "最近颜色保存失败");
                    if (!saved) throw new Error("颜色已复制，但最近颜色保存失败，请重试");
                  }}
                  mosaicBlock={mosaicBlock}
                  mosaicEffect={mosaicEffect}
                  blurRadius={blurRadius}
                  interactionDisabled={actionsLocked}
                  tool={tool}
                  onReady={handleEditorReady}
                  onError={handleEditorError}
                  onDrawingError={setError}
                  onSelectionChange={handleEditorSelectionChange}
                  onToolChange={setTool}
                />
              ) : (
                <div className="excalidraw-editor-loading">正在准备截图底图…</div>
              )}
            </Suspense>
          </div>
          {canSelectOcr &&
            ocrPanel.result &&
            fullImageRef.current &&
            (() => {
              const crop = selectionToImageCrop(selection, fullImageRef.current);
              return (
                <OcrSelectionLayer
                  result={translation.appearance?.result ?? ocrPanel.result}
                  layouts={translation.appearance?.layouts}
                  pairs={translation.appearance?.pairs}
                  baseCanvas={shotBaseRef.current}
                  width={crop.outputWidth}
                  height={crop.outputHeight}
                  onHoverPairChange={(pair) => {
                    hoveredTranslationPairRef.current = pair;
                  }}
                />
              );
            })()}
        </div>
      )}

      {canAdjustRegion &&
        viewSelection &&
        RESIZE_HANDLES.filter(
          (handle) => !aspectRatio || !["n", "e", "s", "w"].includes(handle),
        ).map((handle) => {
          const left = handle.includes("w")
            ? viewSelection.x
            : handle.includes("e")
              ? viewSelection.x + viewSelection.width
              : viewSelection.x + viewSelection.width / 2;
          const top = handle.includes("n")
            ? viewSelection.y
            : handle.includes("s")
              ? viewSelection.y + viewSelection.height
              : viewSelection.y + viewSelection.height / 2;
          return (
            <div
              key={handle}
              className="selection-handle"
              style={{ left, top, cursor: HANDLE_CURSORS[handle] }}
              onPointerDown={(event) => selectionDrag.start(handle, event)}
            />
          );
        })}

      {experience.ruler &&
        selectionSizePanel &&
        viewSelection &&
        (phase === "selecting" || phase === "editing") && (
          <SelectionRuler
            x={viewSelection.x}
            y={viewSelection.y}
            width={viewSelection.width}
            height={viewSelection.height}
            unitWidth={selectionSizePanel.size.width}
            unitHeight={selectionSizePanel.size.height}
          />
        )}

      {selectionSizePanel && (phase === "selecting" || phase === "editing") && (
        <SelectionSizePanel
          size={selectionSizePanel.size}
          limits={selectionSizePanel.limits}
          position={
            rulerVisible && viewSelection && selectionSizePanel.position.top < viewSelection.y
              ? {
                  ...selectionSizePanel.position,
                  top: Math.max(8, selectionSizePanel.position.top - 22),
                }
              : selectionSizePanel.position
          }
          unit={captureSizeUnit}
          aspectPreset={aspectPreset}
          aspectRatio={aspectRatio}
          showInputs={phase === "editing"}
          editable={canAdjustRegion}
          savingUnit={screenshotConfigSaving}
          rulerEnabled={experience.ruler}
          onToggleRuler={() => {
            void updateScreenshotConfig(
              { experience: { ruler: !experience.ruler } },
              "标尺开关保存失败",
            );
          }}
          onUnitChange={(unit) => {
            void updateScreenshotConfig({ capture_size_unit: unit }, "截图尺寸单位保存失败");
          }}
          onAspectChange={changeAspectPreset}
          onCommit={applySelectionOutputSize}
        />
      )}

      {phase === "capturing" && <CaptureNotice progress>{t.hints.capturing}</CaptureNotice>}

      {phase === "selecting" && !selection && !error && (
        <CaptureNotice hint>{t.hints.dragToSelect}</CaptureNotice>
      )}

      {phase === "selecting" && !dragging && hoveredWindow && (
        <div
          className="window-candidate-highlight"
          style={{
            left: hoveredWindow.x,
            top: hoveredWindow.y,
            width: hoveredWindow.width,
            height: hoveredWindow.height,
          }}
        />
      )}

      {error && <CaptureNotice error>{error}</CaptureNotice>}

      {phase === "editing" &&
        !adjustingRegion &&
        !ocrPanelOpen &&
        !translation.feedback &&
        (ocrRunning || ocrPanel.error || ocrPanel.result) && (
          <CaptureNotice progress={ocrRunning} error={!!ocrPanel.error}>
            {ocrRunning
              ? "识别中…"
              : ocrPanel.error
                ? `识别失败：${ocrPanel.error}`
                : ocrCopyState === "copied"
                  ? "已复制"
                  : ocrPanel.result?.text.trim()
                    ? "选字后 Ctrl+C 复制"
                    : "未识别到文字"}
          </CaptureNotice>
        )}
      {phase === "editing" && translation.feedback && (
        <CaptureNotice progress={translation.running} error={translation.failed}>
          {translation.running && <Spin size="small" />}
          {translation.feedback}
        </CaptureNotice>
      )}
      {phase === "editing" &&
        selection &&
        shotReady &&
        editorStatus !== "loading" &&
        captureMode.current === "save_path" && (
          <SavePathPreset
            key={captureGenerationRef.current}
            generation={captureGenerationRef.current}
            exportPng={exportPng}
            isCurrent={(() => {
              const generation = captureGenerationRef.current;
              const action = pendingAction.current;
              return () =>
                generation === captureGenerationRef.current && action === pendingAction.current;
            })()}
            close={cancelOverlay}
          />
        )}
      {phase === "editing" && ocrPanelOpen && ocrRunning && (
        <CaptureNotice progress>
          <Spin size="small" />
          {t.ocr.recognizing}
        </CaptureNotice>
      )}
      {phase === "editing" && ocrPanelOpen && (ocrRunning || ocrPanel.result || ocrPanel.error) && (
        <div
          className="ocr-result-panel ocr-result-panel--text"
          onMouseDown={(event) => event.stopPropagation()}
        >
          <div className="ocr-result-panel__header">
            <strong>
              {captureMode.current === "ocr_markdown" && ocrCopyState === "copied"
                ? "识别完成，Markdown 已复制"
                : t.ocr.title}
            </strong>
            {ocrPanel.elapsedMs !== null && (
              <span className="ocr-result-panel__elapsed">
                {t.ocr.completedIn(ocrPanel.elapsedMs)}
              </span>
            )}
            <Button
              type="text"
              className="ocr-result-panel__close"
              aria-label={t.ocr.close}
              title={t.ocr.close}
              onClick={closeOcr}
            >
              ×
            </Button>
          </div>
          <section className="ocr-result-panel__body">
            {ocrPanel.pending ? (
              <p className="ocr-result-panel__state">
                <Spin size="small" aria-label={t.ocr.recognizing} />
              </p>
            ) : ocrPanel.error ? (
              <div className="ocr-result-panel__state ocr-result-panel__state--error">
                <p>{ocrPanel.error}</p>
                <Button onClick={runOcr}>{t.ocr.retry}</Button>
              </div>
            ) : ocrPanel.result?.text.trim() ? (
              <pre className="ocr-result-panel__text" tabIndex={0}>
                {ocrPanel.result.text}
              </pre>
            ) : (
              <p className="ocr-result-panel__state">{t.ocr.noTextFound}</p>
            )}
          </section>
          {ocrPanel.result?.text.trim() && !ocrPanel.error ? (
            <div className="ocr-result-panel__footer">
              {ocrCopyState === "failed" && (
                <span className="ocr-result-panel__copy-error">{t.ocr.copyFailed}</span>
              )}
              <Button
                className="ocr-result-panel__copy"
                onClick={() => {
                  const result = ocrPanel.result;
                  if (!result) return;
                  const generation = captureGenerationRef.current;
                  const current = () =>
                    generation === captureGenerationRef.current && result === ocrResultRef.current;
                  void copyRecognizedOutput(result, true, window.api.copyText)
                    .then(async (markdown) => {
                      if (!current()) return;
                      setOcrCopyState("copied");
                      try {
                        await invokeCommand("record_ocr_clipboard_entry", {
                          text: markdown,
                          sourceApp: "DockMapper Markdown",
                        });
                      } catch (error) {
                        if (current())
                          setError(`Markdown 已复制，剪贴板历史记录失败：${String(error)}`);
                      }
                    })
                    .catch((error) => {
                      if (current()) {
                        setOcrCopyState("failed");
                        setError(String(error));
                      }
                    });
                }}
              >
                复制 Markdown
              </Button>
              <Button
                type="primary"
                className="ocr-result-panel__copy"
                disabled={ocrCopyState === "copied"}
                onClick={() => void copyOcrResult()}
              >
                {ocrCopyState === "copied" ? t.ocr.copied : t.ocr.copy}
              </Button>
            </div>
          ) : null}
        </div>
      )}

      {phase === "editing" && selection && !adjustingRegion && qrResult !== null && (
        <QrResultOverlay
          bounds={{
            x: viewSelection?.x ?? selection.x,
            y: viewSelection?.y ?? selection.y,
            width: viewSelection?.width ?? selection.width,
            height: viewSelection?.height ?? shotViewportHeight,
          }}
          result={qrResult}
          pending={qrPending}
          error={qrError}
          onClose={() => {
            qrRequest.current.cancel();
            setQrResult(null);
            setQrPending(false);
            setQrError("");
          }}
          onRetry={decodeQr}
          copy={window.api.copyText}
        />
      )}

      {(phase === "editing" || phase === "committing") && selection && (
        <>
          <AnnotationToolbar
            ref={primaryToolbarRef}
            toolbarTools={toolbarTools}
            tool={tool}
            shapeKind={shapeKind}
            canUndo={editorReady && editorHistoryState.canUndo}
            canRedo={editorReady && editorHistoryState.canRedo}
            compact={compactToolbar}
            toolsDisabled={toolsLocked}
            onLongScreenshot={() => {
              const { scaleX, scaleY } = imageScaleRef.current;
              void invokeCommand("open_region_capture_bar", {
                generation: captureGenerationRef.current,
                mode: "long_screenshot",
                x: Math.round(selection.x * scaleX),
                y: Math.round(selection.y * scaleY),
                width: Math.max(16, Math.round(selection.width * scaleX)),
                height: Math.max(16, Math.round(selection.height * scaleY)),
              }).catch((err) => setError(`启动长截图失败：${String(err)}`));
            }}
            onGifRecord={() => {
              const { scaleX, scaleY } = imageScaleRef.current;
              void invokeCommand("open_region_capture_bar", {
                generation: captureGenerationRef.current,
                mode: "gif_record",
                x: Math.round(selection.x * scaleX),
                y: Math.round(selection.y * scaleY),
                width: Math.max(16, Math.round(selection.width * scaleX)),
                height: Math.max(16, Math.round(selection.height * scaleY)),
              }).catch((err) => setError(`启动 GIF 录屏失败：${String(err)}`));
            }}
            actionsDisabled={actionsLocked}
            busy={busy}
            confirmDisabled={actionsLocked}
            qrDisabled={!selection || !shotReady || qrPending || ocrRunning}
            qrActive={qrResult !== null}
            onTranslate={() => {
              const action = resolveToolbarModeAction(
                "translate",
                translation.visible || translation.running,
              );
              if (action.resetDrawingTool) {
                closeToolbarPopups();
                setTool("select");
                excalidrawEditorRef.current?.setTool("select");
              }
              if (action.dismissQr && qrResult !== null) {
                qrRequest.current.cancel();
                setQrResult(null);
                setQrPending(false);
                setQrError("");
              }
              translation.toggle();
            }}
            translationVisible={translation.visible}
            translationRunning={translation.running}

            onPopupOpenChange={reportPrimaryPopup}
            style={{
              left: toolbarLayout?.primary.left ?? 8,
              top: toolbarLayout?.primary.top ?? 8,
              visibility: primaryToolbarMeasured ? "visible" : "hidden",
            }}
            onToolChange={(clicked) => {
              closeToolbarPopups();
              const transition = resolveToolbarToolSelection(tool, clicked);
              const next = transition.nextTool;
              if (transition.dismissQr && qrResult !== null) {
                qrRequest.current.cancel();
                setQrResult(null);
                setQrPending(false);
                setQrError("");
              }
              if (transition.hideTranslation) translation.hide();
              setTool(next);
              excalidrawEditorRef.current?.setTool(next);
              if (isFrameAnnotationKind(next)) setShapeKind(next);
            }}
            onUndo={() => excalidrawEditorRef.current?.undo()}
            onRedo={() => excalidrawEditorRef.current?.redo()}
            onSave={() => {
              void commitCaptureAction("save", window.api.saveImage, "保存截图失败");
            }}
            draftSaving={draftSaving}
            draftSaved={draftSaved}
            onSaveDraft={() => {
              if (draftSaving || busy || !editorReady || !excalidrawEditorRef.current) return;
              const generation = captureGenerationRef.current;
              setDraftSaving(true);
              setDraftSaved(false);
              void (async () => {
                try {
                  const draft = excalidrawEditorRef.current!.exportDraft();
                  const [png, basePng] = await Promise.all([
                    exportPng(),
                    excalidrawEditorRef.current!.exportBasePng?.(),
                  ]);
                  if (generation !== captureGenerationRef.current) return;
                  await saveDraft(png, draft, basePng);
                  if (generation === captureGenerationRef.current) setDraftSaved(true);
                } catch (cause) {
                  if (generation === captureGenerationRef.current) {
                    setError(`草稿保存失败：${String(cause)}`);
                  }
                } finally {
                  if (generation === captureGenerationRef.current) setDraftSaving(false);
                }
              })();
            }}
            onPin={() => {
              void commitCaptureAction("pin", window.api.pinImage, "贴图失败");
            }}
            onQr={() => {
              if (!selection || !shotReady || ocrRunning) return;
              if (qrResult !== null) {
                qrRequest.current.cancel();
                setQrResult(null);
                setQrPending(false);
                setQrError("");
                return;
              }
              const action = resolveToolbarModeAction("qr", false);
              if (action.resetDrawingTool) {
                closeToolbarPopups();
                setTool("select");
                excalidrawEditorRef.current?.setTool("select");
              }
              if (action.hideTranslation) translation.hide();
              decodeQr();
            }}
            onCancel={cancelOverlay}
            onConfirm={() => {
              void commitCaptureAction("copy", window.api.copyImage, "复制截图失败");
            }}
          />
          {!optionsTool &&
            (translation.visible || translation.running) &&
            primaryToolbarMeasured && (
              <TranslationQuickBar
                target={translation.target}
                running={translation.running}
                canCopyAll={translation.visible && translation.hasTranslatedBlocks}
                onTargetChange={translation.switchTarget}
                onCopyAll={() => translation.copyAllTranslated(window.api.copyText)}
                anchorCenterX={
                  (toolbarLayout?.primary.left ?? 8) +
                  (primaryToolbarRef.current?.offsetWidth ?? 0) / 2
                }
                top={
                  (toolbarLayout?.primary.top ?? 8) + 48 < window.innerHeight - 44
                    ? (toolbarLayout?.primary.top ?? 8) + 48
                    : Math.max(8, (toolbarLayout?.primary.top ?? 8) - 42)
                }
              />
            )}
          {optionsTool && (
            <ToolOptionsBar
              key={optionsTool}
              ref={secondaryToolbarRef}
              tool={optionsTool}
              settings={displayedToolSettings}
              mosaicBlurSupported={mosaicBlurSupported}
              styleSaveFailed={styleSaveFailed}
              styleSaveAttempted={styleSaveAttempted}
              styleSaving={screenshotConfigSaving}
              onRetryStyleSave={() => {
                const failure = error;
                void updateAnnotationStyles(annotationStyles, "标注样式保存失败").then((saved) => {
                  if (
                    saved &&
                    failure?.startsWith("标注样式保存失败") &&
                    visibleErrorRef.current === failure
                  )
                    setError(null);
                });
              }}
              onChange={(changes) => {
                excalidrawEditorRef.current?.applyStyle(changes, true);
                updateToolSettings(changes, optionsTool);
              }}
              onPreviewChange={(changes) => {
                excalidrawEditorRef.current?.applyStyle(changes, false);
                updateToolSettings(changes, optionsTool, false);
              }}
              onPopupOpenChange={(open) => reportToolbarPopup("secondary", open)}
              palette={palette}
              paletteBusy={paletteBusy}
              paletteLoading={paletteLoading}
              paletteSessionKey={captureGenerationRef.current}
              paletteError={paletteError}
              onPaletteReload={loadPalette}
              onPaletteCopy={copyPaletteColor}
              onPaletteFavorite={setPaletteFavorite}
              selectedTools={editorSelection.tools}
              fontFavorites={fontFavorites}
              style={{
                left: toolbarLayout?.secondary?.left ?? 8,
                top: toolbarLayout?.secondary?.top ?? 8,
                visibility: secondaryToolbarMeasured ? "visible" : "hidden",
              }}
            />
          )}
        </>
      )}

      {(busy || (editorStatus === "loading" && phase === "editing")) && (
        <CaptureNotice progress>{busy ? t.hints.working : "加载中…"}</CaptureNotice>
      )}
    </CaptureNoticeScope>
  );
}

export default ScreenshotOverlay;
