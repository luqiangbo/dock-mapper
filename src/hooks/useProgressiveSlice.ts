import { useCallback, useEffect, useMemo, useRef, useState } from "react";

export function nextVisibleLimit(current: number, total: number, step: number): number {
  if (total <= 0) return 0;
  return Math.min(total, current + Math.max(1, step));
}

export function useProgressiveSlice<T>(
  items: readonly T[],
  options: {
    initialCount?: number;
    step?: number;
    resetKey?: string;
    rootMargin?: string;
  } = {},
) {
  const { initialCount = 36, step = 24, resetKey = "", rootMargin = "480px" } = options;
  const [limit, setLimit] = useState(initialCount);
  const sentinelRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setLimit(initialCount);
  }, [initialCount, resetKey]);

  const hasMore = items.length > limit;

  const loadMore = useCallback(() => {
    setLimit((current) => nextVisibleLimit(current, items.length, step));
  }, [items.length, step]);

  useEffect(() => {
    if (!hasMore) return;
    const node = sentinelRef.current;
    if (!node || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setLimit((current) => nextVisibleLimit(current, items.length, step));
        }
      },
      { rootMargin },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [hasMore, items.length, limit, rootMargin, step]);

  const visibleItems = useMemo<T[]>(
    () => (hasMore ? items.slice(0, limit) : [...items]),
    [hasMore, items, limit],
  );

  return {
    visibleItems,
    hasMore,
    remainingCount: Math.max(0, items.length - visibleItems.length),
    loadMore,
    sentinelRef,
  };
}
