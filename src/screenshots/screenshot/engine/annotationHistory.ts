import type { AnnotTool } from "../components/AnnotationToolbar";
import {
  createElementId,
  createSeed,
  type AnnotationElement,
  type AnnotationSelectionState,
  type AnnotationStyleChanges,
  type FrameElement,
  type NumberElement,
  type TextElement,
} from "./annotationModel";
import { measureTextBlock } from "./annotationRenderer";
import type { EditorHistoryState } from "../components/editorHistory";

export interface AnnotationHistoryStack {
  past: AnnotationElement[][];
  future: AnnotationElement[][];
}

export const EMPTY_ANNOTATION_HISTORY: AnnotationHistoryStack = {
  past: [],
  future: [],
};

const MAX_HISTORY = 100;

export function pushHistory(
  stack: AnnotationHistoryStack,
  snapshot: readonly AnnotationElement[],
): AnnotationHistoryStack {
  const nextPast = [...stack.past, [...snapshot]];
  if (nextPast.length > MAX_HISTORY) nextPast.shift();
  return { past: nextPast, future: [] };
}

export function undoHistory(
  stack: AnnotationHistoryStack,
  current: readonly AnnotationElement[],
): { stack: AnnotationHistoryStack; elements: AnnotationElement[] } | null {
  if (!stack.past.length) return null;
  const previous = stack.past[stack.past.length - 1];
  return {
    stack: {
      past: stack.past.slice(0, -1),
      future: [[...current], ...stack.future],
    },
    elements: previous,
  };
}

export function redoHistory(
  stack: AnnotationHistoryStack,
  current: readonly AnnotationElement[],
): { stack: AnnotationHistoryStack; elements: AnnotationElement[] } | null {
  if (!stack.future.length) return null;
  const [next, ...rest] = stack.future;
  return {
    stack: {
      past: [...stack.past, [...current]],
      future: rest,
    },
    elements: next,
  };
}

export function historyStateOf(stack: AnnotationHistoryStack): EditorHistoryState {
  return {
    canUndo: stack.past.length > 0,
    canRedo: stack.future.length > 0,
  };
}

export function applyStyleChangesToElement(
  el: AnnotationElement,
  changes: AnnotationStyleChanges,
): AnnotationElement {
  const nextOpacity =
    changes.opacity !== undefined
      ? changes.opacity
      : el.type === "highlight" && changes.highlightOpacity !== undefined
        ? changes.highlightOpacity
        : el.opacity;

  switch (el.type) {
    case "rect":
    case "ellipse":
    case "diamond": {
      const next: FrameElement = {
        ...el,
        opacity: nextOpacity,
        strokeColor: changes.strokeColor ?? el.strokeColor,
        strokeWidth: changes.strokeWidth ?? el.strokeWidth,
        lineStyle: changes.lineStyle ?? el.lineStyle,
        fillStyle: changes.fillStyle ?? el.fillStyle,
        fillColor:
          changes.fillStyle === "none"
            ? "transparent"
            : (changes.fillColor ?? el.fillColor),
        roughness: changes.roughness ?? el.roughness,
        roundness: changes.roundness ?? el.roundness,
      };
      return next;
    }
    case "line":
      return {
        ...el,
        opacity: nextOpacity,
        strokeColor: changes.strokeColor ?? el.strokeColor,
        strokeWidth: changes.strokeWidth ?? el.strokeWidth,
        lineStyle: changes.lineStyle ?? el.lineStyle,
        roughness: changes.roughness ?? el.roughness,
      };
    case "arrow": {
      const nextStyle = changes.arrowStyle ?? el.arrowStyle;
      let nextPoints = el.points;
      if (nextStyle !== el.arrowStyle && el.points.length >= 2) {
        const start = el.points[0];
        const end = el.points[el.points.length - 1];
        if (nextStyle === "round" && el.points.length === 2) {
          const dx = end.x - start.x;
          const dy = end.y - start.y;
          nextPoints = [
            start,
            { x: (start.x + end.x) / 2 - dy * 0.14, y: (start.y + end.y) / 2 + dx * 0.14 },
            end,
          ];
        } else if (nextStyle !== "round" && el.points.length > 2) {
          nextPoints = [start, end];
        }
      }
      return {
        ...el,
        opacity: nextOpacity,
        points: nextPoints,
        strokeColor: changes.strokeColor ?? el.strokeColor,
        strokeWidth: changes.strokeWidth ?? el.strokeWidth,
        lineStyle: changes.lineStyle ?? el.lineStyle,
        roughness: changes.roughness ?? el.roughness,
        arrowStyle: nextStyle,
        startArrowhead: changes.startArrowhead ?? el.startArrowhead,
        endArrowhead: changes.endArrowhead ?? el.endArrowhead,
      };
    }
    case "pen":
      return {
        ...el,
        opacity: nextOpacity,
        strokeColor: changes.strokeColor ?? el.strokeColor,
        strokeWidth: changes.penWidth ?? changes.strokeWidth ?? el.strokeWidth,
        pressure: changes.penPressure ?? el.pressure,
      };
    case "highlight":
      return {
        ...el,
        opacity: nextOpacity,
        strokeColor: changes.strokeColor ?? el.strokeColor,
        strokeWidth: changes.highlightWidth ?? changes.strokeWidth ?? el.strokeWidth,
      };
    case "text": {
      const outlinePatch = changes.outline
        ? {
            strokeColor: changes.outline.color,
            strokeWidth: changes.outline.enabled ? changes.outline.width : 0,
          }
        : undefined;
      const nextStyle = {
        ...el.textStyle,
        ...(changes.strokeColor !== undefined ? { color: changes.strokeColor } : {}),
        ...(changes.opacity !== undefined ? { opacity: changes.opacity } : {}),
        ...outlinePatch,
        ...changes.textStyle,
      };
      const measured = measureTextBlock(el.text, nextStyle);
      const next: TextElement = {
        ...el,
        opacity: nextStyle.opacity,
        width: measured.width,
        height: measured.height,
        textStyle: nextStyle,
      };
      return next;
    }
    case "number": {
      const nextStyle = {
        ...el.numberStyle,
        ...(changes.outline ? { outline: { ...changes.outline } } : {}),
        ...changes.numberStyle,
      };
      const next: NumberElement = {
        ...el,
        opacity: nextOpacity,
        diameter: nextStyle.size,
        numberStyle: nextStyle,
      };
      return next;
    }
    case "mosaic":
      return { ...el, opacity: nextOpacity };
  }
}

export function summarizeSelection(
  selected: readonly AnnotationElement[],
): AnnotationSelectionState {
  if (!selected.length) {
    return { tool: null, tools: [], count: 0 };
  }
  const tools = selected.map((el) => el.type as AnnotTool);
  const uniqueTools = [...new Set(tools)];
  const tool = uniqueTools.length === 1 ? uniqueTools[0] : null;
  const first = selected[0];
  const mixed = new Set<string>();

  const sameOrMixed = <T>(key: string, getter: (el: AnnotationElement) => T | undefined): T | undefined => {
    const val = getter(first);
    for (let i = 1; i < selected.length; i++) {
      if (getter(selected[i]) !== val) {
        mixed.add(key);
        return undefined;
      }
    }
    return val;
  };

  const state: AnnotationSelectionState = {
    tool,
    tools,
    count: selected.length,
    strokeColor: sameOrMixed("strokeColor", (el) =>
      el.type === "text"
        ? el.textStyle.color
        : "strokeColor" in el
          ? el.strokeColor
          : undefined,
    ),
    strokeWidth: sameOrMixed("strokeWidth", (el) =>
      "strokeWidth" in el ? el.strokeWidth : undefined,
    ),
    lineStyle: sameOrMixed("lineStyle", (el) => ("lineStyle" in el ? el.lineStyle : undefined)),
    fillColor: sameOrMixed("fillColor", (el) => ("fillColor" in el ? el.fillColor : undefined)),
    fillStyle: sameOrMixed("fillStyle", (el) => ("fillStyle" in el ? el.fillStyle : undefined)),
    roughness: sameOrMixed("roughness", (el) => ("roughness" in el ? el.roughness : undefined)),
    roundness: sameOrMixed("roundness", (el) => ("roundness" in el ? el.roundness : undefined)),
    opacity: sameOrMixed("opacity", (el) => el.opacity),
    arrowStyle: sameOrMixed("arrowStyle", (el) => (el.type === "arrow" ? el.arrowStyle : undefined)),
    startArrowhead: sameOrMixed("startArrowhead", (el) =>
      el.type === "arrow" ? el.startArrowhead : undefined,
    ),
    endArrowhead: sameOrMixed("endArrowhead", (el) =>
      el.type === "arrow" ? el.endArrowhead : undefined,
    ),
    textStyle: first.type === "text" && uniqueTools.length === 1 ? first.textStyle : undefined,
    numberStyle: first.type === "number" && uniqueTools.length === 1 ? first.numberStyle : undefined,
  };

  if (mixed.size) state.mixedProperties = [...mixed];
  return state;
}

export type LayerOrderAction = "front" | "forward" | "backward" | "back";

export function reorderElements(
  elements: readonly AnnotationElement[],
  selectedIds: readonly string[],
  action: LayerOrderAction,
): AnnotationElement[] {
  if (!selectedIds.length || elements.length <= 1) return [...elements];
  const idSet = new Set(selectedIds);
  const next = [...elements];
  if (action === "front") {
    const rest = next.filter((el) => !idSet.has(el.id));
    const picked = next.filter((el) => idSet.has(el.id));
    return [...rest, ...picked];
  }
  if (action === "back") {
    const picked = next.filter((el) => idSet.has(el.id));
    const rest = next.filter((el) => !idSet.has(el.id));
    return [...picked, ...rest];
  }
  if (action === "forward") {
    for (let i = next.length - 2; i >= 0; i--) {
      if (idSet.has(next[i].id) && !idSet.has(next[i + 1].id)) {
        const tmp = next[i];
        next[i] = next[i + 1];
        next[i + 1] = tmp;
      }
    }
    return next;
  }
  // backward
  for (let i = 1; i < next.length; i++) {
    if (idSet.has(next[i].id) && !idSet.has(next[i - 1].id)) {
      const tmp = next[i];
      next[i] = next[i - 1];
      next[i - 1] = tmp;
    }
  }
  return next;
}

export function duplicateElements(
  elements: readonly AnnotationElement[],
  selectedIds: readonly string[],
  offset = 16,
): { elements: AnnotationElement[]; clonedIds: string[] } {
  if (!selectedIds.length) return { elements: [...elements], clonedIds: [] };
  const idSet = new Set(selectedIds);
  const clones: AnnotationElement[] = [];
  for (const el of elements) {
    if (!idSet.has(el.id)) continue;
    const copy = structuredClone(el);
    copy.id = createElementId();
    copy.seed = createSeed();
    copy.x += offset;
    copy.y += offset;
    clones.push(copy);
  }
  return {
    elements: [...elements, ...clones],
    clonedIds: clones.map((c) => c.id),
  };
}
