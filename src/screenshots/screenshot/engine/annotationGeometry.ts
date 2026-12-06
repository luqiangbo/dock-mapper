import type {
  AnnotationElement,
  ArrowElement,
  FreehandElement,
  LineElement,
  SceneBounds,
  ScenePoint,
} from "./annotationModel";

export type ResizeHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w" | "rotate";

export function rotatePoint(point: ScenePoint, center: ScenePoint, angle: number): ScenePoint {
  if (!angle) return point;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const dx = point.x - center.x;
  const dy = point.y - center.y;
  return {
    x: center.x + dx * cos - dy * sin,
    y: center.y + dx * sin + dy * cos,
  };
}

export function unrotatePoint(point: ScenePoint, center: ScenePoint, angle: number): ScenePoint {
  return rotatePoint(point, center, -angle);
}

export function elementBounds(el: AnnotationElement): SceneBounds {
  switch (el.type) {
    case "rect":
    case "ellipse":
    case "diamond":
    case "text":
    case "mosaic":
      return {
        x: Math.min(el.x, el.x + el.width),
        y: Math.min(el.y, el.y + el.height),
        width: Math.abs(el.width),
        height: Math.abs(el.height),
      };
    case "number":
      return {
        x: el.x,
        y: el.y,
        width: el.diameter,
        height: el.diameter,
      };
    case "line":
    case "arrow":
    case "pen":
    case "highlight": {
      if (!el.points.length) return { x: el.x, y: el.y, width: 0, height: 0 };
      let minX = Infinity;
      let minY = Infinity;
      let maxX = -Infinity;
      let maxY = -Infinity;
      for (const pt of el.points) {
        const px = el.x + pt.x;
        const py = el.y + pt.y;
        if (px < minX) minX = px;
        if (py < minY) minY = py;
        if (px > maxX) maxX = px;
        if (py > maxY) maxY = py;
      }
      return {
        x: minX,
        y: minY,
        width: maxX - minX,
        height: maxY - minY,
      };
    }
  }
}

export function elementCenter(el: AnnotationElement): ScenePoint {
  const b = elementBounds(el);
  return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
}

export function commonBounds(elements: readonly AnnotationElement[]): SceneBounds | null {
  if (!elements.length) return null;
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const el of elements) {
    const b = elementBounds(el);
    if (el.rotation) {
      const c = { x: b.x + b.width / 2, y: b.y + b.height / 2 };
      const corners = [
        { x: b.x, y: b.y },
        { x: b.x + b.width, y: b.y },
        { x: b.x + b.width, y: b.y + b.height },
        { x: b.x, y: b.y + b.height },
      ].map((pt) => rotatePoint(pt, c, el.rotation));
      for (const pt of corners) {
        if (pt.x < minX) minX = pt.x;
        if (pt.y < minY) minY = pt.y;
        if (pt.x > maxX) maxX = pt.x;
        if (pt.y > maxY) maxY = pt.y;
      }
    } else {
      if (b.x < minX) minX = b.x;
      if (b.y < minY) minY = b.y;
      if (b.x + b.width > maxX) maxX = b.x + b.width;
      if (b.y + b.height > maxY) maxY = b.y + b.height;
    }
  }
  return { x: minX, y: minY, width: maxX - minX, height: maxY - minY };
}

export function pointToSegmentDistance(p: ScenePoint, a: ScenePoint, b: ScenePoint): number {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const lenSq = dx * dx + dy * dy;
  if (lenSq === 0) return Math.hypot(p.x - a.x, p.y - a.y);
  const t = Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / lenSq));
  return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
}

export function computeElbowPoints(start: ScenePoint, end: ScenePoint): ScenePoint[] {
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  if (Math.abs(dx) < 4 || Math.abs(dy) < 4) return [start, end];
  if (Math.abs(dx) >= Math.abs(dy)) {
    const midX = start.x + dx / 2;
    return [start, { x: midX, y: start.y }, { x: midX, y: end.y }, end];
  }
  const midY = start.y + dy / 2;
  return [start, { x: start.x, y: midY }, { x: end.x, y: midY }, end];
}

export function arrowPolyline(el: ArrowElement): ScenePoint[] {
  const abs = el.points.map((pt) => ({ x: el.x + pt.x, y: el.y + pt.y }));
  if (abs.length < 2) return abs;
  if (el.arrowStyle === "elbow" && abs.length === 2) {
    return computeElbowPoints(abs[0], abs[1]);
  }
  if (el.arrowStyle === "round" && abs.length === 3) {
    // Sample quadratic curve p0 -> p1 -> p2
    const samples: ScenePoint[] = [];
    const steps = 16;
    for (let i = 0; i <= steps; i++) {
      const t = i / steps;
      const mt = 1 - t;
      samples.push({
        x: mt * mt * abs[0].x + 2 * mt * t * abs[1].x + t * t * abs[2].x,
        y: mt * mt * abs[0].y + 2 * mt * t * abs[1].y + t * t * abs[2].y,
      });
    }
    return samples;
  }
  return abs;
}

export function hitTestElement(
  el: AnnotationElement,
  point: ScenePoint,
  margin = 8,
): boolean {
  const b = elementBounds(el);
  const center = { x: b.x + b.width / 2, y: b.y + b.height / 2 };
  const local = unrotatePoint(point, center, el.rotation);

  switch (el.type) {
    case "text":
    case "mosaic":
      return (
        local.x >= b.x - margin &&
        local.x <= b.x + b.width + margin &&
        local.y >= b.y - margin &&
        local.y <= b.y + b.height + margin
      );
    case "number": {
      const r = el.diameter / 2 + margin;
      return Math.hypot(local.x - center.x, local.y - center.y) <= r;
    }
    case "rect": {
      const filled = el.fillStyle !== "none" && el.fillColor !== "transparent";
      const pad = Math.max(margin, el.strokeWidth / 2 + 4);
      const insideOuter =
        local.x >= b.x - pad &&
        local.x <= b.x + b.width + pad &&
        local.y >= b.y - pad &&
        local.y <= b.y + b.height + pad;
      if (!insideOuter) return false;
      if (filled) return true;
      const insideInner =
        local.x > b.x + pad &&
        local.x < b.x + b.width - pad &&
        local.y > b.y + pad &&
        local.y < b.y + b.height - pad;
      return !insideInner;
    }
    case "ellipse": {
      const rx = Math.max(b.width / 2, 1);
      const ry = Math.max(b.height / 2, 1);
      const pad = Math.max(margin, el.strokeWidth / 2 + 4);
      const dx = local.x - center.x;
      const dy = local.y - center.y;
      const outer = (dx * dx) / ((rx + pad) * (rx + pad)) + (dy * dy) / ((ry + pad) * (ry + pad));
      if (outer > 1) return false;
      const filled = el.fillStyle !== "none" && el.fillColor !== "transparent";
      if (filled) return true;
      const irx = Math.max(rx - pad, 0);
      const iry = Math.max(ry - pad, 0);
      if (irx === 0 || iry === 0) return true;
      const inner = (dx * dx) / (irx * irx) + (dy * dy) / (iry * iry);
      return inner >= 1;
    }
    case "diamond": {
      const rx = Math.max(b.width / 2, 1);
      const ry = Math.max(b.height / 2, 1);
      const pad = Math.max(margin, el.strokeWidth / 2 + 4);
      const norm = Math.abs(local.x - center.x) / (rx + pad) + Math.abs(local.y - center.y) / (ry + pad);
      if (norm > 1) return false;
      const filled = el.fillStyle !== "none" && el.fillColor !== "transparent";
      if (filled) return true;
      const irx = Math.max(rx - pad, 0);
      const iry = Math.max(ry - pad, 0);
      if (irx === 0 || iry === 0) return true;
      return Math.abs(local.x - center.x) / irx + Math.abs(local.y - center.y) / iry >= 1;
    }
    case "line":
    case "arrow": {
      const pts =
        el.type === "arrow"
          ? arrowPolyline(el)
          : el.points.map((pt) => ({ x: el.x + pt.x, y: el.y + pt.y }));
      const threshold = Math.max(margin, el.strokeWidth / 2 + 6);
      if (pts.length === 1) {
        return Math.hypot(local.x - pts[0].x, local.y - pts[0].y) <= threshold;
      }
      for (let i = 0; i < pts.length - 1; i++) {
        if (pointToSegmentDistance(local, pts[i], pts[i + 1]) <= threshold) return true;
      }
      return false;
    }
    case "pen":
    case "highlight": {
      const threshold = Math.max(margin, el.strokeWidth / 2 + 5);
      if (
        local.x < b.x - threshold ||
        local.x > b.x + b.width + threshold ||
        local.y < b.y - threshold ||
        local.y > b.y + b.height + threshold
      ) {
        return false;
      }
      const pts = el.points;
      if (pts.length === 1) {
        return Math.hypot(local.x - (el.x + pts[0].x), local.y - (el.y + pts[0].y)) <= threshold;
      }
      for (let i = 0; i < pts.length - 1; i++) {
        const a = { x: el.x + pts[i].x, y: el.y + pts[i].y };
        const c = { x: el.x + pts[i + 1].x, y: el.y + pts[i + 1].y };
        if (pointToSegmentDistance(local, a, c) <= threshold) return true;
      }
      return false;
    }
  }
}

export function handlePositions(
  bounds: SceneBounds,
  rotation: number,
  rotateOffset = 24,
): Record<ResizeHandle, ScenePoint> {
  const { x, y, width, height } = bounds;
  const center = { x: x + width / 2, y: y + height / 2 };
  const raw: Record<ResizeHandle, ScenePoint> = {
    nw: { x, y },
    n: { x: x + width / 2, y },
    ne: { x: x + width, y },
    e: { x: x + width, y: y + height / 2 },
    se: { x: x + width, y: y + height },
    s: { x: x + width / 2, y: y + height },
    sw: { x, y: y + height },
    w: { x, y: y + height / 2 },
    rotate: { x: x + width / 2, y: y - rotateOffset },
  };
  if (!rotation) return raw;
  const out = {} as Record<ResizeHandle, ScenePoint>;
  for (const key of Object.keys(raw) as ResizeHandle[]) {
    out[key] = rotatePoint(raw[key], center, rotation);
  }
  return out;
}

export function hitTestHandles(
  bounds: SceneBounds,
  rotation: number,
  point: ScenePoint,
  hitRadius = 10,
  rotateOffset = 24,
): ResizeHandle | null {
  const positions = handlePositions(bounds, rotation, rotateOffset);
  for (const key of ["rotate", "nw", "ne", "se", "sw", "n", "e", "s", "w"] as ResizeHandle[]) {
    const pos = positions[key];
    if (Math.hypot(point.x - pos.x, point.y - pos.y) <= hitRadius) {
      return key;
    }
  }
  return null;
}

export function hitTestLinearPoint(
  el: LineElement | ArrowElement,
  point: ScenePoint,
  hitRadius = 10,
): number | null {
  const center = elementCenter(el);
  const local = unrotatePoint(point, center, el.rotation);
  for (let i = 0; i < el.points.length; i++) {
    const px = el.x + el.points[i].x;
    const py = el.y + el.points[i].y;
    if (Math.hypot(local.x - px, local.y - py) <= hitRadius) return i;
  }
  return null;
}

export function translateElement<T extends AnnotationElement>(el: T, dx: number, dy: number): T {
  return { ...el, x: el.x + dx, y: el.y + dy };
}

export function resizeElement<T extends AnnotationElement>(
  el: T,
  handle: Exclude<ResizeHandle, "rotate">,
  startBounds: SceneBounds,
  dx: number,
  dy: number,
  keepAspect = false,
): T {
  const center = {
    x: startBounds.x + startBounds.width / 2,
    y: startBounds.y + startBounds.height / 2,
  };
  // Project delta into the element's unrotated local axes
  const localDelta = el.rotation
    ? {
        x: dx * Math.cos(-el.rotation) - dy * Math.sin(-el.rotation),
        y: dx * Math.sin(-el.rotation) + dy * Math.cos(-el.rotation),
      }
    : { x: dx, y: dy };

  let left = startBounds.x;
  let top = startBounds.y;
  let right = startBounds.x + startBounds.width;
  let bottom = startBounds.y + startBounds.height;

  if (handle.includes("w")) left += localDelta.x;
  if (handle.includes("e")) right += localDelta.x;
  if (handle.includes("n")) top += localDelta.y;
  if (handle.includes("s")) bottom += localDelta.y;

  const minSize = 8;
  if (right - left < minSize) {
    if (handle.includes("w")) left = right - minSize;
    else right = left + minSize;
  }
  if (bottom - top < minSize) {
    if (handle.includes("n")) top = bottom - minSize;
    else bottom = top + minSize;
  }

  let nextWidth = right - left;
  let nextHeight = bottom - top;

  if (keepAspect && startBounds.width > 0 && startBounds.height > 0) {
    const aspect = startBounds.width / startBounds.height;
    if (nextWidth / nextHeight > aspect) {
      nextHeight = nextWidth / aspect;
      if (handle.includes("n")) top = bottom - nextHeight;
      else bottom = top + nextHeight;
    } else {
      nextWidth = nextHeight * aspect;
      if (handle.includes("w")) left = right - nextWidth;
      else right = left + nextWidth;
    }
  }

  // Compensate center shift when rotated so the opposite anchor stays pinned
  let shiftX = 0;
  let shiftY = 0;
  if (el.rotation) {
    const nextLocalCenter = { x: (left + right) / 2, y: (top + bottom) / 2 };
    const worldNextCenter = rotatePoint(nextLocalCenter, center, el.rotation);
    shiftX = worldNextCenter.x - nextLocalCenter.x;
    shiftY = worldNextCenter.y - nextLocalCenter.y;
  }

  const nx = left + shiftX;
  const ny = top + shiftY;
  const sx = startBounds.width > 0 ? nextWidth / startBounds.width : 1;
  const sy = startBounds.height > 0 ? nextHeight / startBounds.height : 1;

  switch (el.type) {
    case "rect":
    case "ellipse":
    case "diamond":
    case "mosaic":
      return { ...el, x: nx, y: ny, width: nextWidth, height: nextHeight };
    case "text": {
      const scale = Math.max(0.25, (sx + sy) / 2);
      const nextFontSize = Math.max(10, Math.min(160, Math.round(el.textStyle.fontSize * scale)));
      return {
        ...el,
        x: nx,
        y: ny,
        width: nextWidth,
        height: nextHeight,
        textStyle: { ...el.textStyle, fontSize: nextFontSize },
      };
    }
    case "number": {
      const diameter = Math.max(16, Math.round((nextWidth + nextHeight) / 2));
      return {
        ...el,
        x: nx,
        y: ny,
        diameter,
        numberStyle: { ...el.numberStyle, size: diameter },
      };
    }
    case "line":
    case "arrow": {
      const points = el.points.map((pt) => ({
        x: (el.x + pt.x - startBounds.x) * sx,
        y: (el.y + pt.y - startBounds.y) * sy,
      }));
      return { ...el, x: nx, y: ny, points };
    }
    case "pen":
    case "highlight": {
      const points = (el as FreehandElement).points.map((pt) => ({
        ...pt,
        x: (el.x + pt.x - startBounds.x) * sx,
        y: (el.y + pt.y - startBounds.y) * sy,
      }));
      return { ...el, x: nx, y: ny, points };
    }
  }
}

export function intersectsRect(el: AnnotationElement, rect: SceneBounds): boolean {
  const b = elementBounds(el);
  return !(
    b.x + b.width < rect.x ||
    b.x > rect.x + rect.width ||
    b.y + b.height < rect.y ||
    b.y > rect.y + rect.height
  );
}

export function eraserHitsElement(
  el: AnnotationElement,
  from: ScenePoint,
  to: ScenePoint,
  radius = 8,
): boolean {
  // Sample along eraser stroke segment for reliable fast-sweep hits
  const dist = Math.hypot(to.x - from.x, to.y - from.y);
  const steps = Math.max(1, Math.ceil(dist / Math.max(radius, 4)));
  for (let i = 0; i <= steps; i++) {
    const t = i / steps;
    const pt = { x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t };
    if (hitTestElement(el, pt, radius)) return true;
  }
  return false;
}

/** Keeps a text box inside the visible screenshot bounds so edge clicks never clip text. */
export function clampTextOrigin(
  x: number,
  y: number,
  width: number,
  height: number,
  bounds: SceneBounds,
  padding = 4,
): ScenePoint {
  const minX = bounds.x + padding;
  const minY = bounds.y + padding;
  const maxX = Math.max(minX, bounds.x + bounds.width - width - padding);
  const maxY = Math.max(minY, bounds.y + bounds.height - height - padding);
  return {
    x: Math.max(minX, Math.min(maxX, x)),
    y: Math.max(minY, Math.min(maxY, y)),
  };
}

export interface SmartGuideLine {
  orientation: "vertical" | "horizontal";
  position: number;
  start: number;
  end: number;
}

/** Computes Figma/PS-style edge & center alignment snap and guide lines against sibling elements. */
export function computeSmartGuides(
  moving: SceneBounds,
  others: readonly AnnotationElement[],
  threshold = 5,
): { dx: number; dy: number; guides: SmartGuideLine[] } {
  if (!others.length) return { dx: 0, dy: 0, guides: [] };

  const mLeft = moving.x;
  const mCx = moving.x + moving.width / 2;
  const mRight = moving.x + moving.width;
  const mTop = moving.y;
  const mCy = moving.y + moving.height / 2;
  const mBottom = moving.y + moving.height;

  let bestDx = 0;
  let bestDistX = threshold + 0.001;
  let guideX: SmartGuideLine | null = null;

  let bestDy = 0;
  let bestDistY = threshold + 0.001;
  let guideY: SmartGuideLine | null = null;

  for (const el of others) {
    const b = elementBounds(el);
    const oXs = [b.x, b.x + b.width / 2, b.x + b.width];
    const mXs = [mLeft, mCx, mRight];
    for (const mx of mXs) {
      for (const ox of oXs) {
        const diff = ox - mx;
        const dist = Math.abs(diff);
        if (dist < bestDistX) {
          bestDistX = dist;
          bestDx = diff;
          guideX = {
            orientation: "vertical",
            position: ox,
            start: Math.min(mTop, b.y) - 12,
            end: Math.max(mBottom, b.y + b.height) + 12,
          };
        }
      }
    }

    const oYs = [b.y, b.y + b.height / 2, b.y + b.height];
    const mYs = [mTop, mCy, mBottom];
    for (const my of mYs) {
      for (const oy of oYs) {
        const diff = oy - my;
        const dist = Math.abs(diff);
        if (dist < bestDistY) {
          bestDistY = dist;
          bestDy = diff;
          guideY = {
            orientation: "horizontal",
            position: oy,
            start: Math.min(mLeft, b.x) - 12,
            end: Math.max(mRight, b.x + b.width) + 12,
          };
        }
      }
    }
  }

  const guides: SmartGuideLine[] = [];
  if (guideX) guides.push(guideX);
  if (guideY) guides.push(guideY);
  return { dx: bestDx, dy: bestDy, guides };
}

/** Snaps linear endpoint to 45° when Shift is held, or subtly magnets to 0°/90° within ±3°. */
export function snapLinearDelta(
  dx: number,
  dy: number,
  shiftKey: boolean,
  magnetDegrees = 3,
): ScenePoint {
  const len = Math.hypot(dx, dy);
  if (len < 1) return { x: dx, y: dy };
  const angle = Math.atan2(dy, dx);
  if (shiftKey) {
    const snapped = Math.round(angle / (Math.PI / 4)) * (Math.PI / 4);
    return { x: Math.cos(snapped) * len, y: Math.sin(snapped) * len };
  }
  const threshold = (magnetDegrees * Math.PI) / 180;
  const nearestRightAngle = Math.round(angle / (Math.PI / 2)) * (Math.PI / 2);
  if (Math.abs(angle - nearestRightAngle) <= threshold) {
    return { x: Math.cos(nearestRightAngle) * len, y: Math.sin(nearestRightAngle) * len };
  }
  return { x: dx, y: dy };
}

/** Hit-tests the subtle midpoint dot on a 2-point straight arrow so dragging it bends it into a curve. */
export function hitTestStraightArrowMidpoint(
  el: ArrowElement,
  point: ScenePoint,
  hitRadius = 10,
): boolean {
  if (el.arrowStyle !== "sharp" || el.points.length !== 2) return false;
  const mid = {
    x: el.x + (el.points[0].x + el.points[1].x) / 2,
    y: el.y + (el.points[0].y + el.points[1].y) / 2,
  };
  const center = elementCenter(el);
  const local = unrotatePoint(point, center, el.rotation);
  return Math.hypot(local.x - mid.x, local.y - mid.y) <= hitRadius;
}

const HANDLE_BASE_ANGLES: Record<Exclude<ResizeHandle, "rotate">, number> = {
  e: 0,
  se: 45,
  s: 90,
  sw: 135,
  w: 180,
  nw: 225,
  n: 270,
  ne: 315,
};

/** Returns an angle-matched CSS resize cursor accounting for element rotation. */
export function cursorForHandle(handle: ResizeHandle, rotation = 0): string {
  if (handle === "rotate") return "grab";
  const deg = (HANDLE_BASE_ANGLES[handle] + (rotation * 180) / Math.PI + 360) % 180;
  if (deg < 22.5 || deg >= 157.5) return "ew-resize";
  if (deg < 67.5) return "nwse-resize";
  if (deg < 112.5) return "ns-resize";
  return "nesw-resize";
}
