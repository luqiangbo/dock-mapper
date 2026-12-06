import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Dropdown, type MenuProps } from "antd";
import type { AnnotTool } from "../components/AnnotationToolbar";
import type {
  Arrowhead,
  ArrowStyle,
  ElementRoundness,
  FillStyle,
  LineStyle,
  NumberStyle,
  Roughness,
  TextStyle,
} from "../components/annotationTypes";
import type { ColorCopyFormat } from "../components/pickerColor";
import type { EditorHistoryState } from "../components/editorHistory";
import type { MosaicEffect } from "../../../types";
import { MosaicRenderer } from "../components/mosaicRenderer";
import {
  createElementId,
  createSeed,
  nextNumberValue,
  serializeAnnotationDraft,
  type AnnotationCrop,
  type AnnotationEditorHandle,
  type AnnotationEditorStatus,
  type AnnotationElement,
  type AnnotationSelectionState,
  type AnnotationStyleChanges,
  type ArrowElement,
  type FrameElement,
  type FreehandElement,
  type LineElement,
  type MosaicElement,
  type NumberElement,
  type SceneBounds,
  type ScenePoint,
  type TextElement,
} from "./annotationModel";
import {
  clampTextOrigin,
  commonBounds,
  computeSmartGuides,
  cursorForHandle,
  elementBounds,
  elementCenter,
  eraserHitsElement,
  hitTestElement,
  hitTestHandles,
  hitTestLinearPoint,
  hitTestStraightArrowMidpoint,
  intersectsRect,
  resizeElement,
  snapLinearDelta,
  translateElement,
  type ResizeHandle,
  type SmartGuideLine,
} from "./annotationGeometry";
import {
  autoContrastOutlineColor,
  exportAnnotatedPng,
  measureTextBlock,
  renderAnnotationsToCanvas,
  renderSelectionOverlay,
  sampleCanvasLuminance,
} from "./annotationRenderer";
import {
  applyStyleChangesToElement,
  duplicateElements,
  EMPTY_ANNOTATION_HISTORY,
  historyStateOf,
  pushHistory,
  redoHistory,
  reorderElements,
  summarizeSelection,
  undoHistory,
  type AnnotationHistoryStack,
  type LayerOrderAction,
} from "./annotationHistory";
import InlineTextEditor from "./InlineTextEditor";
import NativePickerOverlay from "./NativePickerOverlay";

export type {
  AnnotationCrop,
  AnnotationEditorHandle,
  AnnotationEditorStatus,
  AnnotationSelectionState,
  AnnotationStyleChanges,
};

export interface ScreenshotAnnotationEditorProps {
  baseCanvas: HTMLCanvasElement | null;
  displayCanvas?: HTMLCanvasElement | null;
  captureKey: string;
  crop: AnnotationCrop | null;
  initialElements?: AnnotationElement[];
  strokeColor: string;
  strokeWidth: number;
  fillColor: string;
  fillStyle: FillStyle;
  lineStyle: LineStyle;
  roughness: Roughness;
  roundness: ElementRoundness;
  opacity: number;
  arrowStyle: ArrowStyle;
  startArrowhead: Arrowhead;
  endArrowhead: Arrowhead;
  penWidth?: number;
  penPressure?: boolean;
  highlightWidth?: number;
  highlightOpacity?: number;
  textStyle: TextStyle;
  numberStyle: NumberStyle;
  pickerFormat: ColorCopyFormat;
  pickerKeyboardBlocked?: boolean;
  onCopyColor: (color: string, formatted: string) => Promise<void>;
  onHistoryChange: (state: EditorHistoryState) => void;
  mosaicBlock: number;
  mosaicEffect: MosaicEffect;
  blurRadius: number;
  interactionDisabled: boolean;
  tool: AnnotTool | null;
  onReady?: () => void;
  onError?: (message: string) => void;
  onDrawingError?: (message: string) => void;
  onSelectionChange?: (selection: AnnotationSelectionState) => void;
  onElementsChange?: (elements: readonly AnnotationElement[], selectedIds: readonly string[]) => void;
  onToolChange?: (tool: AnnotTool) => void;
}

type ActiveGesture =
  | { kind: "none" }
  | {
      kind: "draw-shape";
      pointerId: number;
      start: ScenePoint;
      last: ScenePoint;
      element: FrameElement;
    }
  | {
      kind: "draw-line";
      pointerId: number;
      start: ScenePoint;
      last: ScenePoint;
      element: LineElement | ArrowElement;
    }
  | {
      kind: "draw-freehand";
      pointerId: number;
      element: FreehandElement;
    }
  | {
      kind: "draw-mosaic";
      pointerId: number;
      start: ScenePoint;
      current: ScenePoint;
    }
  | {
      kind: "move";
      pointerId: number;
      start: ScenePoint;
      originals: Map<string, AnnotationElement>;
      snapshotBefore: AnnotationElement[];
      moved: boolean;
      cloned: boolean;
    }
  | {
      kind: "resize";
      pointerId: number;
      handle: Exclude<ResizeHandle, "rotate">;
      start: ScenePoint;
      startBounds: SceneBounds;
      original: AnnotationElement;
      moved: boolean;
    }
  | {
      kind: "rotate";
      pointerId: number;
      center: ScenePoint;
      startAngle: number;
      original: AnnotationElement;
      moved: boolean;
    }
  | {
      kind: "edit-linear-point";
      pointerId: number;
      pointIndex: number;
      original: LineElement | ArrowElement;
      snapshotBefore: AnnotationElement[];
      moved: boolean;
    }
  | {
      kind: "marquee";
      pointerId: number;
      start: ScenePoint;
      current: ScenePoint;
    }
  | {
      kind: "erase";
      pointerId: number;
      trail: ScenePoint[];
      erasedIds: Set<string>;
      snapshotBefore: AnnotationElement[];
    };

interface EditingTextState {
  id: string | null;
  x: number;
  y: number;
  value: string;
  style: TextStyle;
}

const ScreenshotAnnotationEditor = forwardRef<
  AnnotationEditorHandle,
  ScreenshotAnnotationEditorProps
>(function ScreenshotAnnotationEditor(props, ref) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const staticCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const overlayCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const mosaicRendererRef = useRef<MosaicRenderer | null>(null);

  const [elements, setElements] = useState<AnnotationElement[]>(
    () => props.initialElements ?? [],
  );
  const elementsRef = useRef<AnnotationElement[]>(elements);
  elementsRef.current = elements;

  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const selectedIdsRef = useRef<string[]>(selectedIds);
  selectedIdsRef.current = selectedIds;

  const [editingText, setEditingText] = useState<EditingTextState | null>(null);
  const editingTextRef = useRef<EditingTextState | null>(null);
  editingTextRef.current = editingText;

  const [activeTool, setActiveTool] = useState<AnnotTool>(props.tool ?? "select");
  const activeToolRef = useRef<AnnotTool>(activeTool);
  activeToolRef.current = activeTool;

  const [hoverCursor, setHoverCursor] = useState<string | null>(null);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number } | null>(null);

  const historyRef = useRef<AnnotationHistoryStack>(EMPTY_ANNOTATION_HISTORY);
  const pendingStyleSnapshotRef = useRef<AnnotationElement[] | null>(null);
  const gestureRef = useRef<ActiveGesture>({ kind: "none" });
  const draftElementRef = useRef<AnnotationElement | null>(null);
  const draftMosaicRef = useRef<{
    rect: SceneBounds;
    canvas: HTMLCanvasElement;
    smooth: boolean;
  } | null>(null);
  const marqueeRef = useRef<SceneBounds | null>(null);
  const eraserTrailRef = useRef<ScenePoint[]>([]);
  const smartGuidesRef = useRef<SmartGuideLine[]>([]);
  const activeDragIdsRef = useRef<ReadonlySet<string> | null>(null);
  const overlayRafRef = useRef<number | null>(null);
  const spaceHeldRef = useRef(false);
  const altHeldRef = useRef(false);
  const [ready, setReady] = useState(false);

  const originX = props.crop?.sourceX ?? 0;
  const originY = props.crop?.sourceY ?? 0;

  useEffect(() => {
    if (props.tool !== undefined) {
      setActiveTool(props.tool ?? "select");
      setHoverCursor(null);
      setContextMenu(null);
    }
  }, [props.tool]);

  // Track Space (pan while drawing) and Alt (clone / center-draw) keys
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.code === "Space") {
        if (gestureRef.current.kind === "draw-shape" || gestureRef.current.kind === "draw-line") {
          event.preventDefault();
          event.stopImmediatePropagation();
        }
        spaceHeldRef.current = true;
      }
      if (event.key === "Alt") altHeldRef.current = true;
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.code === "Space") spaceHeldRef.current = false;
      if (event.key === "Alt") altHeldRef.current = false;
    };
    const onBlur = () => {
      spaceHeldRef.current = false;
      altHeldRef.current = false;
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  // Reset scene when captureKey changes
  useEffect(() => {
    const initial = props.initialElements ? [...props.initialElements] : [];
    elementsRef.current = initial;
    setElements(initial);
    selectedIdsRef.current = [];
    setSelectedIds([]);
    editingTextRef.current = null;
    setEditingText(null);
    setContextMenu(null);
    historyRef.current = EMPTY_ANNOTATION_HISTORY;
    pendingStyleSnapshotRef.current = null;
    gestureRef.current = { kind: "none" };
    draftElementRef.current = null;
    draftMosaicRef.current = null;
    marqueeRef.current = null;
    eraserTrailRef.current = [];
    smartGuidesRef.current = [];
    props.onHistoryChange(historyStateOf(EMPTY_ANNOTATION_HISTORY));
    props.onSelectionChange?.({ tool: null, tools: [], count: 0 });
    if (props.baseCanvas) {
      setReady(true);
      props.onReady?.();
    } else {
      setReady(false);
    }
  }, [props.captureKey, Boolean(props.baseCanvas)]);

  const getScale = useCallback(() => {
    const base = props.baseCanvas;
    const rect = containerRef.current?.getBoundingClientRect();
    if (!base || !rect || rect.width <= 0 || rect.height <= 0) {
      return { scaleX: 1, scaleY: 1, rect: null as DOMRect | null };
    }
    return {
      scaleX: rect.width / base.width,
      scaleY: rect.height / base.height,
      rect,
    };
  }, [props.baseCanvas]);

  const clientToScene = useCallback(
    (clientX: number, clientY: number): ScenePoint => {
      const base = props.baseCanvas;
      const rect = containerRef.current?.getBoundingClientRect();
      if (!base || !rect || rect.width <= 0 || rect.height <= 0) {
        return { x: originX, y: originY };
      }
      return {
        x: originX + ((clientX - rect.left) / rect.width) * base.width,
        y: originY + ((clientY - rect.top) / rect.height) * base.height,
      };
    },
    [props.baseCanvas, originX, originY],
  );

  const redrawOverlay = useCallback(() => {
    const canvas = overlayCanvasRef.current;
    if (!canvas) return;
    const { scaleX, scaleY } = getScale();
    const scale = Math.min(scaleX, scaleY);
    const idSet = new Set(selectedIdsRef.current);
    const activeIds = activeDragIdsRef.current;
    const selected = editingTextRef.current
      ? []
      : elementsRef.current.filter((el) => idSet.has(el.id));
    const activeElements = activeIds
      ? elementsRef.current.filter((el) => activeIds.has(el.id))
      : undefined;
    renderSelectionOverlay(canvas, {
      originX,
      originY,
      scale,
      selected,
      activeElements,
      draftElement: draftElementRef.current,
      draftMosaic: draftMosaicRef.current,
      marquee: marqueeRef.current,
      eraserTrail: eraserTrailRef.current,
      smartGuides: smartGuidesRef.current,
    });
  }, [getScale, originX, originY]);

  /** Coalesces high-frequency pointermove events (up to 1000Hz) to 1 paint per display frame. */
  const scheduleOverlayRedraw = useCallback(() => {
    if (overlayRafRef.current !== null) return;
    overlayRafRef.current = requestAnimationFrame(() => {
      overlayRafRef.current = null;
      redrawOverlay();
    });
  }, [redrawOverlay]);

  useEffect(
    () => () => {
      if (overlayRafRef.current !== null) {
        cancelAnimationFrame(overlayRafRef.current);
        overlayRafRef.current = null;
      }
    },
    [],
  );

  const redrawStatic = useCallback(() => {
    const canvas = staticCanvasRef.current;
    if (!canvas) return;
    renderAnnotationsToCanvas(
      canvas,
      elementsRef.current,
      originX,
      originY,
      editingTextRef.current?.id ?? null,
      () => redrawStatic(),
      activeDragIdsRef.current,
    );
  }, [originX, originY]);

  useLayoutEffect(() => {
    const base = props.baseCanvas;
    const staticCanvas = staticCanvasRef.current;
    const overlayCanvas = overlayCanvasRef.current;
    if (!base || !staticCanvas || !overlayCanvas) return;
    if (staticCanvas.width !== base.width || staticCanvas.height !== base.height) {
      staticCanvas.width = base.width;
      staticCanvas.height = base.height;
    }
    if (overlayCanvas.width !== base.width || overlayCanvas.height !== base.height) {
      overlayCanvas.width = base.width;
      overlayCanvas.height = base.height;
    }
    redrawStatic();
    redrawOverlay();
  }, [
    props.baseCanvas,
    elements,
    selectedIds,
    Boolean(editingText),
    editingText?.id,
    originX,
    originY,
    redrawStatic,
    redrawOverlay,
  ]);

  useEffect(() => {
    const idSet = new Set(selectedIds);
    const selected = elements.filter((el) => idSet.has(el.id));
    props.onSelectionChange?.(summarizeSelection(selected));
    props.onElementsChange?.(elements, selectedIds);
  }, [elements, selectedIds]);

  const commitElements = useCallback(
    (next: AnnotationElement[], recordHistory = true) => {
      if (recordHistory) {
        historyRef.current = pushHistory(historyRef.current, elementsRef.current);
        props.onHistoryChange(historyStateOf(historyRef.current));
      }
      elementsRef.current = next;
      setElements(next);
    },
    [props.onHistoryChange],
  );

  const performReorder = useCallback(
    (ids: readonly string[], action: LayerOrderAction) => {
      if (!ids.length) return;
      const next = reorderElements(elementsRef.current, ids, action);
      commitElements(next, true);
    },
    [commitElements],
  );

  const performDuplicate = useCallback(
    (ids: readonly string[]) => {
      if (!ids.length) return;
      const { elements: next, clonedIds } = duplicateElements(elementsRef.current, ids, 16);
      commitElements(next, true);
      selectedIdsRef.current = clonedIds;
      setSelectedIds(clonedIds);
    },
    [commitElements],
  );

  const performDelete = useCallback(
    (ids: readonly string[]) => {
      if (!ids.length) return;
      const idSet = new Set(ids);
      commitElements(
        elementsRef.current.filter((el) => !idSet.has(el.id)),
        true,
      );
      selectedIdsRef.current = selectedIdsRef.current.filter((id) => !idSet.has(id));
      setSelectedIds([...selectedIdsRef.current]);
    },
    [commitElements],
  );

  const cancelActiveGesture = useCallback(() => {
    const g = gestureRef.current;
    if (g.kind === "none") return false;
    gestureRef.current = { kind: "none" };
    activeDragIdsRef.current = null;
    draftElementRef.current = null;
    draftMosaicRef.current = null;
    marqueeRef.current = null;
    eraserTrailRef.current = [];
    smartGuidesRef.current = [];
    if (g.kind === "move" || g.kind === "edit-linear-point" || g.kind === "erase") {
      elementsRef.current = g.snapshotBefore;
      setElements(g.snapshotBefore);
    } else if (g.kind === "resize" || g.kind === "rotate") {
      const restored = elementsRef.current.map((el) => (el.id === g.original.id ? g.original : el));
      elementsRef.current = restored;
      setElements(restored);
    }
    redrawStatic();
    redrawOverlay();
    return true;
  }, [redrawOverlay, redrawStatic]);

  // Keyboard Delete/Backspace, Enter to re-edit text, Arrow nudge, Ctrl+D duplicate, [ / ] layer order
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (props.interactionDisabled || editingTextRef.current) return;
      const target = event.target;
      if (
        target instanceof Element &&
        target.closest('input, textarea, [contenteditable="true"]')
      )
        return;

      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "d") {
        if (selectedIdsRef.current.length) {
          event.preventDefault();
          event.stopPropagation();
          performDuplicate(selectedIdsRef.current);
        }
        return;
      }

      if (!event.ctrlKey && !event.metaKey && !event.altKey && selectedIdsRef.current.length) {
        if (event.key === "]") {
          event.preventDefault();
          event.stopPropagation();
          performReorder(selectedIdsRef.current, "front");
          return;
        }
        if (event.key === "[") {
          event.preventDefault();
          event.stopPropagation();
          performReorder(selectedIdsRef.current, "back");
          return;
        }
      }

      if (event.key === "Enter" && selectedIdsRef.current.length === 1) {
        const selected = elementsRef.current.find((el) => el.id === selectedIdsRef.current[0]);
        if (selected?.type === "text") {
          event.preventDefault();
          event.stopPropagation();
          setEditingText({
            id: selected.id,
            x: selected.x,
            y: selected.y,
            value: selected.text,
            style: { ...selected.textStyle },
          });
          return;
        }
      }
      if (
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        selectedIdsRef.current.length > 0 &&
        (event.key === "ArrowUp" ||
          event.key === "ArrowDown" ||
          event.key === "ArrowLeft" ||
          event.key === "ArrowRight")
      ) {
        event.preventDefault();
        event.stopPropagation();
        const step = event.shiftKey ? 10 : 1;
        const dx = event.key === "ArrowLeft" ? -step : event.key === "ArrowRight" ? step : 0;
        const dy = event.key === "ArrowUp" ? -step : event.key === "ArrowDown" ? step : 0;
        const idSet = new Set(selectedIdsRef.current);
        const next = elementsRef.current.map((el) =>
          idSet.has(el.id) ? translateElement(el, dx, dy) : el,
        );
        commitElements(next, true);
        return;
      }
      if (event.key !== "Delete" && event.key !== "Backspace") return;
      if (!selectedIdsRef.current.length) return;
      event.preventDefault();
      event.stopPropagation();
      performDelete(selectedIdsRef.current);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [props.interactionDisabled, commitElements, performDelete, performDuplicate, performReorder]);

  useImperativeHandle(
    ref,
    () => ({
      cancelArrow: () => {
        if (
          gestureRef.current.kind === "draw-line" &&
          gestureRef.current.element.type === "arrow"
        ) {
          return cancelActiveGesture();
        }
        return false;
      },
      clearSelection: () => {
        if (selectedIdsRef.current.length) {
          selectedIdsRef.current = [];
          setSelectedIds([]);
        }
        setContextMenu(null);
      },
      selectElement: (id: string) => {
        selectedIdsRef.current = [id];
        setSelectedIds([id]);
        setActiveTool("select");
      },
      reorderElement: (id: string, action: LayerOrderAction) => {
        performReorder([id], action);
      },
      deleteElement: (id: string) => {
        performDelete([id]);
      },
      hitTest: (clientX: number, clientY: number) => {
        const pt = clientToScene(clientX, clientY);
        const { scaleX, scaleY } = getScale();
        const inv = 1 / Math.max(Math.min(scaleX, scaleY), 0.25);
        const margin = 10 * inv;
        const idSet = new Set(selectedIdsRef.current);
        const selected = elementsRef.current.filter((el) => idSet.has(el.id));
        if (selected.length === 1) {
          const el = selected[0];
          const b = elementBounds(el);
          const pad = 4 * inv;
          const box = {
            x: b.x - pad,
            y: b.y - pad,
            width: b.width + pad * 2,
            height: b.height + pad * 2,
          };
          if (el.type === "line" || el.type === "arrow") {
            if (hitTestLinearPoint(el, pt, 12 * inv) !== null) return true;
            if (el.type === "arrow" && hitTestStraightArrowMidpoint(el, pt, 12 * inv)) return true;
          } else if (hitTestHandles(box, el.rotation, pt, 12 * inv, 22 * inv)) {
            return true;
          }
        }
        return elementsRef.current.some((el) => hitTestElement(el, pt, margin));
      },
      exportDraft: () => {
        const base = props.baseCanvas;
        if (!base || !ready) throw new Error("截图编辑器尚未准备完成");
        return serializeAnnotationDraft({
          version: 3,
          width: base.width,
          height: base.height,
          originX,
          originY,
          elements: elementsRef.current,
        });
      },
      exportBasePng: async () => {
        const base = props.baseCanvas;
        if (!base || !ready) throw new Error("截图编辑器尚未准备完成");
        const blob = await new Promise<Blob>((resolve, reject) =>
          base.toBlob(
            (value) => (value ? resolve(value) : reject(new Error("截图底图导出失败"))),
            "image/png",
          ),
        );
        return new Uint8Array(await blob.arrayBuffer());
      },
      exportPng: async (background?: HTMLCanvasElement) => {
        const base = background ?? props.baseCanvas;
        if (!base || !ready) throw new Error("截图编辑器尚未准备完成");
        return exportAnnotatedPng(base, elementsRef.current, originX, originY);
      },
      setTool: (nextTool: AnnotTool) => {
        setActiveTool(nextTool ?? "select");
        if (nextTool !== "select") {
          selectedIdsRef.current = [];
          setSelectedIds([]);
        }
      },
      applyStyle: (changes: AnnotationStyleChanges, commit = true) => {
        if (editingTextRef.current) {
          const outlinePatch = changes.outline
            ? {
                strokeColor: changes.outline.color,
                strokeWidth: changes.outline.enabled ? changes.outline.width : 0,
              }
            : undefined;
          setEditingText((current) =>
            current
              ? {
                  ...current,
                  style: {
                    ...current.style,
                    ...(changes.strokeColor !== undefined ? { color: changes.strokeColor } : {}),
                    ...(changes.opacity !== undefined ? { opacity: changes.opacity } : {}),
                    ...outlinePatch,
                    ...changes.textStyle,
                  },
                }
              : null,
          );
          return;
        }
        if (!selectedIdsRef.current.length) return;
        const idSet = new Set(selectedIdsRef.current);
        if (!pendingStyleSnapshotRef.current) {
          pendingStyleSnapshotRef.current = [...elementsRef.current];
        }
        const next = elementsRef.current.map((el) =>
          idSet.has(el.id) ? applyStyleChangesToElement(el, changes) : el,
        );
        elementsRef.current = next;
        setElements(next);
        if (commit) {
          const before = pendingStyleSnapshotRef.current;
          pendingStyleSnapshotRef.current = null;
          if (before) {
            historyRef.current = pushHistory(historyRef.current, before);
            props.onHistoryChange(historyStateOf(historyRef.current));
          }
        }
      },
      undo: () => {
        const result = undoHistory(historyRef.current, elementsRef.current);
        if (!result) return;
        historyRef.current = result.stack;
        elementsRef.current = result.elements;
        setElements(result.elements);
        selectedIdsRef.current = [];
        setSelectedIds([]);
        props.onHistoryChange(historyStateOf(historyRef.current));
      },
      redo: () => {
        const result = redoHistory(historyRef.current, elementsRef.current);
        if (!result) return;
        historyRef.current = result.stack;
        elementsRef.current = result.elements;
        setElements(result.elements);
        selectedIdsRef.current = [];
        setSelectedIds([]);
        props.onHistoryChange(historyStateOf(historyRef.current));
      },
      isEditingText: () => Boolean(editingTextRef.current),
      getStatus: () => (ready ? "ready" : "loading"),
    }),
    [
      props.baseCanvas,
      ready,
      originX,
      originY,
      clientToScene,
      getScale,
      cancelActiveGesture,
      performReorder,
      performDelete,
      props.onHistoryChange,
    ],
  );

  const commitInlineText = useCallback(
    (text: string, selectAfter = true) => {
      const current = editingTextRef.current;
      editingTextRef.current = null;
      setEditingText(null);
      if (!current) return;
      const trimmed = text.replace(/\s+$/, "");
      if (!trimmed) {
        if (current.id) {
          commitElements(
            elementsRef.current.filter((el) => el.id !== current.id),
            true,
          );
        }
        return;
      }
      const measured = measureTextBlock(trimmed, current.style);
      const base = props.baseCanvas;
      const clamped = base
        ? clampTextOrigin(current.x, current.y, measured.width, measured.height, {
            x: originX,
            y: originY,
            width: base.width,
            height: base.height,
          })
        : { x: current.x, y: current.y };
      if (current.id) {
        const next = elementsRef.current.map((el) =>
          el.id === current.id && el.type === "text"
            ? {
                ...el,
                x: clamped.x,
                y: clamped.y,
                text: trimmed,
                width: measured.width,
                height: measured.height,
                opacity: current.style.opacity,
                textStyle: { ...current.style },
              }
            : el,
        );
        commitElements(next, true);
        if (selectAfter) {
          selectedIdsRef.current = [current.id];
          setSelectedIds([current.id]);
        }
      } else {
        const created: TextElement = {
          id: createElementId(),
          type: "text",
          x: clamped.x,
          y: clamped.y,
          width: measured.width,
          height: measured.height,
          rotation: 0,
          opacity: current.style.opacity,
          seed: createSeed(),
          text: trimmed,
          textStyle: { ...current.style },
        };
        commitElements([...elementsRef.current, created], true);
        if (selectAfter) {
          selectedIdsRef.current = [created.id];
          setSelectedIds([created.id]);
        }
      }
    },
    [commitElements, originX, originY, props.baseCanvas],
  );

  const handlePointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (props.interactionDisabled || !props.baseCanvas) return;

    // Right-click mid-gesture cancels the active stroke immediately
    if (event.button === 2) {
      if (gestureRef.current.kind !== "none") {
        event.preventDefault();
        event.stopPropagation();
        cancelActiveGesture();
      }
      return;
    }

    if (event.button !== 0) return;
    setContextMenu(null);

    const tool = activeToolRef.current ?? "select";
    if (editingTextRef.current) {
      if (tool === "text") {
        commitInlineText(editingTextRef.current.value, false);
        selectedIdsRef.current = [];
        setSelectedIds([]);
      } else {
        commitInlineText(editingTextRef.current.value, true);
        return;
      }
    }
    if (tool === "picker") return;

    const pt = clientToScene(event.clientX, event.clientY);
    const { scaleX, scaleY } = getScale();
    const inv = 1 / Math.max(Math.min(scaleX, scaleY), 0.25);

    if (tool === "text") {
      event.preventDefault();
      event.stopPropagation();
      for (let i = elementsRef.current.length - 1; i >= 0; i--) {
        const el = elementsRef.current[i];
        if (el.type === "text" && hitTestElement(el, pt, 8 * inv)) {
          setEditingText({
            id: el.id,
            x: el.x,
            y: el.y,
            value: el.text,
            style: { ...el.textStyle },
          });
          return;
        }
      }
      const bgLum = sampleCanvasLuminance(props.baseCanvas, pt.x - originX, pt.y - originY);
      const nextStyle =
        bgLum !== null && props.textStyle.strokeWidth > 0
          ? {
              ...props.textStyle,
              strokeColor: autoContrastOutlineColor(bgLum, props.textStyle.color),
            }
          : { ...props.textStyle };
      setEditingText({
        id: null,
        x: pt.x,
        y: pt.y,
        value: "",
        style: nextStyle,
      });
      return;
    }

    if (tool === "number") {
      event.preventDefault();
      event.stopPropagation();
      const value = nextNumberValue(elementsRef.current, props.numberStyle.start ?? 1);
      const diameter = Math.max(18, props.numberStyle.size || 28);
      const created: NumberElement = {
        id: createElementId(),
        type: "number",
        x: pt.x - diameter / 2,
        y: pt.y - diameter / 2,
        diameter,
        rotation: 0,
        opacity: props.opacity,
        seed: createSeed(),
        value,
        numberStyle: { ...props.numberStyle },
      };
      commitElements([...elementsRef.current, created], true);
      setSelectedIds([created.id]);
      return;
    }

    event.currentTarget.setPointerCapture(event.pointerId);

    if (tool === "select") {
      const idSet = new Set(selectedIdsRef.current);
      const selected = elementsRef.current.filter((el) => idSet.has(el.id));

      if (selected.length === 1) {
        const el = selected[0];
        if (el.type === "line" || el.type === "arrow") {
          const pointIndex = hitTestLinearPoint(el, pt, 12 * inv);
          if (pointIndex !== null) {
            gestureRef.current = {
              kind: "edit-linear-point",
              pointerId: event.pointerId,
              pointIndex,
              original: el,
              snapshotBefore: [...elementsRef.current],
              moved: false,
            };
            return;
          }
          // Drag midpoint of a 2-point straight arrow to bend it into a curve
          if (el.type === "arrow" && hitTestStraightArrowMidpoint(el, pt, 12 * inv)) {
            const snapshotBefore = [...elementsRef.current];
            const curved: ArrowElement = {
              ...el,
              arrowStyle: "round",
              points: [el.points[0], { x: pt.x - el.x, y: pt.y - el.y }, el.points[1]],
            };
            const next = elementsRef.current.map((item) => (item.id === el.id ? curved : item));
            elementsRef.current = next;
            setElements(next);
            gestureRef.current = {
              kind: "edit-linear-point",
              pointerId: event.pointerId,
              pointIndex: 1,
              original: curved,
              snapshotBefore,
              moved: true,
            };
            return;
          }
        } else {
          const b = elementBounds(el);
          const pad = 4 * inv;
          const box = {
            x: b.x - pad,
            y: b.y - pad,
            width: b.width + pad * 2,
            height: b.height + pad * 2,
          };
          const handle = hitTestHandles(box, el.rotation, pt, 12 * inv, 22 * inv);
          if (handle === "rotate") {
            const center = elementCenter(el);
            gestureRef.current = {
              kind: "rotate",
              pointerId: event.pointerId,
              center,
              startAngle: Math.atan2(pt.y - center.y, pt.x - center.x),
              original: el,
              moved: false,
            };
            return;
          }
          if (handle) {
            gestureRef.current = {
              kind: "resize",
              pointerId: event.pointerId,
              handle,
              start: pt,
              startBounds: b,
              original: el,
              moved: false,
            };
            return;
          }
        }
      }

      let hit: AnnotationElement | null = null;
      for (let i = elementsRef.current.length - 1; i >= 0; i--) {
        if (hitTestElement(elementsRef.current[i], pt, 8 * inv)) {
          hit = elementsRef.current[i];
          break;
        }
      }

      if (hit) {
        let nextIds: string[];
        if (event.shiftKey) {
          nextIds = idSet.has(hit.id)
            ? selectedIdsRef.current.filter((id) => id !== hit!.id)
            : [...selectedIdsRef.current, hit.id];
        } else if (idSet.has(hit.id)) {
          nextIds = selectedIdsRef.current;
        } else {
          nextIds = [hit.id];
        }

        const snapshotBefore = [...elementsRef.current];
        let cloned = false;

        // Alt + Drag clones selected elements in place and moves the clones
        if (event.altKey) {
          const result = duplicateElements(elementsRef.current, nextIds, 0);
          elementsRef.current = result.elements;
          setElements(result.elements);
          nextIds = result.clonedIds;
          cloned = true;
        }

        selectedIdsRef.current = nextIds;
        setSelectedIds(nextIds);
        const originals = new Map<string, AnnotationElement>();
        for (const el of elementsRef.current) {
          if (nextIds.includes(el.id)) originals.set(el.id, el);
        }
        gestureRef.current = {
          kind: "move",
          pointerId: event.pointerId,
          start: pt,
          originals,
          snapshotBefore,
          moved: false,
          cloned,
        };
      } else {
        selectedIdsRef.current = [];
        setSelectedIds([]);
        gestureRef.current = {
          kind: "marquee",
          pointerId: event.pointerId,
          start: pt,
          current: pt,
        };
      }
      return;
    }

    if (tool === "rect" || tool === "ellipse" || tool === "diamond") {
      const el: FrameElement = {
        id: createElementId(),
        type: tool,
        x: pt.x,
        y: pt.y,
        width: 0,
        height: 0,
        rotation: 0,
        opacity: props.opacity,
        seed: createSeed(),
        strokeColor: props.strokeColor,
        strokeWidth: props.strokeWidth,
        lineStyle: props.lineStyle,
        fillStyle: props.fillStyle,
        fillColor: props.fillStyle === "none" ? "transparent" : props.fillColor,
        roughness: props.roughness,
        roundness: props.roundness,
      };
      draftElementRef.current = el;
      gestureRef.current = {
        kind: "draw-shape",
        pointerId: event.pointerId,
        start: pt,
        last: pt,
        element: el,
      };
      return;
    }

    if (tool === "line" || tool === "arrow") {
      const el: LineElement | ArrowElement =
        tool === "arrow"
          ? {
              id: createElementId(),
              type: "arrow",
              x: pt.x,
              y: pt.y,
              points: [
                { x: 0, y: 0 },
                { x: 0, y: 0 },
              ],
              rotation: 0,
              opacity: props.opacity,
              seed: createSeed(),
              strokeColor: props.strokeColor,
              strokeWidth: props.strokeWidth,
              lineStyle: props.lineStyle,
              roughness: props.roughness,
              arrowStyle: props.arrowStyle,
              startArrowhead: props.startArrowhead,
              endArrowhead: props.endArrowhead,
            }
          : {
              id: createElementId(),
              type: "line",
              x: pt.x,
              y: pt.y,
              points: [
                { x: 0, y: 0 },
                { x: 0, y: 0 },
              ],
              rotation: 0,
              opacity: props.opacity,
              seed: createSeed(),
              strokeColor: props.strokeColor,
              strokeWidth: props.strokeWidth,
              lineStyle: props.lineStyle,
              roughness: props.roughness,
            };
      draftElementRef.current = el;
      gestureRef.current = {
        kind: "draw-line",
        pointerId: event.pointerId,
        start: pt,
        last: pt,
        element: el,
      };
      return;
    }

    if (tool === "pen" || tool === "highlight") {
      const el: FreehandElement = {
        id: createElementId(),
        type: tool,
        x: pt.x,
        y: pt.y,
        points: [{ x: 0, y: 0, pressure: event.pressure || 0.5 }],
        rotation: 0,
        opacity: tool === "highlight" ? (props.highlightOpacity ?? props.opacity) : props.opacity,
        seed: createSeed(),
        strokeColor: props.strokeColor,
        strokeWidth:
          tool === "highlight"
            ? (props.highlightWidth ?? props.strokeWidth)
            : (props.penWidth ?? props.strokeWidth),
        pressure: tool === "pen" ? (props.penPressure ?? true) : false,
      };
      draftElementRef.current = el;
      gestureRef.current = { kind: "draw-freehand", pointerId: event.pointerId, element: el };
      return;
    }

    if (tool === "mosaic") {
      gestureRef.current = {
        kind: "draw-mosaic",
        pointerId: event.pointerId,
        start: pt,
        current: pt,
      };
      return;
    }

    if (tool === "eraser") {
      const snapshotBefore = [...elementsRef.current];
      eraserTrailRef.current = [pt];
      const erasedIds = new Set<string>();
      for (const el of elementsRef.current) {
        if (eraserHitsElement(el, pt, pt, 10 * inv)) erasedIds.add(el.id);
      }
      if (erasedIds.size) {
        const next = elementsRef.current.filter((el) => !erasedIds.has(el.id));
        elementsRef.current = next;
        setElements(next);
      }
      gestureRef.current = {
        kind: "erase",
        pointerId: event.pointerId,
        trail: [pt],
        erasedIds,
        snapshotBefore,
      };
      redrawOverlay();
    }
  };

  const updateHoverCursor = (clientX: number, clientY: number) => {
    if (props.interactionDisabled || editingTextRef.current) {
      setHoverCursor(null);
      return;
    }
    const tool = activeToolRef.current ?? "select";
    if (tool !== "select") {
      setHoverCursor(null);
      return;
    }
    const pt = clientToScene(clientX, clientY);
    const { scaleX, scaleY } = getScale();
    const inv = 1 / Math.max(Math.min(scaleX, scaleY), 0.25);
    const idSet = new Set(selectedIdsRef.current);
    const selected = elementsRef.current.filter((el) => idSet.has(el.id));
    if (selected.length === 1) {
      const el = selected[0];
      if (el.type === "line" || el.type === "arrow") {
        if (
          hitTestLinearPoint(el, pt, 12 * inv) !== null ||
          (el.type === "arrow" && hitTestStraightArrowMidpoint(el, pt, 12 * inv))
        ) {
          setHoverCursor("grab");
          return;
        }
      } else {
        const b = elementBounds(el);
        const pad = 4 * inv;
        const box = {
          x: b.x - pad,
          y: b.y - pad,
          width: b.width + pad * 2,
          height: b.height + pad * 2,
        };
        const handle = hitTestHandles(box, el.rotation, pt, 12 * inv, 22 * inv);
        if (handle) {
          setHoverCursor(cursorForHandle(handle, el.rotation));
          return;
        }
      }
    }
    for (let i = elementsRef.current.length - 1; i >= 0; i--) {
      if (hitTestElement(elementsRef.current[i], pt, 8 * inv)) {
        setHoverCursor(altHeldRef.current ? "copy" : "move");
        return;
      }
    }
    setHoverCursor(null);
  };

  const handlePointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const g = gestureRef.current;
    if (g.kind === "none") {
      updateHoverCursor(event.clientX, event.clientY);
      return;
    }
    if (g.pointerId !== event.pointerId) return;
    const pt = clientToScene(event.clientX, event.clientY);

    if (g.kind === "draw-shape") {
      // Space pans the shape while keeping its current size
      if (spaceHeldRef.current) {
        const panX = pt.x - g.last.x;
        const panY = pt.y - g.last.y;
        g.start = { x: g.start.x + panX, y: g.start.y + panY };
        g.last = pt;
        const next: FrameElement = {
          ...g.element,
          x: g.element.x + panX,
          y: g.element.y + panY,
        };
        g.element = next;
        draftElementRef.current = next;
        redrawOverlay();
        return;
      }
      g.last = pt;
      let dx = pt.x - g.start.x;
      let dy = pt.y - g.start.y;
      if (event.shiftKey) {
        const side = Math.max(Math.abs(dx), Math.abs(dy));
        dx = Math.sign(dx || 1) * side;
        dy = Math.sign(dy || 1) * side;
      }
      // Alt draws symmetrically from center
      const next: FrameElement = event.altKey
        ? {
            ...g.element,
            x: g.start.x - Math.abs(dx),
            y: g.start.y - Math.abs(dy),
            width: Math.abs(dx) * 2,
            height: Math.abs(dy) * 2,
          }
        : {
            ...g.element,
            x: dx < 0 ? g.start.x + dx : g.start.x,
            y: dy < 0 ? g.start.y + dy : g.start.y,
            width: Math.abs(dx),
            height: Math.abs(dy),
          };
      g.element = next;
      draftElementRef.current = next;
      redrawOverlay();
      return;
    }

    if (g.kind === "draw-line") {
      // Space pans the whole line/arrow while drawing
      if (spaceHeldRef.current) {
        const panX = pt.x - g.last.x;
        const panY = pt.y - g.last.y;
        g.start = { x: g.start.x + panX, y: g.start.y + panY };
        g.last = pt;
        const next = { ...g.element, x: g.element.x + panX, y: g.element.y + panY };
        g.element = next;
        draftElementRef.current = next;
        redrawOverlay();
        return;
      }
      g.last = pt;
      const snapped = snapLinearDelta(pt.x - g.start.x, pt.y - g.start.y, event.shiftKey, 3);
      const dx = snapped.x;
      const dy = snapped.y;
      const points =
        g.element.type === "arrow" && g.element.arrowStyle === "round"
          ? [
              { x: 0, y: 0 },
              { x: dx / 2 - dy * 0.14, y: dy / 2 + dx * 0.14 },
              { x: dx, y: dy },
            ]
          : [
              { x: 0, y: 0 },
              { x: dx, y: dy },
            ];
      const next = { ...g.element, x: g.start.x, y: g.start.y, points };
      g.element = next;
      draftElementRef.current = next;
      redrawOverlay();
      return;
    }

    if (g.kind === "draw-freehand") {
      // Shift draws a crisp straight line for pen & highlighter
      if (event.shiftKey) {
        const end = snapLinearDelta(pt.x - g.element.x, pt.y - g.element.y, false, 4);
        const next: FreehandElement = {
          ...g.element,
          points: [
            g.element.points[0],
            { x: end.x, y: end.y, pressure: event.pressure || 0.5 },
          ],
        };
        g.element = next;
        draftElementRef.current = next;
        redrawOverlay();
        return;
      }
      const next: FreehandElement = {
        ...g.element,
        points: [
          ...g.element.points,
          { x: pt.x - g.element.x, y: pt.y - g.element.y, pressure: event.pressure || 0.5 },
        ],
      };
      g.element = next;
      draftElementRef.current = next;
      redrawOverlay();
      return;
    }

    if (g.kind === "draw-mosaic") {
      g.current = pt;
      const rect: SceneBounds = {
        x: Math.min(g.start.x, pt.x),
        y: Math.min(g.start.y, pt.y),
        width: Math.abs(pt.x - g.start.x),
        height: Math.abs(pt.y - g.start.y),
      };
      marqueeRef.current = rect;
      // Live mosaic/blur preview
      const base = props.baseCanvas;
      if (base) {
        const x1 = Math.max(0, Math.min(base.width, Math.round(rect.x - originX)));
        const y1 = Math.max(0, Math.min(base.height, Math.round(rect.y - originY)));
        const x2 = Math.max(0, Math.min(base.width, Math.round(rect.x + rect.width - originX)));
        const y2 = Math.max(0, Math.min(base.height, Math.round(rect.y + rect.height - originY)));
        if (x2 - x1 >= 4 && y2 - y1 >= 4) {
          try {
            if (!mosaicRendererRef.current) mosaicRendererRef.current = new MosaicRenderer();
            const strength =
              props.mosaicEffect === "blur" ? props.blurRadius : props.mosaicBlock;
            const patch = mosaicRendererRef.current.render(
              base,
              { x: x1, y: y1, width: x2 - x1, height: y2 - y1 },
              props.mosaicEffect,
              strength,
              1,
            );
            draftMosaicRef.current = {
              rect: { x: x1 + originX, y: y1 + originY, width: x2 - x1, height: y2 - y1 },
              canvas: patch,
              smooth: props.mosaicEffect === "blur",
            };
          } catch {
            draftMosaicRef.current = null;
          }
        } else {
          draftMosaicRef.current = null;
        }
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "move") {
      let dx = pt.x - g.start.x;
      let dy = pt.y - g.start.y;
      if (Math.hypot(dx, dy) > 1) g.moved = true;

      // Smart guides alignment against unselected sibling elements (disable when Alt held)
      if (!event.altKey) {
        const movingEls = [...g.originals.values()].map((el) => translateElement(el, dx, dy));
        const movingBox = commonBounds(movingEls);
        const others = elementsRef.current.filter((el) => !g.originals.has(el.id));
        if (movingBox && others.length) {
          const { scaleX, scaleY } = getScale();
          const threshold = 5 / Math.max(Math.min(scaleX, scaleY), 0.25);
          const snap = computeSmartGuides(movingBox, others, threshold);
          dx += snap.dx;
          dy += snap.dy;
          smartGuidesRef.current = snap.guides;
        } else {
          smartGuidesRef.current = [];
        }
      } else {
        smartGuidesRef.current = [];
      }

      const next = elementsRef.current.map((el) => {
        const orig = g.originals.get(el.id);
        return orig ? translateElement(orig, dx, dy) : el;
      });
      elementsRef.current = next;
      if (!activeDragIdsRef.current) {
        activeDragIdsRef.current = new Set(g.originals.keys());
        redrawStatic();
      }
      scheduleOverlayRedraw();
      return;
    }

    if (g.kind === "resize") {
      const dx = pt.x - g.start.x;
      const dy = pt.y - g.start.y;
      if (Math.hypot(dx, dy) > 1) g.moved = true;
      const resized = resizeElement(
        g.original,
        g.handle,
        g.startBounds,
        dx,
        dy,
        event.shiftKey || g.original.type === "number" || g.original.type === "text",
      );
      const next = elementsRef.current.map((el) => (el.id === g.original.id ? resized : el));
      elementsRef.current = next;
      if (!activeDragIdsRef.current) {
        activeDragIdsRef.current = new Set([g.original.id]);
        redrawStatic();
      }
      scheduleOverlayRedraw();
      return;
    }

    if (g.kind === "rotate") {
      g.moved = true;
      const angle = Math.atan2(pt.y - g.center.y, pt.x - g.center.x);
      let nextRotation = g.original.rotation + (angle - g.startAngle);
      if (event.shiftKey) {
        nextRotation = Math.round(nextRotation / (Math.PI / 12)) * (Math.PI / 12);
      }
      const next = elementsRef.current.map((el) =>
        el.id === g.original.id ? { ...el, rotation: nextRotation } : el,
      );
      elementsRef.current = next;
      if (!activeDragIdsRef.current) {
        activeDragIdsRef.current = new Set([g.original.id]);
        redrawStatic();
      }
      scheduleOverlayRedraw();
      return;
    }

    if (g.kind === "edit-linear-point") {
      g.moved = true;
      let targetX = pt.x - g.original.x;
      let targetY = pt.y - g.original.y;
      // Magnetic 0°/90° snap when dragging endpoints of 2-point lines/arrows
      if (g.original.points.length === 2) {
        const anchor = g.original.points[g.pointIndex === 0 ? 1 : 0];
        const snapped = snapLinearDelta(targetX - anchor.x, targetY - anchor.y, event.shiftKey, 3);
        targetX = anchor.x + snapped.x;
        targetY = anchor.y + snapped.y;
      }
      const updatedPoints = g.original.points.map((p, idx) =>
        idx === g.pointIndex ? { x: targetX, y: targetY } : p,
      );
      const next = elementsRef.current.map((el) =>
        el.id === g.original.id ? { ...g.original, points: updatedPoints } : el,
      );
      elementsRef.current = next;
      if (!activeDragIdsRef.current) {
        activeDragIdsRef.current = new Set([g.original.id]);
        redrawStatic();
      }
      scheduleOverlayRedraw();
      return;
    }

    if (g.kind === "marquee") {
      g.current = pt;
      marqueeRef.current = {
        x: Math.min(g.start.x, pt.x),
        y: Math.min(g.start.y, pt.y),
        width: Math.abs(pt.x - g.start.x),
        height: Math.abs(pt.y - g.start.y),
      };
      redrawOverlay();
      return;
    }

    if (g.kind === "erase") {
      const { scaleX, scaleY } = getScale();
      const inv = 1 / Math.max(Math.min(scaleX, scaleY), 0.25);
      const prev = g.trail[g.trail.length - 1];
      g.trail.push(pt);
      eraserTrailRef.current = g.trail;
      let changed = false;
      for (const el of elementsRef.current) {
        if (eraserHitsElement(el, prev, pt, 10 * inv)) {
          g.erasedIds.add(el.id);
          changed = true;
        }
      }
      if (changed) {
        const next = elementsRef.current.filter((el) => !g.erasedIds.has(el.id));
        elementsRef.current = next;
        setElements(next);
      }
      redrawOverlay();
    }
  };

  const finishGesture = (event: React.PointerEvent<HTMLDivElement>) => {
    const g = gestureRef.current;
    if (g.kind === "none" || g.pointerId !== event.pointerId) return;
    gestureRef.current = { kind: "none" };
    const hadActiveSplit = activeDragIdsRef.current !== null;
    activeDragIdsRef.current = null;
    smartGuidesRef.current = [];
    if (hadActiveSplit) redrawStatic();
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }

    if (g.kind === "draw-shape") {
      draftElementRef.current = null;
      if (g.element.width >= 4 || g.element.height >= 4) {
        commitElements([...elementsRef.current, g.element], true);
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "draw-line") {
      draftElementRef.current = null;
      const last = g.element.points[g.element.points.length - 1];
      const len = Math.hypot(last.x, last.y);
      if (len >= 6) {
        commitElements([...elementsRef.current, g.element], true);
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "draw-freehand") {
      draftElementRef.current = null;
      if (g.element.points.length >= 2) {
        commitElements([...elementsRef.current, g.element], true);
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "draw-mosaic") {
      marqueeRef.current = null;
      draftMosaicRef.current = null;
      const base = props.baseCanvas;
      if (base) {
        const x1 = Math.max(
          0,
          Math.min(base.width, Math.round(Math.min(g.start.x, g.current.x) - originX)),
        );
        const y1 = Math.max(
          0,
          Math.min(base.height, Math.round(Math.min(g.start.y, g.current.y) - originY)),
        );
        const x2 = Math.max(
          0,
          Math.min(base.width, Math.round(Math.max(g.start.x, g.current.x) - originX)),
        );
        const y2 = Math.max(
          0,
          Math.min(base.height, Math.round(Math.max(g.start.y, g.current.y) - originY)),
        );
        const rect =
          x2 - x1 >= 2 && y2 - y1 >= 2
            ? { x: x1, y: y1, width: x2 - x1, height: y2 - y1 }
            : null;
        if (rect) {
          try {
            if (!mosaicRendererRef.current) mosaicRendererRef.current = new MosaicRenderer();
            const strength =
              props.mosaicEffect === "blur" ? props.blurRadius : props.mosaicBlock;
            const patch = mosaicRendererRef.current.render(
              base,
              rect,
              props.mosaicEffect,
              strength,
              1,
            );
            const created: MosaicElement = {
              id: createElementId(),
              type: "mosaic",
              x: rect.x + originX,
              y: rect.y + originY,
              width: rect.width,
              height: rect.height,
              rotation: 0,
              opacity: 100,
              seed: createSeed(),
              effect: props.mosaicEffect,
              blockSize: props.mosaicBlock,
              blurRadius: props.blurRadius,
              dataURL: patch.toDataURL("image/png"),
            };
            commitElements([...elementsRef.current, created], true);
          } catch (cause) {
            (props.onDrawingError ?? props.onError)?.(
              `马赛克绘制失败：${cause instanceof Error ? cause.message : String(cause)}`,
            );
          }
        }
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "move") {
      if (g.moved || g.cloned) {
        historyRef.current = pushHistory(historyRef.current, g.snapshotBefore);
        props.onHistoryChange(historyStateOf(historyRef.current));
        setElements([...elementsRef.current]);
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "edit-linear-point") {
      if (g.moved) {
        historyRef.current = pushHistory(historyRef.current, g.snapshotBefore);
        props.onHistoryChange(historyStateOf(historyRef.current));
        setElements([...elementsRef.current]);
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "resize" || g.kind === "rotate") {
      if (g.moved) {
        const before = elementsRef.current.map((el) =>
          el.id === g.original.id ? g.original : el,
        );
        historyRef.current = pushHistory(historyRef.current, before);
        props.onHistoryChange(historyStateOf(historyRef.current));
        setElements([...elementsRef.current]);
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "marquee") {
      const box = marqueeRef.current;
      marqueeRef.current = null;
      if (box && (box.width > 3 || box.height > 3)) {
        const ids = elementsRef.current
          .filter((el) => intersectsRect(el, box))
          .map((el) => el.id);
        selectedIdsRef.current = ids;
        setSelectedIds(ids);
      }
      redrawOverlay();
      return;
    }

    if (g.kind === "erase") {
      eraserTrailRef.current = [];
      if (g.erasedIds.size > 0) {
        historyRef.current = pushHistory(historyRef.current, g.snapshotBefore);
        props.onHistoryChange(historyStateOf(historyRef.current));
      }
      redrawOverlay();
    }
  };

  const handleContextMenu = (event: React.MouseEvent<HTMLDivElement>) => {
    event.preventDefault();
    event.stopPropagation();
    if (props.interactionDisabled || editingTextRef.current || !props.baseCanvas) return;
    if (gestureRef.current.kind !== "none") {
      cancelActiveGesture();
      return;
    }
    const pt = clientToScene(event.clientX, event.clientY);
    const { scaleX, scaleY } = getScale();
    const inv = 1 / Math.max(Math.min(scaleX, scaleY), 0.25);
    let hit: AnnotationElement | null = null;
    for (let i = elementsRef.current.length - 1; i >= 0; i--) {
      if (hitTestElement(elementsRef.current[i], pt, 8 * inv)) {
        hit = elementsRef.current[i];
        break;
      }
    }
    if (!hit) {
      setContextMenu(null);
      return;
    }
    if (!selectedIdsRef.current.includes(hit.id)) {
      selectedIdsRef.current = [hit.id];
      setSelectedIds([hit.id]);
    }
    const rect = containerRef.current?.getBoundingClientRect();
    setContextMenu({
      x: event.clientX - (rect?.left ?? 0),
      y: event.clientY - (rect?.top ?? 0),
    });
  };

  const handleDoubleClick = (event: React.MouseEvent<HTMLDivElement>) => {
    if (props.interactionDisabled || !props.baseCanvas) return;
    const pt = clientToScene(event.clientX, event.clientY);
    const { scaleX, scaleY } = getScale();
    const inv = 1 / Math.max(Math.min(scaleX, scaleY), 0.25);
    for (let i = elementsRef.current.length - 1; i >= 0; i--) {
      const el = elementsRef.current[i];
      if (el.type === "text" && hitTestElement(el, pt, 8 * inv)) {
        setEditingText({
          id: el.id,
          x: el.x,
          y: el.y,
          value: el.text,
          style: { ...el.textStyle },
        });
        return;
      }
    }
  };

  const contextMenuItems: MenuProps["items"] = [
    { key: "front", label: "置于顶层 (])" },
    { key: "forward", label: "上移一层" },
    { key: "backward", label: "下移一层" },
    { key: "back", label: "置于底层 ([)" },
    { type: "divider" },
    { key: "duplicate", label: "复制 (Ctrl+D)" },
    { key: "delete", label: "删除 (Del)", danger: true },
  ];

  const { scaleX, scaleY, rect: containerRect } = getScale();
  const baseCursor = props.interactionDisabled
    ? "default"
    : activeTool === "select"
      ? "default"
      : activeTool === "text"
        ? "text"
        : "crosshair";
  const cursorStyle = hoverCursor ?? baseCursor;

  return (
    <div
      ref={containerRef}
      className="screenshot-annotation-stage"
      data-ready={ready ? "true" : "false"}
      aria-hidden={!ready}
      style={{
        position: "absolute",
        inset: 0,
        cursor: cursorStyle,
        touchAction: "none",
        userSelect: "none",
      }}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={finishGesture}
      onPointerCancel={finishGesture}
      onContextMenu={handleContextMenu}
      onDoubleClick={handleDoubleClick}
    >
      <canvas
        ref={staticCanvasRef}
        style={{
          position: "absolute",
          inset: 0,
          width: "100%",
          height: "100%",
          pointerEvents: "none",
        }}
      />
      <canvas
        ref={overlayCanvasRef}
        style={{
          position: "absolute",
          inset: 0,
          width: "100%",
          height: "100%",
          pointerEvents: "none",
        }}
      />
      {contextMenu && (
        <Dropdown
          open
          onOpenChange={(open) => {
            if (!open) setContextMenu(null);
          }}
          menu={{
            items: contextMenuItems,
            onClick: ({ key }) => {
              setContextMenu(null);
              if (key === "front" || key === "forward" || key === "backward" || key === "back") {
                performReorder(selectedIdsRef.current, key);
              } else if (key === "duplicate") {
                performDuplicate(selectedIdsRef.current);
              } else if (key === "delete") {
                performDelete(selectedIdsRef.current);
              }
            },
          }}
        >
          <span
            style={{
              position: "absolute",
              left: contextMenu.x,
              top: contextMenu.y,
              width: 1,
              height: 1,
              pointerEvents: "none",
            }}
          />
        </Dropdown>
      )}
      {editingText && (
        <InlineTextEditor
          value={editingText.value}
          x={(editingText.x - originX) * scaleX}
          y={(editingText.y - originY) * scaleY}
          containerWidth={containerRect?.width ?? 0}
          containerHeight={containerRect?.height ?? 0}
          scaleX={scaleX}
          scaleY={scaleY}
          style={editingText.style}
          onChange={(value) =>
            setEditingText((current) => (current ? { ...current, value } : null))
          }
          onMove={(deltaClientX, deltaClientY) =>
            setEditingText((current) =>
              current
                ? {
                    ...current,
                    x: current.x + deltaClientX / Math.max(scaleX, 0.01),
                    y: current.y + deltaClientY / Math.max(scaleY, 0.01),
                  }
                : null,
            )
          }
          onStyleChange={(patch) =>
            setEditingText((current) =>
              current ? { ...current, style: { ...current.style, ...patch } } : null,
            )
          }
          onCommit={commitInlineText}
          onCancel={() => {
            editingTextRef.current = null;
            setEditingText(null);
          }}
        />
      )}
      {activeTool === "picker" && ready && !props.interactionDisabled && props.baseCanvas && (
        <NativePickerOverlay
          base={props.baseCanvas}
          elements={elements}
          originX={originX}
          originY={originY}
          format={props.pickerFormat}
          keyboardBlocked={props.pickerKeyboardBlocked}
          onCopyColor={props.onCopyColor}
        />
      )}
    </div>
  );
});

export default ScreenshotAnnotationEditor;
