import { describe, expect, it } from "vitest";
import {
  annotationStyleCapabilities,
  isAnnotationStyleTool,
  isSameAnnotationSelection,
  nextNumberValue,
  parseAnnotationDraft,
  serializeAnnotationDraft,
  type ArrowElement,
  type FrameElement,
  type NumberElement,
  type ScreenshotDraftData,
} from "./annotationModel";
import {
  clampTextOrigin,
  computeElbowPoints,
  computeSmartGuides,
  cursorForHandle,
  elementBounds,
  eraserHitsElement,
  hitTestElement,
  hitTestStraightArrowMidpoint,
  intersectsRect,
  resizeElement,
  snapLinearDelta,
  translateElement,
} from "./annotationGeometry";
import { autoContrastOutlineColor } from "./annotationRenderer";
import {
  applyStyleChangesToElement,
  duplicateElements,
  EMPTY_ANNOTATION_HISTORY,
  pushHistory,
  redoHistory,
  reorderElements,
  summarizeSelection,
  undoHistory,
} from "./annotationHistory";
import { DEFAULT_NUMBER_STYLE } from "../components/annotationTypes";

const rectEl: FrameElement = {
  id: "r1",
  type: "rect",
  x: 100,
  y: 100,
  width: 200,
  height: 100,
  rotation: 0,
  opacity: 100,
  seed: 7,
  strokeColor: "#e03131",
  strokeWidth: 4,
  lineStyle: "solid",
  fillStyle: "none",
  fillColor: "transparent",
  roughness: 2,
  roundness: "round",
};

const arrowEl: ArrowElement = {
  id: "a1",
  type: "arrow",
  x: 50,
  y: 50,
  points: [
    { x: 0, y: 0 },
    { x: 120, y: 80 },
  ],
  rotation: 0,
  opacity: 100,
  seed: 9,
  strokeColor: "#1971c2",
  strokeWidth: 4,
  lineStyle: "solid",
  roughness: 1,
  arrowStyle: "sharp",
  startArrowhead: "none",
  endArrowhead: "arrow",
};

const numberEl: NumberElement = {
  id: "n1",
  type: "number",
  x: 300,
  y: 200,
  diameter: 32,
  rotation: 0,
  opacity: 100,
  seed: 11,
  value: 1,
  numberStyle: { ...DEFAULT_NUMBER_STYLE },
};

describe("自研手绘标注引擎", () => {
  it("草稿 v2 序列化与反序列化完整保留底图与全部元素", () => {
    const draft: ScreenshotDraftData = {
      version: 2,
      width: 1280,
      height: 720,
      originX: 40,
      originY: 20,
      backgroundDataURL: "data:image/png;base64,BASE",
      elements: [rectEl, arrowEl, numberEl],
    };
    const bytes = serializeAnnotationDraft(draft);
    expect(parseAnnotationDraft(bytes)).toEqual(draft);
  });

  it("空心矩形仅命中边框，实心矩形命中内部", () => {
    expect(hitTestElement(rectEl, { x: 100, y: 150 }, 8)).toBe(true);
    expect(hitTestElement(rectEl, { x: 200, y: 150 }, 8)).toBe(false);

    const filled: FrameElement = { ...rectEl, fillStyle: "solid", fillColor: "#ffc9c9" };
    expect(hitTestElement(filled, { x: 200, y: 150 }, 8)).toBe(true);
  });

  it("支持肘形箭头路径计算、平移、缩放与橡皮擦碰撞检测", () => {
    const elbow = computeElbowPoints({ x: 0, y: 0 }, { x: 100, y: 60 });
    expect(elbow).toEqual([
      { x: 0, y: 0 },
      { x: 50, y: 0 },
      { x: 50, y: 60 },
      { x: 100, y: 60 },
    ]);

    const moved = translateElement(rectEl, 30, -20);
    expect(elementBounds(moved)).toEqual({ x: 130, y: 80, width: 200, height: 100 });

    const resized = resizeElement(rectEl, "se", elementBounds(rectEl), 50, 25, false);
    expect(elementBounds(resized)).toEqual({ x: 100, y: 100, width: 250, height: 125 });

    expect(eraserHitsElement(arrowEl, { x: 110, y: 60 }, { x: 110, y: 120 }, 10)).toBe(true);
    expect(eraserHitsElement(arrowEl, { x: 400, y: 400 }, { x: 420, y: 420 }, 10)).toBe(false);
    expect(intersectsRect(numberEl, { x: 290, y: 190, width: 50, height: 50 })).toBe(true);
  });

  it("撤销与重做栈按快照回滚并保持序号递增", () => {
    let stack = EMPTY_ANNOTATION_HISTORY;
    stack = pushHistory(stack, []);
    const afterAdd = [rectEl, numberEl];
    expect(nextNumberValue(afterAdd)).toBe(2);

    const undone = undoHistory(stack, afterAdd);
    expect(undone).not.toBeNull();
    expect(undone!.elements).toEqual([]);

    const redone = redoHistory(undone!.stack, undone!.elements);
    expect(redone).not.toBeNull();
    expect(redone!.elements).toEqual(afterAdd);
  });

  it("混合选择仅暴露公共样式能力并标记冲突属性", () => {
    expect(isAnnotationStyleTool("rect")).toBe(true);
    expect(isAnnotationStyleTool("eraser")).toBe(false);
    expect(annotationStyleCapabilities(["rect", "arrow"])).toMatchObject({
      fill: false,
      arrow: false,
      lineStyle: true,
      roughness: true,
      opacity: true,
    });

    const summary = summarizeSelection([rectEl, arrowEl]);
    expect(summary.count).toBe(2);
    expect(summary.tool).toBeNull();
    expect(summary.mixedProperties).toContain("strokeColor");
    expect(isSameAnnotationSelection(summary, { ...summary })).toBe(true);

    const restyled = applyStyleChangesToElement(arrowEl, {
      strokeColor: "#2f9e44",
      endArrowhead: "triangle",
    }) as ArrowElement;
    expect(restyled.strokeColor).toBe("#2f9e44");
    expect(restyled.endArrowhead).toBe("triangle");
  });

  it("文字靠边自动防出界并按底图亮度选择高对比描边色", () => {
    expect(
      clampTextOrigin(760, 580, 120, 40, { x: 0, y: 0, width: 800, height: 600 }, 4),
    ).toEqual({ x: 676, y: 556 });
    expect(
      clampTextOrigin(-20, -10, 120, 40, { x: 0, y: 0, width: 800, height: 600 }, 4),
    ).toEqual({ x: 4, y: 4 });

    expect(autoContrastOutlineColor(0.15, "#e03131")).toBe("#ffffff");
    expect(autoContrastOutlineColor(0.15, "#ffffff")).toBe("#111827");
    expect(autoContrastOutlineColor(0.9, "#ffffff")).toBe("#111827");
    expect(autoContrastOutlineColor(0.9, "#111111")).toBe("#ffffff");
  });

  it("支持智能对齐参考线吸附、磁吸水平线、直箭头中点命中、旋转光标与图层重排/复制", () => {
    const snap = computeSmartGuides({ x: 103, y: 260, width: 80, height: 40 }, [rectEl], 5);
    expect(snap.dx).toBe(-3);
    expect(snap.guides).toHaveLength(1);
    expect(snap.guides[0].orientation).toBe("vertical");

    const horizontal = snapLinearDelta(100, 2, false, 3);
    expect(Math.abs(horizontal.y)).toBeLessThan(1e-6);
    const diag45 = snapLinearDelta(100, 90, true);
    expect(Math.abs(diag45.x - diag45.y)).toBeLessThan(1e-6);

    expect(hitTestStraightArrowMidpoint(arrowEl, { x: 110, y: 90 }, 10)).toBe(true);
    expect(cursorForHandle("e", 0)).toBe("ew-resize");
    expect(cursorForHandle("e", Math.PI / 2)).toBe("ns-resize");
    expect(cursorForHandle("rotate", 0)).toBe("grab");

    const list = [rectEl, arrowEl, numberEl];
    expect(reorderElements(list, ["r1"], "front").map((e) => e.id)).toEqual(["a1", "n1", "r1"]);
    expect(reorderElements(list, ["n1"], "back").map((e) => e.id)).toEqual(["n1", "r1", "a1"]);
    expect(reorderElements(list, ["r1"], "forward").map((e) => e.id)).toEqual(["a1", "r1", "n1"]);
    expect(reorderElements(list, ["n1"], "backward").map((e) => e.id)).toEqual(["r1", "n1", "a1"]);

    const dup = duplicateElements(list, ["r1"], 16);
    expect(dup.elements).toHaveLength(4);
    expect(dup.clonedIds).toHaveLength(1);
    expect(dup.elements[3].x).toBe(rectEl.x + 16);
    expect(dup.elements[3].id).not.toBe(rectEl.id);
  });
});
