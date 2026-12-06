const MEDIA_PROTOCOL_ORIGIN = "http://dockmapper-media.localhost";

export function isTauriMediaProtocolAvailable(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function buildHistoryThumbnailUrl(id: string, attempt = 0): string | null {
  if (!isTauriMediaProtocolAvailable() || !id) return null;
  const base = `${MEDIA_PROTOCOL_ORIGIN}/history-thumb/${encodeURIComponent(id)}.png`;
  return attempt > 0 ? `${base}?v=${attempt}` : base;
}

export function buildHistoryImageUrl(id: string, attempt = 0): string | null {
  if (!isTauriMediaProtocolAvailable() || !id) return null;
  const base = `${MEDIA_PROTOCOL_ORIGIN}/history-image/${encodeURIComponent(id)}.png`;
  return attempt > 0 ? `${base}?v=${attempt}` : base;
}

export function detectImageBlobMime(bytes: ArrayBuffer | Uint8Array): string {
  const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (
    view.byteLength >= 12 &&
    view[0] === 0x52 &&
    view[1] === 0x49 &&
    view[2] === 0x46 &&
    view[3] === 0x46 &&
    view[8] === 0x57 &&
    view[9] === 0x45 &&
    view[10] === 0x42 &&
    view[11] === 0x50
  ) {
    return "image/webp";
  }
  return "image/png";
}

export function buildClipboardThumbnailUrl(id: string, attempt = 0): string | null {
  if (!isTauriMediaProtocolAvailable() || !id) return null;
  const base = `${MEDIA_PROTOCOL_ORIGIN}/clipboard-thumb/${encodeURIComponent(id)}.png`;
  return attempt > 0 ? `${base}?v=${attempt}` : base;
}
