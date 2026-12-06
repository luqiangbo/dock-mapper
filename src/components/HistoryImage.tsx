import { memo, useEffect, useRef, useState } from "react";
import { App as AntApp, Button, Spin } from "antd";
import { errorMessage, historyApi } from "../api/commands";
import { buildHistoryThumbnailUrl, detectImageBlobMime } from "../utils/mediaUrl";
import { createRequestQueue } from "../utils/requestQueue";
import styles from "./components.module.scss";

const thumbnailRequests = createRequestQueue(8);
const MAX_THUMBNAIL_CACHE = 160;
const thumbnailUrlCache = new Map<string, string>();

function getCachedThumbnail(id: string): string | undefined {
  const cached = thumbnailUrlCache.get(id);
  if (!cached) return undefined;
  // Refresh LRU recency
  thumbnailUrlCache.delete(id);
  thumbnailUrlCache.set(id, cached);
  return cached;
}

function putCachedThumbnail(id: string, url: string): void {
  const existing = thumbnailUrlCache.get(id);
  if (existing && existing !== url) {
    URL.revokeObjectURL(existing);
    thumbnailUrlCache.delete(id);
  }
  thumbnailUrlCache.set(id, url);
  while (thumbnailUrlCache.size > MAX_THUMBNAIL_CACHE) {
    const oldest = thumbnailUrlCache.entries().next().value;
    if (!oldest) break;
    thumbnailUrlCache.delete(oldest[0]);
    URL.revokeObjectURL(oldest[1]);
  }
}

function evictCachedThumbnail(id: string): void {
  const existing = thumbnailUrlCache.get(id);
  if (existing) {
    URL.revokeObjectURL(existing);
    thumbnailUrlCache.delete(id);
  }
}

function HistoryImage({ id, ids }: { id: string; ids?: string[] }) {
  const hostRef = useRef<HTMLDivElement>(null);
  const { notification } = AntApp.useApp();
  const [opening, setOpening] = useState(false);
  const [preferIpcFallback, setPreferIpcFallback] = useState(false);
  const [nearViewport, setNearViewport] = useState(() => Boolean(getCachedThumbnail(id)));
  const [thumbnailUrl, setThumbnailUrl] = useState(() => getCachedThumbnail(id) ?? "");
  const [failed, setFailed] = useState(false);
  const [thumbnailAttempt, setThumbnailAttempt] = useState(0);

  useEffect(() => {
    setPreferIpcFallback(false);
    const cached = getCachedThumbnail(id);
    if (cached) {
      setThumbnailUrl(cached);
      setNearViewport(true);
      setFailed(false);
      return;
    }
    setThumbnailUrl("");
    const host = hostRef.current;
    if (!host || typeof IntersectionObserver === "undefined") {
      setNearViewport(true);
      return;
    }
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry?.isIntersecting) return;
        setNearViewport(true);
        observer.disconnect();
      },
      { rootMargin: "320px" },
    );
    observer.observe(host);
    return () => observer.disconnect();
  }, [id]);

  useEffect(() => {
    if (!nearViewport) return;
    const protocolUrl = preferIpcFallback ? null : buildHistoryThumbnailUrl(id, thumbnailAttempt);
    if (protocolUrl) {
      setThumbnailUrl(protocolUrl);
      setFailed(false);
      return;
    }
    const cached = getCachedThumbnail(id);
    if (cached) {
      setThumbnailUrl(cached);
      setFailed(false);
      return;
    }
    let disposed = false;
    const controller = new AbortController();
    setFailed(false);
    void thumbnailRequests
      .run(() => historyApi.thumbnail(id), controller.signal)
      .then((payload) => {
        if (disposed) return;
        const objectUrl = URL.createObjectURL(
          new Blob([payload], { type: detectImageBlobMime(payload) }),
        );
        putCachedThumbnail(id, objectUrl);
        setThumbnailUrl(objectUrl);
      })
      .catch(() => {
        if (!disposed) setFailed(true);
      });
    return () => {
      disposed = true;
      controller.abort();
    };
  }, [id, nearViewport, preferIpcFallback, thumbnailAttempt]);

  return (
    <div ref={hostRef} className={styles.historyImageHost}>
      {failed ? (
        <div className={styles.historyImageFallback}>
          <span>缩略图加载失败</span>
          <Button
            size="small"
            onClick={() => {
              evictCachedThumbnail(id);
              setThumbnailAttempt((attempt) => attempt + 1);
            }}
          >
            重试
          </Button>
        </div>
      ) : !thumbnailUrl ? (
        nearViewport ? (
          <Spin size="small" />
        ) : null
      ) : (
        <Button
          type="text"
          className={styles.historyPreviewButton}
          aria-label="查看截图原图"
          disabled={opening}
          aria-busy={opening}
          onClick={() => {
            setOpening(true);
            void historyApi
              .openPreview(id, ids)
              .catch((error) =>
                notification.error({
                  message: "原图预览打开失败",
                  description: errorMessage(error),
                }),
              )
              .finally(() => setOpening(false));
          }}
        >
          <img
            src={thumbnailUrl}
            alt="历史截图"
            decoding="async"
            loading="lazy"
            className={styles.historyImage}
            onError={() => {
              if (!preferIpcFallback && buildHistoryThumbnailUrl(id) !== null) {
                setPreferIpcFallback(true);
                setThumbnailUrl("");
                return;
              }
              evictCachedThumbnail(id);
              setThumbnailUrl("");
              setFailed(true);
            }}
          />
          {opening && <span className={styles.historyOpening}>正在打开原图…</span>}
        </Button>
      )}
    </div>
  );
}

export default memo(HistoryImage);
