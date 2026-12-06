import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { usePageActive } from "./PageActivity";
import { useTheme } from "../ThemeContext";
import { resolveThemePalette } from "../themePalette";
import { formatSpeed } from "../utils/format";
import type { DashboardSample } from "./dashboardTelemetry";
import {
  buildSeriesSegments,
  computeYAxisMax,
  findNearestSampleIndex,
  formatChartTime,
  type SampleKey,
} from "./metricTrendGeometry";
import styles from "./components.module.scss";

interface SeriesDefinition {
  key: SampleKey;
  name: string;
  color: string;
}

const Y_STEPS = 4;
const PLOT_TOP = 38;
const PLOT_RIGHT = 14;
const PLOT_BOTTOM = 26;

/**
 * Fritsch-Carlson monotone cubic Hermite spline (same family as D3 curveMonotoneX):
 * produces silky-smooth area waves with zero overshoot below zero or above spikes.
 */
function traceMonotoneSpline(
  ctx: CanvasRenderingContext2D,
  points: readonly { x: number; y: number }[],
) {
  const n = points.length;
  if (n === 0) return;
  ctx.moveTo(points[0].x, points[0].y);
  if (n === 1) return;
  if (n === 2) {
    ctx.lineTo(points[1].x, points[1].y);
    return;
  }

  const dx = new Float64Array(n - 1);
  const dy = new Float64Array(n - 1);
  const slopes = new Float64Array(n - 1);
  for (let i = 0; i < n - 1; i++) {
    dx[i] = Math.max(1e-6, points[i + 1].x - points[i].x);
    dy[i] = points[i + 1].y - points[i].y;
    slopes[i] = dy[i] / dx[i];
  }

  const tangents = new Float64Array(n);
  tangents[0] = slopes[0];
  tangents[n - 1] = slopes[n - 2];
  for (let i = 1; i < n - 1; i++) {
    if (slopes[i - 1] * slopes[i] <= 0) {
      tangents[i] = 0;
    } else {
      const w1 = dx[i - 1] + 2 * dx[i];
      const w2 = 2 * dx[i - 1] + dx[i];
      tangents[i] = (w1 + w2) / (w1 / slopes[i - 1] + w2 / slopes[i]);
    }
  }

  for (let i = 0; i < n - 1; i++) {
    if (Math.abs(slopes[i]) < 1e-9) {
      tangents[i] = 0;
      tangents[i + 1] = 0;
      continue;
    }
    const a = tangents[i] / slopes[i];
    const b = tangents[i + 1] / slopes[i];
    const norm = a * a + b * b;
    if (norm > 9) {
      const scale = 3 / Math.sqrt(norm);
      tangents[i] = scale * a * slopes[i];
      tangents[i + 1] = scale * b * slopes[i];
    }
  }

  for (let i = 0; i < n - 1; i++) {
    const h = dx[i] / 3;
    const p1 = points[i];
    const p2 = points[i + 1];
    ctx.bezierCurveTo(
      p1.x + h,
      p1.y + tangents[i] * h,
      p2.x - h,
      p2.y - tangents[i + 1] * h,
      p2.x,
      p2.y,
    );
  }
}

function drawGlowingDot(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  color: string,
  ringColor: string,
  radius: number,
  haloRadius: number,
) {
  ctx.save();
  // Soft outer halo
  ctx.beginPath();
  ctx.arc(cx, cy, haloRadius, 0, Math.PI * 2);
  ctx.fillStyle = hexWithAlpha(color, 0.22);
  ctx.fill();

  // Crisp inner point with surface ring
  ctx.beginPath();
  ctx.arc(cx, cy, radius, 0, Math.PI * 2);
  ctx.fillStyle = color;
  ctx.strokeStyle = ringColor;
  ctx.lineWidth = 1.75;
  ctx.fill();
  ctx.stroke();
  ctx.restore();
}

function hexWithAlpha(hex: string, alpha: number): string {
  const clean = hex.replace("#", "").trim();
  if (clean.length === 6) {
    const r = parseInt(clean.slice(0, 2), 16);
    const g = parseInt(clean.slice(2, 4), 16);
    const b = parseInt(clean.slice(4, 6), 16);
    return `rgba(${r}, ${g}, ${b}, ${alpha})`;
  }
  return hex;
}

function formatMetricValue(value: number | null | undefined, percent: boolean): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return percent ? `${value.toFixed(1)}%` : formatSpeed(value);
}

function MetricTrendChart({
  title,
  samples,
  series,
  percent = false,
}: {
  title: string;
  samples: DashboardSample[];
  series: SeriesDefinition[];
  percent?: boolean;
}) {
  const active = usePageActive();
  const containerRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const rafRef = useRef<number | null>(null);
  const { preset, resolved } = useTheme();

  const [size, setSize] = useState({ width: 0, height: 236 });
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);
  const [hiddenKeys, setHiddenKeys] = useState<ReadonlySet<SampleKey>>(() => new Set());

  useEffect(() => {
    if (!active) return;
    const container = containerRef.current;
    if (!container) return;
    const sync = () => {
      const nextWidth = Math.round(container.clientWidth);
      const nextHeight = Math.round(container.clientHeight) || 236;
      setSize((prev) =>
        prev.width === nextWidth && prev.height === nextHeight
          ? prev
          : { width: nextWidth, height: nextHeight },
      );
    };
    sync();
    const observer = new ResizeObserver(sync);
    observer.observe(container);
    return () => observer.disconnect();
  }, [active]);

  const palette = useMemo(() => resolveThemePalette(preset, resolved), [preset, resolved]);
  const textColor = palette["text-secondary"];
  const primaryText = palette["text-primary"];
  const lineColor = palette["glass-border"];
  const surfaceBg = palette["surface-base"];

  const visibleSeries = useMemo(
    () => series.filter((item) => !hiddenKeys.has(item.key)),
    [series, hiddenKeys],
  );

  const toggleSeries = useCallback((key: SampleKey) => {
    setHiddenKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }, []);

  const latestSample = samples.length > 0 ? samples[samples.length - 1] : null;

  const layout = useMemo(() => {
    const width = Math.max(240, size.width);
    const height = Math.max(148, size.height);
    const plotLeft = percent ? 42 : 66;
    const plotWidth = Math.max(40, width - plotLeft - PLOT_RIGHT);
    const plotHeight = Math.max(40, height - PLOT_TOP - PLOT_BOTTOM);
    const baselineY = PLOT_TOP + plotHeight;

    let maxVal = 0;
    if (!percent) {
      for (const sample of samples) {
        for (const item of visibleSeries) {
          const v = sample[item.key];
          if (v !== null && v !== undefined && Number.isFinite(v) && v > maxVal) {
            maxVal = v;
          }
        }
      }
    }
    const yMax = computeYAxisMax(maxVal, percent, Y_STEPS);
    const minTs = samples[0]?.timestamp ?? 0;
    const maxTs = samples[samples.length - 1]?.timestamp ?? minTs + 1;
    const showSeconds = maxTs - minTs < 30 * 60 * 1000;

    const yTicks = Array.from({ length: Y_STEPS + 1 }, (_, i) => {
      const value = (yMax / Y_STEPS) * i;
      const y = baselineY - (i / Y_STEPS) * plotHeight;
      return {
        value,
        y,
        label: percent ? `${Math.round(value)}%` : formatSpeed(value),
      };
    });

    const xTickCount = Math.max(2, Math.min(6, Math.floor(plotWidth / 96)));
    const xTicks =
      samples.length === 0
        ? []
        : Array.from({ length: xTickCount }, (_, i) => {
            const ratio = xTickCount === 1 ? 0.5 : i / (xTickCount - 1);
            const ts = minTs + (maxTs - minTs) * ratio;
            return {
              x: plotLeft + ratio * plotWidth,
              label: formatChartTime(ts, showSeconds),
              align:
                i === 0
                  ? ("left" as const)
                  : i === xTickCount - 1
                    ? ("right" as const)
                    : ("center" as const),
            };
          });

    const renderedSeries = visibleSeries.map((item) => ({
      ...item,
      segments: buildSeriesSegments(
        samples,
        item.key,
        minTs,
        maxTs,
        yMax,
        plotLeft,
        PLOT_TOP,
        plotWidth,
        plotHeight,
      ),
    }));

    return {
      width,
      height,
      plotLeft,
      plotWidth,
      plotHeight,
      baselineY,
      yMax,
      minTs,
      maxTs,
      yTicks,
      xTicks,
      renderedSeries,
    };
  }, [percent, samples, size.height, size.width, visibleSeries]);

  const hoveredSample =
    hoverIndex !== null && hoverIndex >= 0 && hoverIndex < samples.length
      ? samples[hoverIndex]
      : null;

  const hoverX = useMemo(() => {
    if (!hoveredSample) return null;
    const ratio =
      samples.length <= 1
        ? 0.5
        : (hoveredSample.timestamp - layout.minTs) / Math.max(1, layout.maxTs - layout.minTs);
    return layout.plotLeft + Math.max(0, Math.min(1, ratio)) * layout.plotWidth;
  }, [hoveredSample, layout.maxTs, layout.minTs, layout.plotLeft, layout.plotWidth, samples.length]);

  // Direct rAF HiDPI Canvas rendering with monotone area waves, ambient glow & live endpoints
  useEffect(() => {
    if (size.width <= 0) return;
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const canvas = canvasRef.current;
      if (!canvas) return;
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const targetW = Math.round(layout.width * dpr);
      const targetH = Math.round(layout.height * dpr);
      if (canvas.width !== targetW || canvas.height !== targetH) {
        canvas.width = targetW;
        canvas.height = targetH;
      }
      const ctx = canvas.getContext("2d");
      if (!ctx) return;

      const isDark = resolved === "dark";
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, layout.width, layout.height);

      // Minimal hairline horizontal guides + Y labels
      ctx.font = '11px "Segoe UI", "Microsoft YaHei", sans-serif';
      ctx.textBaseline = "middle";
      layout.yTicks.forEach((tick, idx) => {
        const y = Math.round(tick.y) + 0.5;
        ctx.save();
        ctx.strokeStyle = isDark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
        if (idx === 0) {
          ctx.strokeStyle = isDark ? "rgba(255, 255, 255, 0.14)" : "rgba(15, 23, 42, 0.15)";
        }
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(layout.plotLeft, y);
        ctx.lineTo(layout.plotLeft + layout.plotWidth, y);
        ctx.stroke();
        ctx.restore();

        ctx.save();
        ctx.fillStyle = textColor;
        ctx.globalAlpha = 0.78;
        ctx.textAlign = "right";
        ctx.fillText(tick.label, layout.plotLeft - 8, tick.y);
        ctx.restore();
      });

      // X-axis time labels
      ctx.save();
      ctx.fillStyle = textColor;
      ctx.globalAlpha = 0.72;
      ctx.textBaseline = "top";
      for (const tick of layout.xTicks) {
        ctx.textAlign = tick.align;
        ctx.fillText(tick.label, tick.x, layout.baselineY + 8);
      }
      ctx.restore();

      // Clip series area fills inside plot bounds so waves never bleed past baseline
      ctx.save();
      ctx.beginPath();
      ctx.rect(
        layout.plotLeft - 2,
        PLOT_TOP - 6,
        layout.plotWidth + 4,
        layout.plotHeight + 8,
      );
      ctx.clip();

      // Pass 1: Layered soft gradient area washes (drawn back-to-front before strokes)
      for (const item of layout.renderedSeries) {
        const grad = ctx.createLinearGradient(0, PLOT_TOP, 0, layout.baselineY);
        grad.addColorStop(0, hexWithAlpha(item.color, isDark ? 0.32 : 0.22));
        grad.addColorStop(0.55, hexWithAlpha(item.color, isDark ? 0.12 : 0.08));
        grad.addColorStop(1, hexWithAlpha(item.color, 0));

        for (const seg of item.segments) {
          if (seg.length < 2) continue;
          ctx.save();
          ctx.beginPath();
          traceMonotoneSpline(ctx, seg);
          ctx.lineTo(seg[seg.length - 1].x, layout.baselineY);
          ctx.lineTo(seg[0].x, layout.baselineY);
          ctx.closePath();
          ctx.fillStyle = grad;
          ctx.fill();
          ctx.restore();
        }
      }

      // Pass 2: Smooth solid glowing spline strokes
      for (const item of layout.renderedSeries) {
        for (const seg of item.segments) {
          if (seg.length === 1) {
            drawGlowingDot(ctx, seg[0].x, seg[0].y, item.color, surfaceBg, 3.2, 6.5);
            continue;
          }
          ctx.save();
          ctx.beginPath();
          traceMonotoneSpline(ctx, seg);
          ctx.strokeStyle = item.color;
          ctx.lineWidth = 2.25;
          ctx.lineCap = "round";
          ctx.lineJoin = "round";
          ctx.shadowColor = hexWithAlpha(item.color, isDark ? 0.45 : 0.22);
          ctx.shadowBlur = isDark ? 8 : 4;
          ctx.stroke();
          ctx.restore();
        }
      }
      ctx.restore();

      // Pass 3: Live glowing endpoint dots when not hovering
      if (!hoveredSample) {
        for (const item of layout.renderedSeries) {
          const lastSeg = item.segments[item.segments.length - 1];
          const lastPt = lastSeg?.[lastSeg.length - 1];
          if (lastPt) {
            drawGlowingDot(ctx, lastPt.x, lastPt.y, item.color, surfaceBg, 3.25, 7);
          }
        }
      }

      // Pass 4: Hover vertical gradient guide & active glowing markers
      if (hoveredSample && hoverX !== null) {
        ctx.save();
        const guideGrad = ctx.createLinearGradient(0, PLOT_TOP, 0, layout.baselineY);
        const guideBase = isDark ? "255, 255, 255" : "15, 23, 42";
        guideGrad.addColorStop(0, `rgba(${guideBase}, 0.04)`);
        guideGrad.addColorStop(0.2, `rgba(${guideBase}, 0.28)`);
        guideGrad.addColorStop(0.85, `rgba(${guideBase}, 0.28)`);
        guideGrad.addColorStop(1, `rgba(${guideBase}, 0.04)`);
        ctx.strokeStyle = guideGrad;
        ctx.lineWidth = 1.25;
        ctx.beginPath();
        ctx.moveTo(Math.round(hoverX) + 0.5, PLOT_TOP);
        ctx.lineTo(Math.round(hoverX) + 0.5, layout.baselineY);
        ctx.stroke();
        ctx.restore();

        for (const item of visibleSeries) {
          const raw = hoveredSample[item.key];
          if (raw === null || raw === undefined || !Number.isFinite(raw)) continue;
          const clamped = Math.max(0, Math.min(layout.yMax, raw));
          const cy = PLOT_TOP + (1 - clamped / Math.max(1e-6, layout.yMax)) * layout.plotHeight;
          drawGlowingDot(ctx, hoverX, cy, item.color, surfaceBg, 4.25, 8.5);
        }
      }

      ctx.restore();
    });
    return () => {
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [
    size.width,
    layout,
    series,
    visibleSeries,
    hoveredSample,
    hoverX,
    lineColor,
    textColor,
    surfaceBg,
    resolved,
  ]);

  const handlePointerMove = useCallback(
    (event: React.PointerEvent<HTMLCanvasElement>) => {
      if (samples.length === 0) return;
      const rect = event.currentTarget.getBoundingClientRect();
      const localX = event.clientX - rect.left;
      if (localX < layout.plotLeft - 8 || localX > layout.plotLeft + layout.plotWidth + 8) {
        setHoverIndex(null);
        return;
      }
      const ratio = Math.max(0, Math.min(1, (localX - layout.plotLeft) / layout.plotWidth));
      const targetTs = layout.minTs + ratio * Math.max(1, layout.maxTs - layout.minTs);
      setHoverIndex(findNearestSampleIndex(samples, targetTs));
    },
    [layout.maxTs, layout.minTs, layout.plotLeft, layout.plotWidth, samples],
  );

  const handlePointerLeave = useCallback(() => setHoverIndex(null), []);
  const tooltipFlipLeft = hoverX !== null && hoverX > layout.plotLeft + layout.plotWidth * 0.62;
  const isDark = resolved === "dark";

  return (
    <div
      ref={containerRef}
      className={styles.trendChart}
      role="img"
      aria-label={`${title}趋势面积图`}
      style={{ position: "relative", userSelect: "none" }}
    >
      {/* Top-right modern pill-chip legend with live values */}
      <div
        style={{
          position: "absolute",
          top: 2,
          right: 4,
          display: "flex",
          alignItems: "center",
          gap: 8,
          zIndex: 2,
        }}
      >
        {series.map((item) => {
          const hidden = hiddenKeys.has(item.key);
          const liveValue = formatMetricValue(latestSample?.[item.key], percent);
          return (
            <button
              key={item.key}
              type="button"
              onClick={() => toggleSeries(item.key)}
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
                padding: "3px 9px",
                borderRadius: 999,
                border: `1px solid ${
                  hidden
                    ? "transparent"
                    : hexWithAlpha(item.color, isDark ? 0.32 : 0.28)
                }`,
                background: hidden
                  ? "transparent"
                  : hexWithAlpha(item.color, isDark ? 0.12 : 0.08),
                color: primaryText,
                fontSize: 11.5,
                fontWeight: 500,
                lineHeight: 1.35,
                cursor: "pointer",
                opacity: hidden ? 0.36 : 1,
                transition: "opacity 150ms ease, background 150ms ease, border-color 150ms ease",
              }}
            >
              <span
                style={{
                  width: 7,
                  height: 7,
                  borderRadius: 999,
                  background: item.color,
                  boxShadow: hidden ? "none" : `0 0 6px ${hexWithAlpha(item.color, 0.7)}`,
                  flexShrink: 0,
                }}
              />
              <span style={{ color: textColor }}>{item.name}</span>
              <span
                style={{
                  fontVariantNumeric: "tabular-nums",
                  fontWeight: 600,
                  color: primaryText,
                }}
              >
                {liveValue}
              </span>
            </button>
          );
        })}
      </div>

      {size.width > 0 && (
        <canvas
          ref={canvasRef}
          style={{
            display: "block",
            width: layout.width,
            height: layout.height,
          }}
          onPointerMove={handlePointerMove}
          onPointerLeave={handlePointerLeave}
        />
      )}

      {/* Floating frosted-glass tooltip */}
      {hoveredSample && hoverX !== null && visibleSeries.length > 0 && (
        <div
          style={{
            position: "absolute",
            top: PLOT_TOP + 6,
            left: tooltipFlipLeft ? undefined : Math.min(layout.width - 168, hoverX + 12),
            right: tooltipFlipLeft ? Math.max(8, layout.width - hoverX + 12) : undefined,
            minWidth: 146,
            padding: "9px 12px",
            borderRadius: "var(--radius-card, 10px)",
            border: `1px solid ${isDark ? "rgba(255, 255, 255, 0.12)" : "rgba(15, 23, 42, 0.1)"}`,
            background: isDark ? "rgba(24, 27, 34, 0.84)" : "rgba(255, 255, 255, 0.88)",
            backdropFilter: "blur(12px)",
            WebkitBackdropFilter: "blur(12px)",
            boxShadow: isDark
              ? "0 8px 24px rgba(0, 0, 0, 0.36)"
              : "0 8px 24px rgba(15, 23, 42, 0.12)",
            color: primaryText,
            fontSize: 12,
            pointerEvents: "none",
            zIndex: 3,
          }}
        >
          <div
            style={{
              fontSize: 11,
              color: textColor,
              paddingBottom: 5,
              borderBottom: `1px solid ${isDark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)"}`,
              fontVariantNumeric: "tabular-nums",
            }}
          >
            {formatChartTime(hoveredSample.timestamp, true)}
          </div>
          {visibleSeries.map((item) => {
            const formatted = formatMetricValue(hoveredSample[item.key], percent);
            return (
              <div
                key={item.key}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 18,
                  marginTop: 5,
                }}
              >
                <span
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 7,
                    color: textColor,
                  }}
                >
                  <span
                    style={{
                      width: 7,
                      height: 7,
                      borderRadius: 999,
                      background: item.color,
                      boxShadow: `0 0 7px ${hexWithAlpha(item.color, 0.75)}`,
                      display: "inline-block",
                    }}
                  />
                  {item.name}
                </span>
                <strong
                  style={{
                    color: primaryText,
                    fontVariantNumeric: "tabular-nums",
                    fontWeight: 600,
                  }}
                >
                  {formatted}
                </strong>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

export default memo(MetricTrendChart);
