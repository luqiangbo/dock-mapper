import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  Alert,
  Button,
  ConfigProvider,
  Divider,
  Empty,
  Modal,
  Popover,
  Space,
  Spin,
  Tooltip,
  theme as antdTheme,
} from "antd";
import { ArrowDown, ArrowUp, Check, Layers, Redo2, Trash2, Undo2, X } from "lucide-react";
import { invokeCommand } from "../api/ipc";
import { copyBinaryPayload } from "../screenshots/screenshot/utils/binaryPayload";
import { parseDraft, saveDraft, type ScreenshotDraft } from "./screenshotDraft";
import ScreenshotAnnotationEditor, {
  type AnnotationEditorHandle,
  type AnnotationSelectionState,
} from "../screenshots/screenshot/engine/ScreenshotAnnotationEditor";
import {
  isAnnotationStyleTool,
  isSameAnnotationSelection,
  type AnnotationElement,
} from "../screenshots/screenshot/engine/annotationModel";
import type { AnnotTool } from "../screenshots/screenshot/components/AnnotationToolbar";
import ToolOptionsBar from "../screenshots/screenshot/components/ToolOptionsBar";
import {
  DEFAULT_NUMBER_STYLE,
  DEFAULT_TEXT_STYLE,
  type ToolSettings,
} from "../screenshots/screenshot/components/annotationTypes";
import {
  EMPTY_EDITOR_HISTORY,
  type EditorHistoryState,
} from "../screenshots/screenshot/components/editorHistory";
import { screenshotToolIcons } from "../utils/screenshotToolIcons";
import { SCREENSHOT_TOOL_LABELS } from "../utils/screenshotTools";
import type { ColorPaletteConfig } from "../types";
import "./ScreenshotDraftEditor.scss";

const DRAFT_TOOLS: readonly (keyof typeof screenshotToolIcons & Exclude<AnnotTool, null | "picker">)[] = [
  "select",
  "rect",
  "ellipse",
  "diamond",
  "arrow",
  "pen",
  "highlight",
  "mosaic",
  "text",
  "number",
  "eraser",
];

const DEFAULT_DRAFT_SETTINGS: ToolSettings = {
  strokeColor: "#e03131",
  outline: { enabled: true, color: "#ffffff", width: 1 },
  strokeWidth: 4,
  shapeKind: "rect",
  lineStyle: "solid",
  fillStyle: "none",
  fillColor: "#e03131",
  roughness: 2,
  roundness: "round",
  opacity: 100,
  arrowStyle: "sharp",
  startArrowhead: "none",
  endArrowhead: "arrow",
  penWidth: 4,
  penPressure: true,
  highlightWidth: 24,
  highlightOpacity: 0.32,
  mosaicBlock: 12,
  mosaicEffect: "pixelate",
  blurRadius: 12,
  pickerFormat: "hex",
  textStyle: { ...DEFAULT_TEXT_STYLE, strokeColor: "#ffffff", strokeWidth: 1 },
  numberStyle: { ...DEFAULT_NUMBER_STYLE },
};

const EMPTY_PALETTE: ColorPaletteConfig = { recent: [], favorites: [] };

function layerLabel(el: AnnotationElement): string {
  switch (el.type) {
    case "rect":
      return "矩形";
    case "ellipse":
      return "椭圆";
    case "diamond":
      return "菱形";
    case "line":
      return "直线";
    case "arrow":
      return el.arrowStyle === "round" ? "曲线箭头" : el.arrowStyle === "elbow" ? "肘形箭头" : "箭头";
    case "pen":
      return "画笔";
    case "highlight":
      return "荧光笔";
    case "mosaic":
      return el.effect === "blur" ? "模糊" : "马赛克";
    case "number":
      return `序号 #${el.value}`;
    case "text": {
      const preview = el.text.replace(/\s+/g, " ").trim().slice(0, 12);
      return preview ? `文字 · ${preview}` : "文字";
    }
  }
}

export default function ScreenshotDraftEditor({
  id,
  close,
  saved,
}: {
  id: string;
  close: () => void;
  saved: () => void;
}) {
  const editorRef = useRef<AnnotationEditorHandle | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const bgCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const baseBytesRef = useRef<Uint8Array | null>(null);
  const [draft, setDraft] = useState<ScreenshotDraft | null>(null);
  const [baseCanvas, setBaseCanvas] = useState<HTMLCanvasElement | null>(null);
  const [stageSize, setStageSize] = useState<{ width: number; height: number }>({
    width: 960,
    height: 540,
  });
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [success, setSuccess] = useState(false);

  const [tool, setTool] = useState<AnnotTool>("select");
  const [settings, setSettings] = useState<ToolSettings>(DEFAULT_DRAFT_SETTINGS);
  const [history, setHistory] = useState<EditorHistoryState>(EMPTY_EDITOR_HISTORY);
  const [selection, setSelection] = useState<AnnotationSelectionState>({
    tool: null,
    tools: [],
    count: 0,
  });
  const [layerElements, setLayerElements] = useState<readonly AnnotationElement[]>([]);
  const [selectedLayerIds, setSelectedLayerIds] = useState<readonly string[]>([]);
  const [zoomOverride, setZoomOverride] = useState<number | null>(null);
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [spacePanning, setSpacePanning] = useState(false);
  const [draggingPan, setDraggingPan] = useState(false);
  const panDragRef = useRef<{ pointerId: number; lastX: number; lastY: number } | null>(null);

  // Observe available stage dimensions so canvas fits accurately with zero clipping or 0px collapse
  useEffect(() => {
    const el = stageRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const update = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setStageSize((prev) =>
          Math.abs(prev.width - rect.width) < 1 && Math.abs(prev.height - rect.height) < 1
            ? prev
            : { width: rect.width, height: rect.height },
        );
      }
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, [Boolean(draft && baseCanvas)]);

  // Load compact vector draft JSON and binary base.png in parallel, decoding PNG off the main thread
  useEffect(() => {
    let disposed = false;
    setError("");
    setDraft(null);
    setBaseCanvas(null);
    baseBytesRef.current = null;
    void Promise.all([
      invokeCommand("get_screenshot_draft", { id }),
      invokeCommand("get_screenshot_draft_base", { id }).catch(() => null),
    ])
      .then(async ([draftRaw, baseRaw]) => {
        const parsed = parseDraft(new Uint8Array(copyBinaryPayload(draftRaw)));
        let canvas: HTMLCanvasElement;

        if (baseRaw) {
          const baseBytes = new Uint8Array(copyBinaryPayload(baseRaw));
          baseBytesRef.current = baseBytes;
          const blob = new Blob([baseBytes], { type: "image/png" });
          if (typeof createImageBitmap === "function") {
            const bitmap = await createImageBitmap(blob);
            canvas = document.createElement("canvas");
            canvas.width = parsed.width || bitmap.width;
            canvas.height = parsed.height || bitmap.height;
            const ctx = canvas.getContext("2d", { willReadFrequently: true });
            if (!ctx) {
              bitmap.close();
              throw new Error("草稿画布不可用");
            }
            ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
            bitmap.close();
          } else {
            const url = URL.createObjectURL(blob);
            try {
              const img = await new Promise<HTMLImageElement>((resolve, reject) => {
                const el = new Image();
                el.onload = () => resolve(el);
                el.onerror = () => reject(new Error("草稿底图解码失败"));
                el.src = url;
              });
              canvas = document.createElement("canvas");
              canvas.width = parsed.width || img.naturalWidth;
              canvas.height = parsed.height || img.naturalHeight;
              const ctx = canvas.getContext("2d", { willReadFrequently: true });
              if (!ctx) throw new Error("草稿画布不可用");
              ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
            } finally {
              URL.revokeObjectURL(url);
            }
          }
        } else if (parsed.backgroundDataURL) {
          const img = await new Promise<HTMLImageElement>((resolve, reject) => {
            const el = new Image();
            el.onload = () => resolve(el);
            el.onerror = () => reject(new Error("草稿底图解码失败"));
            el.src = parsed.backgroundDataURL!;
          });
          canvas = document.createElement("canvas");
          canvas.width = parsed.width || img.naturalWidth;
          canvas.height = parsed.height || img.naturalHeight;
          const ctx = canvas.getContext("2d", { willReadFrequently: true });
          if (!ctx) throw new Error("草稿画布不可用");
          ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
        } else {
          throw new Error("草稿底图缺失，无法继续编辑");
        }

        if (!disposed) {
          setDraft(parsed);
          setBaseCanvas(canvas);
        }
      })
      .catch((cause) => {
        if (!disposed) setError(String(cause));
      });
    return () => {
      disposed = true;
    };
  }, [id, attempt]);

  // Mirror baseCanvas onto the visible background canvas
  useLayoutEffect(() => {
    const visible = bgCanvasRef.current;
    if (!visible || !baseCanvas) return;
    visible.width = baseCanvas.width;
    visible.height = baseCanvas.height;
    const ctx = visible.getContext("2d");
    if (ctx) {
      ctx.clearRect(0, 0, visible.width, visible.height);
      ctx.drawImage(baseCanvas, 0, 0);
    }
  }, [baseCanvas]);

  // Keyboard shortcuts (Ctrl+Z / Ctrl+Y / Ctrl+0 fit / Ctrl+1 100% / Space pan) inside the draft modal
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (editorRef.current?.isEditingText()) return;
      const target = event.target;
      if (
        target instanceof Element &&
        target.closest('input, textarea, [contenteditable="true"]')
      )
        return;
      if (event.code === "Space" && !event.ctrlKey && !event.metaKey && !event.altKey) {
        event.preventDefault();
        setSpacePanning(true);
        return;
      }
      const mod = event.ctrlKey || event.metaKey;
      const key = event.key.toLowerCase();
      if (mod && key === "z") {
        event.preventDefault();
        if (event.shiftKey) editorRef.current?.redo();
        else editorRef.current?.undo();
      } else if (mod && key === "y") {
        event.preventDefault();
        editorRef.current?.redo();
      } else if (mod && key === "0") {
        event.preventDefault();
        setZoomOverride(null);
        setPan({ x: 0, y: 0 });
      } else if (mod && key === "1") {
        event.preventDefault();
        setZoomOverride(1);
        setPan({ x: 0, y: 0 });
      }
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.code === "Space") setSpacePanning(false);
    };
    const onBlur = () => {
      setSpacePanning(false);
      setDraggingPan(false);
      panDragRef.current = null;
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  const handleSelectionChange = useCallback((next: AnnotationSelectionState) => {
    setSelection((prev) => (isSameAnnotationSelection(prev, next) ? prev : next));
  }, []);

  const handleElementsChange = useCallback(
    (nextEls: readonly AnnotationElement[], nextIds: readonly string[]) => {
      setLayerElements(nextEls);
      setSelectedLayerIds(nextIds);
    },
    [],
  );

  const handleCopyColor = useCallback(async () => {}, []);
  const handlePopupOpenChange = useCallback(() => {}, []);

  const displayedSettings = useMemo<ToolSettings>(() => {
    if (selection.count === 0) return settings;
    return {
      ...settings,
      mixedProperties: selection.mixedProperties,
      strokeColor: selection.strokeColor ?? settings.strokeColor,
      strokeWidth: selection.strokeWidth ?? settings.strokeWidth,
      lineStyle: selection.lineStyle ?? settings.lineStyle,
      fillColor: selection.fillColor ?? settings.fillColor,
      fillStyle: selection.fillStyle ?? settings.fillStyle,
      roughness: selection.roughness ?? settings.roughness,
      roundness: selection.roundness ?? settings.roundness,
      opacity: selection.opacity ?? settings.opacity,
      arrowStyle: selection.arrowStyle ?? settings.arrowStyle,
      startArrowhead: selection.startArrowhead ?? settings.startArrowhead,
      endArrowhead: selection.endArrowhead ?? settings.endArrowhead,
      textStyle: selection.textStyle ?? settings.textStyle,
      numberStyle: selection.numberStyle ?? settings.numberStyle,
    };
  }, [settings, selection]);

  const activeOptionsTool = useMemo(() => {
    const candidate = tool === "select" ? selection.tool : tool;
    if (candidate === "mosaic" || candidate === "number" || isAnnotationStyleTool(candidate)) {
      return candidate;
    }
    return null;
  }, [tool, selection.tool]);

  const applySettings = useCallback(
    (changes: Partial<ToolSettings>, commit: boolean) => {
      setSettings((prev) => ({
        ...prev,
        ...changes,
        ...(changes.textStyle ? { textStyle: { ...prev.textStyle, ...changes.textStyle } } : {}),
        ...(changes.numberStyle
          ? { numberStyle: { ...prev.numberStyle, ...changes.numberStyle } }
          : {}),
        ...(changes.outline ? { outline: { ...changes.outline } } : {}),
      }));
      if (changes.shapeKind && (tool === "rect" || tool === "ellipse" || tool === "diamond")) {
        setTool(changes.shapeKind);
        editorRef.current?.setTool(changes.shapeKind);
      }
      editorRef.current?.applyStyle(changes, commit);
    },
    [tool],
  );

  const save = async () => {
    const editor = editorRef.current;
    if (!editor || busy) return;
    setBusy(true);
    setError("");
    setSuccess(false);
    try {
      const nextDraft = editor.exportDraft();
      const [png, basePng] = await Promise.all([
        editor.exportPng(),
        baseBytesRef.current
          ? Promise.resolve(baseBytesRef.current)
          : editor.exportBasePng?.(),
      ]);
      await saveDraft(png, nextDraft, basePng);
      setSuccess(true);
      saved();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  };

  const crop = useMemo(
    () =>
      draft
        ? {
            sourceX: draft.originX,
            sourceY: draft.originY,
            sourceWidth: draft.width,
            sourceHeight: draft.height,
            outputWidth: draft.width,
            outputHeight: draft.height,
          }
        : null,
    [draft],
  );

  const fitScale = useMemo(() => {
    if (!draft) return 1;
    // Match .draft-editor-stage padding (12px top, 96px bottom, 16px left/right) without double-subtracting
    const availW = Math.max(240, stageSize.width - 32);
    const availH = Math.max(200, stageSize.height - 108);
    return Math.min(availW / draft.width, availH / draft.height, 1);
  }, [draft, stageSize.width, stageSize.height]);

  const activeScale = zoomOverride ?? fitScale;

  const fittedFrame = useMemo(() => {
    if (!draft) return { width: 640, height: 360 };
    return {
      width: Math.max(80, Math.round(draft.width * activeScale)),
      height: Math.max(60, Math.round(draft.height * activeScale)),
    };
  }, [draft, activeScale]);

  const stepZoom = useCallback(
    (factor: number) => {
      setZoomOverride((prev) => {
        const current = prev ?? fitScale;
        return Math.max(0.25, Math.min(4, Math.round(current * factor * 100) / 100));
      });
    },
    [fitScale],
  );

  // Reset zoom/pan when loading a new draft
  useEffect(() => {
    setZoomOverride(null);
    setPan({ x: 0, y: 0 });
  }, [id, attempt]);

  return (
    <Modal
      open
      title="继续编辑截图草稿"
      width="92vw"
      centered
      className="draft-editor-modal"
      onCancel={close}
      maskClosable={false}
      closable={!busy}
      keyboard={!busy}
      footer={null}
    >
      <ConfigProvider
        theme={{
          algorithm: [antdTheme.darkAlgorithm, antdTheme.compactAlgorithm],
        }}
      >
        <div className="draft-editor-shell">
          {(error || success) && (
            <div className="draft-editor-banners">
              {error && (
                <Alert
                  type="error"
                  showIcon
                  closable
                  onClose={() => setError("")}
                  title="草稿操作失败"
                  description={error}
                  action={
                    !draft ? (
                      <Button size="small" onClick={() => setAttempt((x) => x + 1)}>
                        重试
                      </Button>
                    ) : undefined
                  }
                />
              )}
              {success && (
                <Alert
                  type="success"
                  showIcon
                  closable
                  onClose={() => setSuccess(false)}
                  title="已保存新历史版本，可从历史复制或保存合成图片"
                />
              )}
            </div>
          )}

          {draft && baseCanvas ? (
            <>
              <div
                ref={stageRef}
                className="draft-editor-stage"
                style={{
                  cursor: draggingPan ? "grabbing" : spacePanning ? "grab" : undefined,
                }}
                onWheel={(event) => {
                  if (editorRef.current?.isEditingText()) return;
                  if (
                    event.target instanceof Element &&
                    event.target.closest(".draft-editor-dock, .draft-editor-zoom-pill")
                  )
                    return;
                  event.preventDefault();
                  const factor = event.deltaY < 0 ? 1.12 : 1 / 1.12;
                  stepZoom(factor);
                }}
                onPointerDownCapture={(event) => {
                  if (event.button === 1 || (spacePanning && event.button === 0)) {
                    event.preventDefault();
                    event.stopPropagation();
                    event.currentTarget.setPointerCapture(event.pointerId);
                    panDragRef.current = {
                      pointerId: event.pointerId,
                      lastX: event.clientX,
                      lastY: event.clientY,
                    };
                    setDraggingPan(true);
                  }
                }}
                onPointerMove={(event) => {
                  if (!panDragRef.current || panDragRef.current.pointerId !== event.pointerId)
                    return;
                  const dx = event.clientX - panDragRef.current.lastX;
                  const dy = event.clientY - panDragRef.current.lastY;
                  panDragRef.current.lastX = event.clientX;
                  panDragRef.current.lastY = event.clientY;
                  setPan((prev) => ({ x: prev.x + dx, y: prev.y + dy }));
                }}
                onPointerUp={(event) => {
                  if (!panDragRef.current || panDragRef.current.pointerId !== event.pointerId)
                    return;
                  panDragRef.current = null;
                  setDraggingPan(false);
                  if (event.currentTarget.hasPointerCapture(event.pointerId)) {
                    event.currentTarget.releasePointerCapture(event.pointerId);
                  }
                }}
                onPointerCancel={() => {
                  panDragRef.current = null;
                  setDraggingPan(false);
                }}
              >
                <div
                  className="draft-editor-canvas-frame"
                  style={{
                    width: fittedFrame.width,
                    height: fittedFrame.height,
                    transform: pan.x || pan.y ? `translate(${pan.x}px, ${pan.y}px)` : undefined,
                  }}
                >
                  <canvas
                    ref={bgCanvasRef}
                    style={{
                      display: "block",
                      width: "100%",
                      height: "100%",
                      pointerEvents: "none",
                    }}
                  />
                  <ScreenshotAnnotationEditor
                    ref={editorRef}
                    baseCanvas={baseCanvas}
                    captureKey={`draft-${id}-${attempt}`}
                    crop={crop}
                    initialElements={draft.elements}
                    strokeColor={settings.strokeColor}
                    strokeWidth={settings.strokeWidth}
                    fillColor={settings.fillColor}
                    fillStyle={settings.fillStyle}
                    lineStyle={settings.lineStyle}
                    roughness={settings.roughness}
                    roundness={settings.roundness}
                    opacity={
                      tool === "highlight"
                        ? Math.round(settings.highlightOpacity * 100)
                        : settings.opacity
                    }
                    arrowStyle={settings.arrowStyle}
                    startArrowhead={settings.startArrowhead}
                    endArrowhead={settings.endArrowhead}
                    penWidth={settings.penWidth}
                    penPressure={settings.penPressure}
                    highlightWidth={settings.highlightWidth}
                    highlightOpacity={Math.round(settings.highlightOpacity * 100)}
                    textStyle={settings.textStyle}
                    numberStyle={settings.numberStyle}
                    pickerFormat="hex"
                    onCopyColor={handleCopyColor}
                    onHistoryChange={setHistory}
                    mosaicBlock={settings.mosaicBlock}
                    mosaicEffect={settings.mosaicEffect}
                    blurRadius={settings.blurRadius}
                    interactionDisabled={busy}
                    tool={tool}
                    onSelectionChange={handleSelectionChange}
                    onElementsChange={handleElementsChange}
                    onError={setError}
                  />
                </div>
              </div>

              {/* Bottom-centered frosted glass dock matching ScreenshotOverlay */}
              <div className="draft-editor-dock">
                {activeOptionsTool && (
                  <ToolOptionsBar
                    tool={activeOptionsTool}
                    selectedTools={selection.tools}
                    settings={displayedSettings}
                    palette={EMPTY_PALETTE}
                    onChange={(changes) => applySettings(changes, true)}
                    onPreviewChange={(changes) => applySettings(changes, false)}
                    onPopupOpenChange={handlePopupOpenChange}
                  />
                )}

                <div className="draft-editor-toolbar">
                  {DRAFT_TOOLS.map((key) => {
                    const Icon = screenshotToolIcons[key];
                    const label = key === "eraser" ? "对象橡皮擦" : SCREENSHOT_TOOL_LABELS[key];
                    const active = tool === key;
                    return (
                      <Tooltip key={key} title={label}>
                        <Button
                          type="text"
                          className={`draft-tb-btn${active ? " draft-tb-btn--active" : ""}`}
                          icon={<Icon size={19} strokeWidth={1.8} />}
                          aria-label={label}
                          onClick={() => {
                            setTool(key);
                            editorRef.current?.setTool(key);
                          }}
                        />
                      </Tooltip>
                    );
                  })}
                  <Divider type="vertical" />
                  <Tooltip title="撤销 (Ctrl+Z)">
                    <Button
                      type="text"
                      className="draft-tb-btn"
                      disabled={!history.canUndo}
                      icon={<Undo2 size={19} strokeWidth={1.8} />}
                      aria-label="撤销"
                      onClick={() => editorRef.current?.undo()}
                    />
                  </Tooltip>
                  <Tooltip title="重做 (Ctrl+Y)">
                    <Button
                      type="text"
                      className="draft-tb-btn"
                      disabled={!history.canRedo}
                      icon={<Redo2 size={19} strokeWidth={1.8} />}
                      aria-label="重做"
                      onClick={() => editorRef.current?.redo()}
                    />
                  </Tooltip>
                  <Divider type="vertical" />
                  <Popover
                    trigger="click"
                    placement="top"
                    title={`标注图层 (${layerElements.length})`}
                    content={
                      <div style={{ width: 240, maxHeight: 280, overflowY: "auto" }}>
                        {layerElements.length === 0 ? (
                          <Empty
                            image={Empty.PRESENTED_IMAGE_SIMPLE}
                            description="暂无标注图层"
                            style={{ margin: "12px 0" }}
                          />
                        ) : (
                          <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                            {[...layerElements].reverse().map((el, revIdx, arr) => {
                              const isSelected = selectedLayerIds.includes(el.id);
                              const isTop = revIdx === 0;
                              const isBottom = revIdx === arr.length - 1;
                              return (
                                <div
                                  key={el.id}
                                  onClick={() => {
                                    setTool("select");
                                    editorRef.current?.selectElement?.(el.id);
                                  }}
                                  style={{
                                    display: "flex",
                                    alignItems: "center",
                                    justifyContent: "space-between",
                                    gap: 6,
                                    padding: "4px 6px",
                                    borderRadius: 6,
                                    cursor: "pointer",
                                    background: isSelected
                                      ? "rgba(59, 130, 246, 0.22)"
                                      : "transparent",
                                  }}
                                >
                                  <span
                                    style={{
                                      flex: 1,
                                      fontSize: 12,
                                      overflow: "hidden",
                                      textOverflow: "ellipsis",
                                      whiteSpace: "nowrap",
                                    }}
                                  >
                                    {layerLabel(el)}
                                  </span>
                                  <Space size={2} onClick={(event) => event.stopPropagation()}>
                                    <Button
                                      type="text"
                                      size="small"
                                      disabled={isTop}
                                      aria-label="上移一层"
                                      icon={<ArrowUp size={13} />}
                                      onClick={() =>
                                        editorRef.current?.reorderElement?.(el.id, "forward")
                                      }
                                    />
                                    <Button
                                      type="text"
                                      size="small"
                                      disabled={isBottom}
                                      aria-label="下移一层"
                                      icon={<ArrowDown size={13} />}
                                      onClick={() =>
                                        editorRef.current?.reorderElement?.(el.id, "backward")
                                      }
                                    />
                                    <Button
                                      type="text"
                                      size="small"
                                      danger
                                      aria-label="删除图层"
                                      icon={<Trash2 size={13} />}
                                      onClick={() => editorRef.current?.deleteElement?.(el.id)}
                                    />
                                  </Space>
                                </div>
                              );
                            })}
                          </div>
                        )}
                      </div>
                    }
                  >
                    <Tooltip title={`标注图层 (${layerElements.length})`}>
                      <Button
                        type="text"
                        className="draft-tb-btn"
                        icon={<Layers size={18} strokeWidth={1.8} />}
                        aria-label="标注图层"
                      />
                    </Tooltip>
                  </Popover>
                  <Divider type="vertical" />
                  <Tooltip title="关闭">
                    <Button
                      type="text"
                      danger
                      className="draft-tb-btn"
                      disabled={busy}
                      icon={<X size={19} strokeWidth={1.9} />}
                      aria-label="关闭"
                      onClick={close}
                    />
                  </Tooltip>
                  <Tooltip title="保存新历史版本">
                    <Button
                      type="text"
                      className="draft-tb-btn draft-tb-btn--confirm"
                      loading={busy}
                      disabled={!draft || !baseCanvas}
                      icon={<Check size={19} strokeWidth={2.1} />}
                      aria-label="保存新历史版本"
                      onClick={() => void save()}
                    />
                  </Tooltip>
                </div>
              </div>

              {/* Compact zoom controls pill (bottom-right) */}
              <div className="draft-editor-zoom-pill" aria-label="画布缩放控制">
                <Tooltip title="缩小">
                  <Button type="text" size="small" onClick={() => stepZoom(1 / 1.2)}>
                    −
                  </Button>
                </Tooltip>
                <span style={{ minWidth: 40, textAlign: "center" }}>
                  {Math.round(activeScale * 100)}%
                </span>
                <Tooltip title="放大">
                  <Button type="text" size="small" onClick={() => stepZoom(1.2)}>
                    +
                  </Button>
                </Tooltip>
                <Tooltip title="原始大小 100% (Ctrl+1)">
                  <Button
                    type="text"
                    size="small"
                    onClick={() => {
                      setZoomOverride(1);
                      setPan({ x: 0, y: 0 });
                    }}
                  >
                    1:1
                  </Button>
                </Tooltip>
                <Tooltip title="适应窗口 (Ctrl+0)">
                  <Button
                    type="text"
                    size="small"
                    onClick={() => {
                      setZoomOverride(null);
                      setPan({ x: 0, y: 0 });
                    }}
                  >
                    适应
                  </Button>
                </Tooltip>
              </div>
            </>
          ) : (
            !error && (
              <div className="draft-editor-stage">
                <Spin tip="读取草稿…">
                  <div style={{ width: 200, height: 140 }} />
                </Spin>
              </div>
            )
          )}
        </div>
      </ConfigProvider>
    </Modal>
  );
}
