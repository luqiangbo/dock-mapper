import { invokeCommand } from "../api/ipc";
import {
  parseAnnotationDraft,
  type ScreenshotDraftData,
} from "../screenshots/screenshot/engine/annotationModel";

export type ScreenshotDraft = ScreenshotDraftData;

export function parseDraft(bytes: Uint8Array): ScreenshotDraft {
  return parseAnnotationDraft(bytes);
}

/**
 * Uploads result PNG, compact vector draft JSON, and optional raw binary base PNG in parallel,
 * then commits all three atomically via Rust history storage.
 */
export async function saveDraft(png: Uint8Array, draft: Uint8Array, basePng?: Uint8Array) {
  const ids: string[] = [];
  try {
    const uploads = basePng
      ? await Promise.all([
          invokeCommand("upload_image", png),
          invokeCommand("upload_image", draft),
          invokeCommand("upload_image", basePng),
        ])
      : await Promise.all([
          invokeCommand("upload_image", png),
          invokeCommand("upload_image", draft),
        ]);
    ids.push(...uploads);
    return await invokeCommand("create_screenshot_draft", {
      resultImageId: ids[0],
      draftImageId: ids[1],
      ...(ids[2] ? { baseImageId: ids[2] } : {}),
    });
  } finally {
    await Promise.all(ids.map((id) => invokeCommand("release_image", { imageId: id })));
  }
}
