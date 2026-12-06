import { afterEach, describe, expect, it } from "vitest";
import {
  buildClipboardThumbnailUrl,
  buildHistoryImageUrl,
  buildHistoryThumbnailUrl,
  isTauriMediaProtocolAvailable,
} from "./mediaUrl";

describe("mediaUrl", () => {
  const originalWindow = globalThis.window;

  afterEach(() => {
    if (originalWindow === undefined) {
      delete (globalThis as { window?: unknown }).window;
    } else {
      (globalThis as { window?: unknown }).window = originalWindow;
    }
  });

  it("returns null outside Tauri runtime", () => {
    (globalThis as { window?: unknown }).window = {};
    expect(isTauriMediaProtocolAvailable()).toBe(false);
    expect(buildHistoryThumbnailUrl("shot-1")).toBeNull();
    expect(buildClipboardThumbnailUrl("clip-1")).toBeNull();
  });

  it("builds dockmapper-media URLs inside Tauri runtime", () => {
    (globalThis as { window?: unknown }).window = { __TAURI_INTERNALS__: {} };
    expect(isTauriMediaProtocolAvailable()).toBe(true);
    expect(buildHistoryThumbnailUrl("shot-1")).toBe(
      "http://dockmapper-media.localhost/history-thumb/shot-1.png",
    );
    expect(buildHistoryThumbnailUrl("shot-1", 2)).toBe(
      "http://dockmapper-media.localhost/history-thumb/shot-1.png?v=2",
    );
    expect(buildHistoryImageUrl("shot-1")).toBe(
      "http://dockmapper-media.localhost/history-image/shot-1.png",
    );
    expect(buildClipboardThumbnailUrl("clip 2")).toBe(
      "http://dockmapper-media.localhost/clipboard-thumb/clip%202.png",
    );
  });
});
