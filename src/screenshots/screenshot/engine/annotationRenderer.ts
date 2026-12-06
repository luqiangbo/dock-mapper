import rough from "roughjs";
import type { Options as RoughOptions, Drawable } from "roughjs/bin/core";
import getStroke from "perfect-freehand";
import type {
  AnnotationElement,
  ArrowElement,
  FrameElement,
  FreehandElement,
  LineElement,
  MosaicElement,
  NumberElement,
  SceneBounds,
  ScenePoint,
  TextElement,
} from "./annotationModel";
import {
  arrowPolyline,
  elementBounds,
  elementCenter,
  handlePositions,
  type SmartGuideLine,
} from "./annotationGeometry";
import type { Arrowhead, LineStyle, TextFont, TextStyle } from "../components/annotationTypes";
import { SYSTEM_FONTS } from "../components/systemFonts";
import { numberBadgeDesign } from "../components/numberBadgeDesign";
import { formatSequence } from "../components/numberSequence";
import { MosaicRenderer } from "../components/mosaicRenderer";

const FONT_MAP = new Map<string, string>(SYSTEM_FONTS.map((f) => [f.key, f.family]));

export function resolveCanvasFontFamily(font: TextFont): string {
  const mapped = FONT_MAP.get(font);
  if (mapped) return `"${mapped}", "Microsoft YaHei", sans-serif`;
  if (font === "mono" || font === "cascadia") return '"Consolas", "Cascadia Mono", monospace';
  if (font === "serif") return '"SimSun", Georgia, serif';
  if (font === "virgil" || font === "excalifont" || font === "comic-shanns") {
    return '"KaiTi", "Comic Sans MS", "Microsoft YaHei", cursive';
  }
  return `"${font}", "Microsoft YaHei", sans-serif`;
}

export function buildCanvasFont(style: TextStyle): string {
  const weight = style.bold ? "700" : "400";
  return `${weight} ${style.fontSize}px ${resolveCanvasFontFamily(style.font)}`;
}

export function textLineHeight(fontSize: number): number {
  return Math.round(fontSize * 1.35);
}

export function measureTextBlock(
  text: string,
  style: TextStyle,
  ctx?: CanvasRenderingContext2D | null,
): { width: number; height: number; lines: string[]; lineHeight: number } {
  const lines = (text || "").split("\n");
  const lh = textLineHeight(style.fontSize);
  let context = ctx;
  if (!context && typeof document !== "undefined") {
    const canvas = document.createElement("canvas");
    context = canvas.getContext("2d");
  }
  let maxWidth = Math.max(style.fontSize, 24);
  if (context) {
    context.save();
    context.font = buildCanvasFont(style);
    for (const line of lines) {
      const measured = context.measureText(line || " ").width;
      if (measured > maxWidth) maxWidth = measured;
    }
    context.restore();
  } else {
    for (const line of lines) {
      const est = Math.max(line.length * style.fontSize * 0.65, style.fontSize);
      if (est > maxWidth) maxWidth = est;
    }
  }
  const padX = style.strokeWidth > 0 ? style.strokeWidth * 2 : 0;
  return {
    width: Math.ceil(maxWidth + padX + 4),
    height: Math.max(lh, lines.length * lh),
    lines,
    lineHeight: lh,
  };
}

function colorLuminance(color: string): number {
  const hex = color.replace("#", "").trim();
  if (hex.length !== 6 && hex.length !== 3) return 0.5;
  const full =
    hex.length === 3
      ? hex
          .split("")
          .map((c) => c + c)
          .join("")
      : hex;
  const r = parseInt(full.slice(0, 2), 16) / 255;
  const g = parseInt(full.slice(2, 4), 16) / 255;
  const b = parseInt(full.slice(4, 6), 16) / 255;
  return 0.299 * r + 0.587 * g + 0.114 * b;
}

export function textBackdropColors(textColor: string): { background: string; border: string } {
  const light = colorLuminance(textColor) > 0.6;
  return light
    ? { background: "rgba(18, 22, 28, 0.72)", border: "rgba(255, 255, 255, 0.16)" }
    : { background: "rgba(255, 255, 255, 0.88)", border: "rgba(15, 23, 42, 0.14)" };
}

/** Picks a high-contrast outline color based on local screenshot background brightness. */
export function autoContrastOutlineColor(bgLuminance: number, textColor: string): string {
  const textLum = colorLuminance(textColor);
  if (bgLuminance < 0.48) {
    return textLum > 0.7 ? "#111827" : "#ffffff";
  }
  return textLum < 0.35 ? "#ffffff" : "#111827";
}

export function sampleCanvasLuminance(
  canvas: HTMLCanvasElement,
  localX: number,
  localY: number,
  radius = 12,
): number | null {
  try {
    const ctx = canvas.getContext("2d");
    if (!ctx || canvas.width <= 0 || canvas.height <= 0) return null;
    const x = Math.max(0, Math.min(canvas.width - 1, Math.round(localX - radius)));
    const y = Math.max(0, Math.min(canvas.height - 1, Math.round(localY - radius)));
    const w = Math.max(1, Math.min(canvas.width - x, radius * 2));
    const h = Math.max(1, Math.min(canvas.height - y, radius * 2));
    const data = ctx.getImageData(x, y, w, h).data;
    let total = 0;
    const count = data.length / 4;
    for (let i = 0; i < data.length; i += 4) {
      total += (0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]) / 255;
    }
    return count > 0 ? total / count : null;
  } catch {
    return null;
  }
}

function strokeDashFor(lineStyle: LineStyle, strokeWidth: number): number[] | undefined {
  if (lineStyle === "dashed") return [Math.max(8, strokeWidth * 3), Math.max(6, strokeWidth * 2)];
  if (lineStyle === "dotted") return [Math.max(1.5, strokeWidth * 0.6), Math.max(5, strokeWidth * 2)];
  return undefined;
}

function roughFillStyle(fillStyle: FrameElement["fillStyle"]): RoughOptions["fillStyle"] {
  if (fillStyle === "cross_hatch") return "cross-hatch";
  if (fillStyle === "hachure") return "hachure";
  if (fillStyle === "zigzag") return "zigzag";
  return "solid";
}

function roughParams(roughness: FrameElement["roughness"], strokeWidth: number) {
  if (roughness === 0) {
    return {
      roughness: 0,
      bowing: 0,
      maxRandomnessOffset: 0,
      disableMultiStroke: true,
      preserveVertices: true,
    };
  }
  if (roughness === 1) {
    return {
      roughness: 1.4,
      bowing: 1.8,
      maxRandomnessOffset: Math.max(2.5, strokeWidth * 0.45),
      disableMultiStroke: true,
      preserveVertices: true,
    };
  }
  // Single confident organic stroke: noticeable bowing + gentle hand wobble,
  // without roughjs's default double-pass extra stray line segments.
  return {
    roughness: 2.1,
    bowing: 2.8,
    maxRandomnessOffset: Math.max(4, strokeWidth * 0.7),
    disableMultiStroke: true,
    preserveVertices: true,
  };
}

function buildFrameOptions(el: FrameElement): RoughOptions {
  const hasFill = el.fillStyle !== "none" && el.fillColor !== "transparent";
  const dash = strokeDashFor(el.lineStyle, el.strokeWidth);
  const sketchy = roughParams(el.roughness, el.strokeWidth);
  return {
    seed: el.seed,
    roughness: sketchy.roughness,
    bowing: sketchy.bowing,
    maxRandomnessOffset: sketchy.maxRandomnessOffset,
    disableMultiStroke: sketchy.disableMultiStroke,
    preserveVertices: sketchy.preserveVertices,
    curveStepCount: 9,
    stroke: el.strokeColor,
    strokeWidth: el.strokeWidth,
    strokeLineDash: dash,
    fill: hasFill ? el.fillColor : undefined,
    fillStyle: hasFill ? roughFillStyle(el.fillStyle) : undefined,
    fillWeight: Math.max(1.2, el.strokeWidth * 0.65),
    hachureGap: Math.max(5, el.strokeWidth * 2.4),
  };
}

function roundedRectPath(x: number, y: number, w: number, h: number, r: number): string {
  const radius = Math.min(r, w / 2, h / 2);
  return [
    `M ${x + radius} ${y}`,
    `L ${x + w - radius} ${y}`,
    `Q ${x + w} ${y} ${x + w} ${y + radius}`,
    `L ${x + w} ${y + h - radius}`,
    `Q ${x + w} ${y + h} ${x + w - radius} ${y + h}`,
    `L ${x + radius} ${y + h}`,
    `Q ${x} ${y + h} ${x} ${y + h - radius}`,
    `L ${x} ${y + radius}`,
    `Q ${x} ${y} ${x + radius} ${y}`,
    "Z",
  ].join(" ");
}

const drawableCache = new Map<string, Drawable>();
const MAX_DRAWABLE_CACHE = 512;
const mosaicImageCache = new Map<string, HTMLImageElement>();
const parametricMosaicCache = new WeakMap<HTMLCanvasElement, Map<string, HTMLCanvasElement>>();
const MAX_PARAMETRIC_MOSAIC_CACHE = 64;
let sharedMosaicRenderer: MosaicRenderer | null = null;
const generator = rough.generator();

function cacheDrawable(key: string, drawable: Drawable): Drawable {
  drawableCache.set(key, drawable);
  if (drawableCache.size > MAX_DRAWABLE_CACHE) {
    const oldest = drawableCache.keys().next().value;
    if (oldest !== undefined) drawableCache.delete(oldest);
  }
  return drawable;
}

function getMosaicImage(dataURL: string, onLoad?: () => void): HTMLImageElement | null {
  let img = mosaicImageCache.get(dataURL);
  if (!img && typeof Image !== "undefined") {
    img = new Image();
    img.src = dataURL;
    if (onLoad) img.onload = onLoad;
    mosaicImageCache.set(dataURL, img);
    if (mosaicImageCache.size > 64) {
      const firstKey = mosaicImageCache.keys().next().value;
      if (firstKey) mosaicImageCache.delete(firstKey);
    }
  }
  return img && img.complete && img.naturalWidth > 0 ? img : null;
}

/**
 * Builds roughjs Drawables in element-local coordinates (0, 0) keyed by geometry+style,
 * so translating an element during drag gets a 100% cache hit with zero roughjs recomputation.
 */
function getOrBuildLocalDrawable(el: FrameElement | LineElement | ArrowElement): {
  drawable: Drawable;
  offsetX: number;
  offsetY: number;
} | null {
  if (el.type === "rect" || el.type === "ellipse" || el.type === "diamond") {
    const b = elementBounds(el);
    const w = Math.round(b.width * 10) / 10;
    const h = Math.round(b.height * 10) / 10;
    const key = `${el.type}|${el.seed}|${w}|${h}|${el.strokeColor}|${el.strokeWidth}|${el.lineStyle}|${el.fillStyle}|${el.fillColor}|${el.roughness}|${el.roundness}`;
    let drawable = drawableCache.get(key);
    if (!drawable) {
      const opts = buildFrameOptions(el);
      if (el.type === "rect") {
        if (el.roundness === "round" && b.width > 4 && b.height > 4) {
          const r = Math.min(20, Math.min(b.width, b.height) * 0.22);
          drawable = generator.path(roundedRectPath(0, 0, b.width, b.height, r), opts);
        } else {
          drawable = generator.rectangle(0, 0, b.width, b.height, opts);
        }
      } else if (el.type === "ellipse") {
        drawable = generator.ellipse(b.width / 2, b.height / 2, b.width, b.height, opts);
      } else {
        drawable = generator.polygon(
          [
            [b.width / 2, 0],
            [b.width, b.height / 2],
            [b.width / 2, b.height],
            [0, b.height / 2],
          ],
          opts,
        );
      }
      cacheDrawable(key, drawable);
    }
    return { drawable, offsetX: b.x, offsetY: b.y };
  }

  const linear = el as LineElement | ArrowElement;
  const pts: ScenePoint[] =
    linear.type === "arrow"
      ? arrowPolyline(linear).map((pt) => ({ x: pt.x - linear.x, y: pt.y - linear.y }))
      : linear.points;
  if (pts.length < 2) return null;

  const ptsKey = pts.map((p) => `${Math.round(p.x * 10)},${Math.round(p.y * 10)}`).join(";");
  const key = `${el.type}|${el.seed}|${ptsKey}|${el.strokeColor}|${el.strokeWidth}|${el.lineStyle}|${el.roughness}`;
  let drawable = drawableCache.get(key);
  if (!drawable) {
    const sketchy = roughParams(el.roughness, el.strokeWidth);
    const opts: RoughOptions = {
      seed: el.seed,
      roughness: sketchy.roughness,
      bowing: sketchy.bowing,
      maxRandomnessOffset: sketchy.maxRandomnessOffset,
      disableMultiStroke: sketchy.disableMultiStroke,
      stroke: el.strokeColor,
      strokeWidth: el.strokeWidth,
      strokeLineDash: strokeDashFor(el.lineStyle, el.strokeWidth),
      preserveVertices: true,
    };
    drawable =
      pts.length === 2
        ? generator.line(pts[0].x, pts[0].y, pts[1].x, pts[1].y, opts)
        : generator.linearPath(
            pts.map((p) => [p.x, p.y] as [number, number]),
            opts,
          );
    cacheDrawable(key, drawable);
  }
  return { drawable, offsetX: el.x, offsetY: el.y };
}

function drawArrowhead(
  ctx: CanvasRenderingContext2D,
  tip: ScenePoint,
  from: ScenePoint,
  head: Arrowhead,
  strokeWidth: number,
  color: string,
): void {
  if (head === "none") return;
  const angle = Math.atan2(tip.y - from.y, tip.x - from.x);
  const size = Math.max(12, strokeWidth * 3.8);

  ctx.save();
  ctx.translate(tip.x, tip.y);
  ctx.rotate(angle);
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = strokeWidth;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.setLineDash([]);

  if (head === "arrow") {
    const spread = Math.PI / 6.5;
    ctx.beginPath();
    ctx.moveTo(-size * Math.cos(spread), -size * Math.sin(spread));
    ctx.lineTo(0, 0);
    ctx.lineTo(-size * Math.cos(spread), size * Math.sin(spread));
    ctx.stroke();
  } else if (head === "triangle") {
    const spread = Math.PI / 6;
    ctx.beginPath();
    ctx.moveTo(0, 0);
    ctx.lineTo(-size * Math.cos(spread), -size * Math.sin(spread));
    ctx.lineTo(-size * Math.cos(spread), size * Math.sin(spread));
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
  } else if (head === "circle") {
    const r = Math.max(4, strokeWidth * 1.35);
    ctx.beginPath();
    ctx.arc(-r * 0.5, 0, r, 0, Math.PI * 2);
    ctx.fill();
  } else if (head === "bar") {
    const half = size * 0.52;
    ctx.beginPath();
    ctx.moveTo(0, -half);
    ctx.lineTo(0, half);
    ctx.stroke();
  }
  ctx.restore();
}

function drawFreehand(ctx: CanvasRenderingContext2D, el: FreehandElement): void {
  if (!el.points.length) return;
  const input = el.points.map((p) => [el.x + p.x, el.y + p.y, p.pressure ?? 0.5]);
  const outline = getStroke(input, {
    size: el.strokeWidth * (el.type === "highlight" ? 1.8 : 1.35),
    thinning: el.type === "pen" && el.pressure ? 0.55 : 0,
    smoothing: 0.55,
    streamline: 0.5,
    simulatePressure: el.type === "pen" && el.pressure,
    last: true,
  });
  if (!outline.length) return;

  ctx.save();
  ctx.fillStyle = el.strokeColor;
  ctx.beginPath();
  ctx.moveTo(outline[0][0], outline[0][1]);
  for (let i = 1; i < outline.length; i++) {
    const prev = outline[i - 1];
    const curr = outline[i];
    ctx.quadraticCurveTo(prev[0], prev[1], (prev[0] + curr[0]) / 2, (prev[1] + curr[1]) / 2);
  }
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}

function drawTextElement(ctx: CanvasRenderingContext2D, el: TextElement): void {
  if (!el.text) return;
  const { textStyle } = el;
  const measured = measureTextBlock(el.text, textStyle, ctx);
  const { lines, lineHeight } = measured;
  const width = Math.max(el.width, measured.width);
  const height = Math.max(el.height, measured.height);

  ctx.save();
  if (textStyle.backdrop) {
    const { background, border } = textBackdropColors(textStyle.color);
    const padX = 8;
    const padY = 4;
    const radius = Math.min(8, (height + padY * 2) * 0.28);
    ctx.fillStyle = background;
    ctx.strokeStyle = border;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.roundRect(el.x - padX, el.y - padY, width + padX * 2, height + padY * 2, radius);
    ctx.fill();
    ctx.stroke();
  }

  ctx.font = buildCanvasFont(textStyle);
  ctx.textBaseline = "middle";
  ctx.textAlign = textStyle.textAlign;
  ctx.lineJoin = "round";
  ctx.lineCap = "round";
  ctx.miterLimit = 2;

  const drawX =
    textStyle.textAlign === "center"
      ? el.x + width / 2
      : textStyle.textAlign === "right"
        ? el.x + width
        : el.x;

  for (let i = 0; i < lines.length; i++) {
    const cy = el.y + (i + 0.5) * lineHeight;
    if (textStyle.strokeWidth > 0) {
      ctx.strokeStyle = textStyle.strokeColor;
      ctx.lineWidth = Math.max(1.2, textStyle.strokeWidth * 1.4);
      ctx.strokeText(lines[i], drawX, cy);
    }
    ctx.fillStyle = textStyle.color;
    ctx.fillText(lines[i], drawX, cy);
  }
  ctx.restore();
}

function drawNumberElement(ctx: CanvasRenderingContext2D, el: NumberElement): void {
  const design = numberBadgeDesign(el.numberStyle, el.value);
  const label = formatSequence(el.value, el.numberStyle.format);
  const r = el.diameter / 2;
  const cx = el.x + r;
  const cy = el.y + r;

  ctx.save();
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.fillStyle = design.fill;
  ctx.fill();

  if (el.numberStyle.outline?.enabled && el.numberStyle.outline.width > 0) {
    ctx.strokeStyle = el.numberStyle.outline.color;
    ctx.lineWidth = Math.max(1.5, el.numberStyle.outline.width * 1.5);
    ctx.stroke();
  }

  const fontSize = Math.max(11, Math.round(el.diameter * (label.length > 2 ? 0.42 : 0.54)));
  ctx.font = `700 ${fontSize}px "Segoe UI", "Microsoft YaHei", sans-serif`;
  ctx.fillStyle = design.text;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(label, cx, cy + 0.5);
  ctx.restore();
}

function getParametricMosaicPatch(
  baseCanvas: HTMLCanvasElement,
  el: MosaicElement,
  originX: number,
  originY: number,
): HTMLCanvasElement | null {
  const x = Math.max(0, Math.min(baseCanvas.width - 1, Math.round(el.x - originX)));
  const y = Math.max(0, Math.min(baseCanvas.height - 1, Math.round(el.y - originY)));
  const right = Math.max(x + 1, Math.min(baseCanvas.width, Math.round(el.x + el.width - originX)));
  const bottom = Math.max(y + 1, Math.min(baseCanvas.height, Math.round(el.y + el.height - originY)));
  const width = right - x;
  const height = bottom - y;
  if (width <= 0 || height <= 0) return null;

  const strength = el.effect === "blur" ? el.blurRadius : el.blockSize;
  const key = `${x},${y},${width},${height},${el.effect},${strength}`;
  let map = parametricMosaicCache.get(baseCanvas);
  if (!map) {
    map = new Map();
    parametricMosaicCache.set(baseCanvas, map);
  }
  const hit = map.get(key);
  if (hit) {
    map.delete(key);
    map.set(key, hit);
    return hit;
  }

  try {
    if (!sharedMosaicRenderer) sharedMosaicRenderer = new MosaicRenderer();
    const rendered = sharedMosaicRenderer.render(
      baseCanvas,
      { x, y, width, height },
      el.effect,
      strength,
      1,
    );
    const snapshot = document.createElement("canvas");
    snapshot.width = rendered.width;
    snapshot.height = rendered.height;
    const snapCtx = snapshot.getContext("2d");
    if (!snapCtx) return null;
    snapCtx.drawImage(rendered, 0, 0);
    map.set(key, snapshot);
    while (map.size > MAX_PARAMETRIC_MOSAIC_CACHE) {
      const oldest = map.keys().next().value;
      if (!oldest) break;
      map.delete(oldest);
    }
    return snapshot;
  } catch {
    return null;
  }
}

function drawMosaicElement(
  ctx: CanvasRenderingContext2D,
  el: MosaicElement,
  onImageLoad?: () => void,
  baseCanvas?: HTMLCanvasElement | null,
  originX = 0,
  originY = 0,
): void {
  if (el.dataURL) {
    const img = getMosaicImage(el.dataURL, onImageLoad);
    if (!img) return;
    ctx.save();
    ctx.imageSmoothingEnabled = el.effect === "blur";
    ctx.drawImage(img, el.x, el.y, el.width, el.height);
    ctx.restore();
    return;
  }
  if (!baseCanvas) return;
  const patch = getParametricMosaicPatch(baseCanvas, el, originX, originY);
  if (!patch) return;
  ctx.save();
  ctx.imageSmoothingEnabled = el.effect === "blur";
  ctx.drawImage(patch, el.x, el.y, el.width, el.height);
  ctx.restore();
}

export function renderAnnotationElement(
  ctx: CanvasRenderingContext2D,
  rc: ReturnType<typeof rough.canvas>,
  el: AnnotationElement,
  onImageLoad?: () => void,
  baseCanvas?: HTMLCanvasElement | null,
  originX = 0,
  originY = 0,
): void {
  ctx.save();
  const alpha = Math.max(0, Math.min(1, el.opacity / 100));
  ctx.globalAlpha = alpha;

  if (el.rotation) {
    const c = elementCenter(el);
    ctx.translate(c.x, c.y);
    ctx.rotate(el.rotation);
    ctx.translate(-c.x, -c.y);
  }

  switch (el.type) {
    case "rect":
    case "ellipse":
    case "diamond":
    case "line": {
      const built = getOrBuildLocalDrawable(el);
      if (built) {
        ctx.save();
        ctx.translate(built.offsetX, built.offsetY);
        rc.draw(built.drawable);
        ctx.restore();
      }
      break;
    }
    case "arrow": {
      const built = getOrBuildLocalDrawable(el);
      if (built) {
        ctx.save();
        ctx.translate(built.offsetX, built.offsetY);
        rc.draw(built.drawable);
        ctx.restore();
      }
      const pts = arrowPolyline(el);
      if (pts.length >= 2) {
        drawArrowhead(ctx, pts[0], pts[1], el.startArrowhead, el.strokeWidth, el.strokeColor);
        drawArrowhead(
          ctx,
          pts[pts.length - 1],
          pts[pts.length - 2],
          el.endArrowhead,
          el.strokeWidth,
          el.strokeColor,
        );
      }
      break;
    }
    case "pen":
    case "highlight":
      drawFreehand(ctx, el);
      break;
    case "text":
      drawTextElement(ctx, el);
      break;
    case "mosaic":
      drawMosaicElement(ctx, el, onImageLoad, baseCanvas, originX, originY);
      break;
    case "number":
      drawNumberElement(ctx, el);
      break;
  }

  ctx.restore();
}

export function renderAnnotationsToCanvas(
  canvas: HTMLCanvasElement,
  elements: readonly AnnotationElement[],
  originX: number,
  originY: number,
  hiddenTextId?: string | null,
  onImageLoad?: () => void,
  excludeIds?: ReadonlySet<string> | null,
  baseCanvas?: HTMLCanvasElement | null,
): void {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.save();
  ctx.translate(-originX, -originY);
  const rc = rough.canvas(canvas);
  for (const el of elements) {
    if (el.id === hiddenTextId || excludeIds?.has(el.id)) continue;
    renderAnnotationElement(ctx, rc, el, onImageLoad, baseCanvas, originX, originY);
  }
  ctx.restore();
}

export function renderSelectionOverlay(
  canvas: HTMLCanvasElement,
  options: {
    originX: number;
    originY: number;
    scale: number;
    selected: readonly AnnotationElement[];
    activeElements?: readonly AnnotationElement[];
    baseCanvas?: HTMLCanvasElement | null;
    draftElement?: AnnotationElement | null;
    draftMosaic?: { rect: SceneBounds; canvas: HTMLCanvasElement; smooth: boolean } | null;
    marquee?: SceneBounds | null;
    eraserTrail?: readonly ScenePoint[];
    smartGuides?: readonly SmartGuideLine[];
  },
): void {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  const {
    originX,
    originY,
    scale,
    selected,
    activeElements,
    draftElement,
    draftMosaic,
    marquee,
    eraserTrail,
    smartGuides,
  } = options;

  ctx.save();
  ctx.translate(-originX, -originY);

  if (draftMosaic) {
    ctx.save();
    ctx.imageSmoothingEnabled = draftMosaic.smooth;
    ctx.drawImage(
      draftMosaic.canvas,
      draftMosaic.rect.x,
      draftMosaic.rect.y,
      draftMosaic.rect.width,
      draftMosaic.rect.height,
    );
    ctx.restore();
  }

  if (activeElements && activeElements.length > 0) {
    const rc = rough.canvas(canvas);
    for (const el of activeElements) {
      renderAnnotationElement(ctx, rc, el, undefined, options.baseCanvas, originX, originY);
    }
  }

  if (draftElement) {
    const rc = rough.canvas(canvas);
    renderAnnotationElement(ctx, rc, draftElement);
  }

  const inv = 1 / Math.max(scale, 0.25);

  if (smartGuides && smartGuides.length > 0) {
    ctx.save();
    ctx.strokeStyle = "#ec4899";
    ctx.lineWidth = 1.2 * inv;
    ctx.setLineDash([4 * inv, 3 * inv]);
    for (const guide of smartGuides) {
      ctx.beginPath();
      if (guide.orientation === "vertical") {
        ctx.moveTo(guide.position, guide.start);
        ctx.lineTo(guide.position, guide.end);
      } else {
        ctx.moveTo(guide.start, guide.position);
        ctx.lineTo(guide.end, guide.position);
      }
      ctx.stroke();
    }
    ctx.restore();
  }

  // Draw selection chrome
  if (selected.length === 1) {
    const el = selected[0];
    if (el.type === "line" || el.type === "arrow") {
      // PS-style clean endpoint/control handles ONLY — no bounding box around lines/arrows
      const center = elementCenter(el);
      const r = 5.5 * inv;
      const toWorld = (abs: ScenePoint) =>
        el.rotation
          ? {
              x:
                center.x +
                (abs.x - center.x) * Math.cos(el.rotation) -
                (abs.y - center.y) * Math.sin(el.rotation),
              y:
                center.y +
                (abs.x - center.x) * Math.sin(el.rotation) +
                (abs.y - center.y) * Math.cos(el.rotation),
            }
          : abs;

      const worldPts = el.points.map((pt) => toWorld({ x: el.x + pt.x, y: el.y + pt.y }));

      // Subtle tangent guide for 3-point curved arrows
      if (el.type === "arrow" && el.arrowStyle === "round" && worldPts.length === 3) {
        ctx.save();
        ctx.strokeStyle = "rgba(59, 130, 246, 0.5)";
        ctx.lineWidth = 1.2 * inv;
        ctx.setLineDash([4 * inv, 4 * inv]);
        ctx.beginPath();
        ctx.moveTo(worldPts[0].x, worldPts[0].y);
        ctx.lineTo(worldPts[1].x, worldPts[1].y);
        ctx.lineTo(worldPts[2].x, worldPts[2].y);
        ctx.stroke();
        ctx.restore();
      }

      worldPts.forEach((world, idx) => {
        const isControl =
          el.type === "arrow" && el.arrowStyle === "round" && worldPts.length === 3 && idx === 1;
        ctx.save();
        ctx.fillStyle = isControl ? "#3b82f6" : "#ffffff";
        ctx.strokeStyle = isControl ? "#ffffff" : "#3b82f6";
        ctx.lineWidth = 1.75 * inv;
        ctx.beginPath();
        ctx.arc(world.x, world.y, isControl ? r * 0.9 : r, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();
        ctx.restore();
      });

      // Subtle midpoint handle on 2-point straight arrows: drag to bend into a curve
      if (el.type === "arrow" && el.arrowStyle === "sharp" && worldPts.length === 2) {
        const midX = (worldPts[0].x + worldPts[1].x) / 2;
        const midY = (worldPts[0].y + worldPts[1].y) / 2;
        ctx.save();
        ctx.fillStyle = "rgba(59, 130, 246, 0.28)";
        ctx.strokeStyle = "rgba(59, 130, 246, 0.85)";
        ctx.lineWidth = 1.25 * inv;
        ctx.beginPath();
        ctx.arc(midX, midY, r * 0.72, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();
        ctx.restore();
      }
    } else {
      const b = elementBounds(el);
      const pad = 4 * inv;
      const box: SceneBounds = {
        x: b.x - pad,
        y: b.y - pad,
        width: b.width + pad * 2,
        height: b.height + pad * 2,
      };

      ctx.save();
      ctx.strokeStyle = "#3b82f6";
      ctx.lineWidth = 1.5 * inv;
      ctx.setLineDash([]);
      if (el.rotation) {
        const c = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
        ctx.translate(c.x, c.y);
        ctx.rotate(el.rotation);
        ctx.translate(-c.x, -c.y);
      }
      ctx.strokeRect(box.x, box.y, box.width, box.height);
      ctx.restore();

      const rotateOffset = 22 * inv;
      const positions = handlePositions(box, el.rotation, rotateOffset);
      // Stem to rotation handle
      ctx.save();
      ctx.strokeStyle = "#3b82f6";
      ctx.lineWidth = 1.5 * inv;
      ctx.beginPath();
      ctx.moveTo(positions.n.x, positions.n.y);
      ctx.lineTo(positions.rotate.x, positions.rotate.y);
      ctx.stroke();
      ctx.restore();

      const size = 8 * inv;
      for (const key of ["nw", "n", "ne", "e", "se", "s", "sw", "w"] as const) {
        const pos = positions[key];
        ctx.save();
        ctx.fillStyle = "#ffffff";
        ctx.strokeStyle = "#3b82f6";
        ctx.lineWidth = 1.5 * inv;
        ctx.fillRect(pos.x - size / 2, pos.y - size / 2, size, size);
        ctx.strokeRect(pos.x - size / 2, pos.y - size / 2, size, size);
        ctx.restore();
      }

      // Rotation knob
      ctx.save();
      ctx.fillStyle = "#ffffff";
      ctx.strokeStyle = "#3b82f6";
      ctx.lineWidth = 1.5 * inv;
      ctx.beginPath();
      ctx.arc(positions.rotate.x, positions.rotate.y, 5 * inv, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
      ctx.restore();
    }
  } else if (selected.length > 1) {
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const el of selected) {
      const b = elementBounds(el);
      if (b.x < minX) minX = b.x;
      if (b.y < minY) minY = b.y;
      if (b.x + b.width > maxX) maxX = b.x + b.width;
      if (b.y + b.height > maxY) maxY = b.y + b.height;
    }
    ctx.save();
    ctx.strokeStyle = "#3b82f6";
    ctx.lineWidth = 1.5 * inv;
    ctx.setLineDash([5 * inv, 4 * inv]);
    ctx.strokeRect(minX - 4 * inv, minY - 4 * inv, maxX - minX + 8 * inv, maxY - minY + 8 * inv);
    ctx.restore();
  }

  if (marquee && marquee.width > 1 && marquee.height > 1) {
    ctx.save();
    ctx.fillStyle = "rgba(59, 130, 246, 0.12)";
    ctx.strokeStyle = "#3b82f6";
    ctx.lineWidth = 1.25 * inv;
    ctx.fillRect(marquee.x, marquee.y, marquee.width, marquee.height);
    ctx.strokeRect(marquee.x, marquee.y, marquee.width, marquee.height);
    ctx.restore();
  }

  if (eraserTrail && eraserTrail.length > 1) {
    ctx.save();
    ctx.strokeStyle = "rgba(239, 68, 68, 0.65)";
    ctx.lineWidth = 10 * inv;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.beginPath();
    ctx.moveTo(eraserTrail[0].x, eraserTrail[0].y);
    for (let i = 1; i < eraserTrail.length; i++) {
      ctx.lineTo(eraserTrail[i].x, eraserTrail[i].y);
    }
    ctx.stroke();
    ctx.restore();
  }

  ctx.restore();
}

export async function exportAnnotatedPng(
  baseCanvas: HTMLCanvasElement,
  elements: readonly AnnotationElement[],
  originX: number,
  originY: number,
): Promise<Uint8Array> {
  // Fast path: skip offscreen allocation & full-frame blit when there are no annotations
  if (elements.length === 0) {
    const blob = await new Promise<Blob>((resolve, reject) =>
      baseCanvas.toBlob(
        (value) => (value ? resolve(value) : reject(new Error("截图导出失败"))),
        "image/png",
      ),
    );
    return new Uint8Array(await blob.arrayBuffer());
  }

  // Ensure any legacy mosaic dataURL images are loaded before compositing
  const mosaicUrls = elements
    .filter((el): el is MosaicElement => el.type === "mosaic" && Boolean(el.dataURL))
    .map((el) => el.dataURL!);
  await Promise.all(
    mosaicUrls.map(
      (url) =>
        new Promise<void>((resolve) => {
          const existing = mosaicImageCache.get(url);
          if (existing?.complete && existing.naturalWidth > 0) {
            resolve();
            return;
          }
          const img = existing ?? new Image();
          img.onload = () => resolve();
          img.onerror = () => resolve();
          if (!existing) {
            img.src = url;
            mosaicImageCache.set(url, img);
          }
        }),
    ),
  );

  const output = document.createElement("canvas");
  output.width = baseCanvas.width;
  output.height = baseCanvas.height;
  const ctx = output.getContext("2d");
  if (!ctx) throw new Error("标注导出画布不可用");

  ctx.drawImage(baseCanvas, 0, 0);
  ctx.save();
  ctx.translate(-originX, -originY);
  const rc = rough.canvas(output);
  for (const el of elements) {
    renderAnnotationElement(ctx, rc, el, undefined, baseCanvas, originX, originY);
  }
  ctx.restore();

  const blob = await new Promise<Blob>((resolve, reject) =>
    output.toBlob(
      (value) => (value ? resolve(value) : reject(new Error("截图导出失败"))),
      "image/png",
    ),
  );
  return new Uint8Array(await blob.arrayBuffer());
}
