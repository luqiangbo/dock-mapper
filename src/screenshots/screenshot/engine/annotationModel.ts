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
  ToolSettings,
} from "../components/annotationTypes";
import type { MosaicEffect } from "../../../types";

export interface ScenePoint {
  x: number;
  y: number;
}

export interface FreehandPoint {
  x: number;
  y: number;
  pressure?: number;
}

export interface SceneBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

interface BaseElement {
  id: string;
  x: number;
  y: number;
  rotation: number;
  opacity: number;
  seed: number;
}

export interface FrameElement extends BaseElement {
  type: "rect" | "ellipse" | "diamond";
  width: number;
  height: number;
  strokeColor: string;
  strokeWidth: number;
  lineStyle: LineStyle;
  fillStyle: FillStyle;
  fillColor: string;
  roughness: Roughness;
  roundness: ElementRoundness;
}

export interface LineElement extends BaseElement {
  type: "line";
  /** Points relative to (x, y). */
  points: ScenePoint[];
  strokeColor: string;
  strokeWidth: number;
  lineStyle: LineStyle;
  roughness: Roughness;
}

export interface ArrowElement extends BaseElement {
  type: "arrow";
  /** Points relative to (x, y). */
  points: ScenePoint[];
  strokeColor: string;
  strokeWidth: number;
  lineStyle: LineStyle;
  roughness: Roughness;
  arrowStyle: ArrowStyle;
  startArrowhead: Arrowhead;
  endArrowhead: Arrowhead;
}

export interface FreehandElement extends BaseElement {
  type: "pen" | "highlight";
  /** Points relative to (x, y). */
  points: FreehandPoint[];
  strokeColor: string;
  strokeWidth: number;
  pressure: boolean;
}

export interface TextElement extends BaseElement {
  type: "text";
  width: number;
  height: number;
  text: string;
  textStyle: TextStyle;
}

export interface MosaicElement extends BaseElement {
  type: "mosaic";
  width: number;
  height: number;
  effect: MosaicEffect;
  blockSize: number;
  blurRadius: number;
  /** Optional legacy PNG dataURL for backward compatibility with older drafts. */
  dataURL?: string;
}

export interface NumberElement extends BaseElement {
  type: "number";
  diameter: number;
  value: number;
  numberStyle: NumberStyle;
}

export type AnnotationElement =
  | FrameElement
  | LineElement
  | ArrowElement
  | FreehandElement
  | TextElement
  | MosaicElement
  | NumberElement;

export interface ScreenshotDraftData {
  version: 2 | 3;
  width: number;
  height: number;
  originX: number;
  originY: number;
  /** Present in legacy v2 drafts; v3 stores background as separate binary `base.png`. */
  backgroundDataURL?: string;
  elements: AnnotationElement[];
}

export interface AnnotationCrop {
  sourceX: number;
  sourceY: number;
  sourceWidth: number;
  sourceHeight: number;
  outputWidth: number;
  outputHeight: number;
}

export type AnnotationEditorStatus = "loading" | "ready" | "failed";

export type AnnotationStyleChanges = Partial<
  Pick<
    ToolSettings,
    | "strokeColor"
    | "strokeWidth"
    | "fillColor"
    | "fillStyle"
    | "lineStyle"
    | "roughness"
    | "roundness"
    | "opacity"
    | "arrowStyle"
    | "startArrowhead"
    | "endArrowhead"
    | "penWidth"
    | "penPressure"
    | "highlightWidth"
    | "highlightOpacity"
    | "textStyle"
    | "outline"
    | "numberStyle"
  >
>;

export interface AnnotationEditorHandle {
  cancelArrow: () => boolean;
  clearSelection: () => void;
  selectElement?: (id: string) => void;
  reorderElement?: (id: string, action: "front" | "forward" | "backward" | "back") => void;
  deleteElement?: (id: string) => void;
  hitTest: (clientX: number, clientY: number) => boolean;
  exportDraft: () => Uint8Array;
  exportBasePng?: () => Promise<Uint8Array>;
  exportPng: (background?: HTMLCanvasElement) => Promise<Uint8Array>;
  setTool: (tool: AnnotTool) => void;
  applyStyle: (changes: AnnotationStyleChanges, commit?: boolean) => void;
  undo: () => void;
  redo: () => void;
  isEditingText: () => boolean;
  hasElements?: () => boolean;
  getStatus: () => AnnotationEditorStatus;
}

export interface AnnotationSelectionState {
  tool: AnnotTool | null;
  tools: AnnotTool[];
  count: number;
  mixedProperties?: string[];
  strokeColor?: string;
  strokeWidth?: number;
  lineStyle?: LineStyle;
  fillColor?: string;
  fillStyle?: FillStyle;
  roughness?: Roughness;
  roundness?: ElementRoundness;
  opacity?: number;
  arrowStyle?: ArrowStyle;
  startArrowhead?: Arrowhead;
  endArrowhead?: Arrowhead;
  textStyle?: TextStyle;
  numberStyle?: NumberStyle;
}

export const STYLE_TOOLS = new Set([
  "rect",
  "ellipse",
  "diamond",
  "line",
  "arrow",
  "pen",
  "highlight",
  "text",
] as const);

export function isAnnotationStyleTool(tool: AnnotTool): tool is Exclude<AnnotTool, null> {
  return Boolean(tool && STYLE_TOOLS.has(tool as never));
}

export interface AnnotationStyleCapabilities {
  fill: boolean;
  arrow: boolean;
  text: boolean;
  strokeWidth: boolean;
  lineStyle: boolean;
  roughness: boolean;
  roundness: boolean;
  opacity: boolean;
}

export function annotationStyleCapabilities(
  tools: readonly AnnotTool[],
): AnnotationStyleCapabilities {
  const kinds = [...new Set(tools.filter(isAnnotationStyleTool))];
  const all = (predicate: (tool: (typeof kinds)[number]) => boolean) =>
    kinds.length > 0 && kinds.every(predicate);
  const frames = all((tool) => tool === "rect" || tool === "ellipse" || tool === "diamond");
  const linear = all(
    (tool) =>
      tool === "rect" ||
      tool === "ellipse" ||
      tool === "diamond" ||
      tool === "line" ||
      tool === "arrow",
  );
  return {
    fill: frames,
    arrow: all((tool) => tool === "arrow"),
    text: all((tool) => tool === "text"),
    strokeWidth: !kinds.includes("text"),
    lineStyle: linear,
    roughness: linear,
    roundness: all((tool) => tool === "rect"),
    opacity: kinds.length > 0,
  };
}

function sameValues<T extends string | null>(left: readonly T[], right: readonly T[]): boolean {
  if (left.length !== right.length) return false;
  return [...left].sort().every((tool, index) => tool === [...right].sort()[index]);
}

function sameTextStyle(left?: TextStyle, right?: TextStyle): boolean {
  return (
    left?.fontSize === right?.fontSize &&
    left?.color === right?.color &&
    left?.font === right?.font &&
    left?.textAlign === right?.textAlign &&
    left?.opacity === right?.opacity &&
    left?.bold === right?.bold &&
    left?.strokeColor === right?.strokeColor &&
    left?.strokeWidth === right?.strokeWidth &&
    Boolean(left?.backdrop) === Boolean(right?.backdrop)
  );
}

export function isSameAnnotationSelection(
  left: AnnotationSelectionState,
  right: AnnotationSelectionState,
): boolean {
  return (
    left.tool === right.tool &&
    left.count === right.count &&
    sameValues(left.tools, right.tools) &&
    sameValues(left.mixedProperties ?? [], right.mixedProperties ?? []) &&
    left.strokeColor === right.strokeColor &&
    left.strokeWidth === right.strokeWidth &&
    left.lineStyle === right.lineStyle &&
    left.fillColor === right.fillColor &&
    left.fillStyle === right.fillStyle &&
    left.roughness === right.roughness &&
    left.roundness === right.roundness &&
    left.opacity === right.opacity &&
    left.arrowStyle === right.arrowStyle &&
    left.startArrowhead === right.startArrowhead &&
    left.endArrowhead === right.endArrowhead &&
    sameTextStyle(left.textStyle, right.textStyle) &&
    JSON.stringify(left.numberStyle) === JSON.stringify(right.numberStyle)
  );
}

export function createSeed(): number {
  return Math.floor(Math.random() * 2_000_000_000) + 1;
}

export function createElementId(): string {
  return typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
    ? crypto.randomUUID()
    : `el-${Date.now()}-${Math.random().toString(36).slice(2, 9)}`;
}

export function serializeAnnotationDraft(draft: ScreenshotDraftData): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(draft));
}

export function parseAnnotationDraft(bytes: Uint8Array): ScreenshotDraftData {
  let raw: unknown;
  try {
    raw = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    throw new Error("截图草稿数据已损坏，无法解析");
  }
  if (!raw || typeof raw !== "object") {
    throw new Error("截图草稿格式损坏或版本不受支持");
  }
  const obj = raw as Record<string, unknown>;
  if (
    obj.version === 3 &&
    typeof obj.width === "number" &&
    typeof obj.height === "number" &&
    obj.width > 0 &&
    obj.height > 0 &&
    Array.isArray(obj.elements)
  ) {
    return {
      version: 3,
      width: obj.width,
      height: obj.height,
      originX: typeof obj.originX === "number" ? obj.originX : 0,
      originY: typeof obj.originY === "number" ? obj.originY : 0,
      elements: obj.elements as AnnotationElement[],
    };
  }
  if (
    obj.version === 2 &&
    typeof obj.width === "number" &&
    typeof obj.height === "number" &&
    obj.width > 0 &&
    obj.height > 0 &&
    typeof obj.backgroundDataURL === "string" &&
    obj.backgroundDataURL.length > 0 &&
    Array.isArray(obj.elements)
  ) {
    return {
      version: 2,
      width: obj.width,
      height: obj.height,
      originX: typeof obj.originX === "number" ? obj.originX : 0,
      originY: typeof obj.originY === "number" ? obj.originY : 0,
      backgroundDataURL: obj.backgroundDataURL,
      elements: obj.elements as AnnotationElement[],
    };
  }
  throw new Error("截图草稿格式损坏或版本不受支持");
}

export function nextNumberValue(elements: readonly AnnotationElement[], fallbackStart = 1): number {
  let max = fallbackStart - 1;
  for (const el of elements) {
    if (el.type === "number" && el.value > max) max = el.value;
  }
  return max + 1;
}
