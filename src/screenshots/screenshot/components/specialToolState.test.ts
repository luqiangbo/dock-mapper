import { describe, expect, it } from "vitest";
import { nextNumber, numberGroupsToErase } from "./specialToolState";
import { DEFAULT_ANNOTATION_STYLES } from "./annotationStyleDefaults";
import { applyStyleChangesToElement } from "../engine/annotationHistory";
import type { FrameElement } from "../engine/annotationModel";

const sampleRect: FrameElement = {
  id: "rect-1",
  type: "rect",
  x: 10,
  y: 20,
  width: 100,
  height: 60,
  rotation: 0,
  opacity: 100,
  seed: 42,
  strokeColor: "#e03131",
  strokeWidth: 3,
  lineStyle: "solid",
  fillStyle: "none",
  fillColor: "transparent",
  roughness: 2,
  roundness: "round",
};

describe("截图特殊工具", () => {
  it("序号递增，删除或撤销最高序号后按可见序号继续", () => {
    expect(nextNumber([])).toBe(1);
    expect(
      nextNumber([
        { customData: { dockmapperNumber: 1 } },
        { customData: { dockmapperNumber: 2 }, isDeleted: true },
      ]),
    ).toBe(2);
  });
  it("橡皮擦同步删除组合序号另一部分，不擦除原图或其他标注", () => {
    expect([
      ...numberGroupsToErase([
        {
          id: "circle",
          isDeleted: true,
          groupIds: ["g"],
          customData: { dockmapperTool: "number" },
        },
        { id: "text", groupIds: ["g"], customData: { dockmapperTool: "number" } },
        { id: "background", locked: true, groupIds: ["g"] },
        { id: "other", groupIds: ["other"], customData: { dockmapperTool: "number" } },
      ]),
    ]).toEqual(["text"]);
  });
  it("填充可从透明切到颜色，再恢复透明", () => {
    const filled = applyStyleChangesToElement(sampleRect, {
      fillStyle: "solid",
      fillColor: "#e03131",
    }) as FrameElement;
    expect(filled.fillColor).toBe("#e03131");
    expect(filled.fillStyle).toBe("solid");
    const cleared = applyStyleChangesToElement(filled, { fillStyle: "none" }) as FrameElement;
    expect(cleared.fillColor).toBe("transparent");
    expect(cleared.fillStyle).toBe("none");
  });
  it("形状、箭头和画笔的默认值一致，文字和高亮各自可见", () => {
    for (const key of ["shape", "line", "arrow", "pen"] as const)
      expect(DEFAULT_ANNOTATION_STYLES[key]).toMatchObject({
        stroke_color: "#e03131",
        stroke_width: 6,
        roughness: 2,
        fill_style: "none",
        opacity: 1,
      });
    expect(DEFAULT_ANNOTATION_STYLES.text.font_size).toBe(24);
    expect(DEFAULT_ANNOTATION_STYLES.highlight).toMatchObject({ stroke_width: 24, opacity: 0.32 });
    expect(DEFAULT_ANNOTATION_STYLES.number.marker_size).toBe(28);
  });
});
