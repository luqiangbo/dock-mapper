import { expect, it } from "vitest";
import { parseDraft, type ScreenshotDraft } from "./screenshotDraft";

it("重开草稿支持 v3 无 Base64 矢量草稿并兼容 v2，拒绝损坏版本", () => {
  const draftV3: ScreenshotDraft = {
    version: 3,
    width: 800,
    height: 600,
    originX: 100,
    originY: 50,
    elements: [
      {
        id: "arrow-1",
        type: "arrow",
        x: 120,
        y: 80,
        points: [
          { x: 0, y: 0 },
          { x: 100, y: 40 },
        ],
        rotation: 0,
        opacity: 100,
        seed: 1,
        strokeColor: "#e03131",
        strokeWidth: 4,
        lineStyle: "solid",
        roughness: 1,
        arrowStyle: "sharp",
        startArrowhead: "none",
        endArrowhead: "arrow",
      },
    ],
  };
  expect(parseDraft(new TextEncoder().encode(JSON.stringify(draftV3)))).toEqual(draftV3);
  const draftV2: ScreenshotDraft = { ...draftV3, version: 2, backgroundDataURL: "data:image/png;base64,AAA" };
  expect(parseDraft(new TextEncoder().encode(JSON.stringify(draftV2)))).toEqual(draftV2);
  expect(() => parseDraft(new TextEncoder().encode('{"version":1}'))).toThrow();
  expect(() => parseDraft(new TextEncoder().encode("not-json"))).toThrow();
});

// 覆盖二进制上传与原生保存的编排边界，真实磁盘事务由 Rust 测试覆盖。
it("保存失败后释放全部临时二进制对象并保留失败反馈", async () => {
  const { vi } = await import("vitest");
  const ipc = await import("../api/ipc");
  const invoke = vi.spyOn(ipc, "invokeCommand");
  invoke.mockImplementation(async (command) => {
    if (command === "upload_image") return "temp-image" as never;
    if (command === "create_screenshot_draft") throw new Error("磁盘已满");
    return undefined as never;
  });
  const { saveDraft } = await import("./screenshotDraft");
  await expect(
    saveDraft(new Uint8Array([1]), new Uint8Array([2]), new Uint8Array([3])),
  ).rejects.toThrow("磁盘已满");
  expect(invoke.mock.calls.filter(([command]) => command === "release_image")).toHaveLength(3);
  invoke.mockRestore();
});
