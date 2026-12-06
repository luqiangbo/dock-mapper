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
const PLOT_TOP = 34;
const PLOT_RIGHT = 14;
const PLOT_BOTTOM = 26;
// Multi-channel encoding (color + dash pattern + marker shape) so series never rely on color alone.
const SERIES_DASHES: ReadonlyArray<readonly number[]> = [[], [6, 4], [2, 3], [8, 3, 2, 3]];

function renderLegendMarker(
  index: number,
  cx: number,
  cy: number,
  r: number,
  fill: string,
  stroke: string,
) {
  switch (index % 4) {
    case 1:
      return (
        <polygon
          points={`${cx},${cy - r} ${cx + r},${cy} ${cx},${cy + r} ${cx - r},${cy}`}
          fill={fill}
          stroke={stroke}
          strokeWidth={1.5}
        />
      );
    case 2:
      return (
        <rect
          x={cx - r * 0.85}
          y={cy - r * 0.85}
          width={r * 1.7}
          height={r * 1.7}
          rx={1}
          fill={fill}
          stroke={stroke}
          strokeWidth={1.5}
        />
      );
    case 3:
      return (
        <polygon
          points={`${cx},${cy - r} ${cx + r},${cy + r * 0.85} ${cx - r},${cy + r * 0.85}`}
          fill={fill}
          stroke={stroke}
          strokeWidth={1.5}
        />
      );
    default:
      return <circle cx={cx} cy={cy} r={r} fill={fill} stroke={stroke} strokeWidth={1.5} />;
  }
}

function drawCanvasMarker(
  ctx: CanvasRenderingContext2D,
  index: number,
  cx: number,
  cy: number,
  r: number,
  fill: string,
  stroke: string,
) {
  ctx.save();
  ctx.fillStyle = fill;
  ctx.strokeStyle = stroke;
  ctx.lineWidth = 1.5;
  ctx.setLineDash([]);
  ctx.beginPath();
  switch (index % 4) {
    case 1: // Diamond
      ctx.moveTo(cx, cy - r);
      ctx.lineTo(cx + r, cy);
      ctx.lineTo(cx, cy + r);
      ctx.lineTo(cx - r, cy);
      ctx.closePath();
      break;
    case 2: // Square
      ctx.roundRect(cx - r * 0.85, cy - r * 0.85, r * 1.7, r * 1.7, 1);
      break;
    case 3: // Triangle
      ctx.moveTo(cx, cy - r);
      ctx.lineTo(cx + r, cy + r * 0.85);
      ctx.lineTo(cx - r, cy + r * 0.85);
      ctx.closePath();
      break;
    default: // Circle
      ctx.arc(cx, cy, r, 0, Math.PI * 2);
      break;
  }
  ctx.fill();
  ctx.stroke();
  ctx.restore();
}

function traceSmoothSegment(
  ctx: CanvasRenderingContext2D,
  points: readonly { x: number; y: number }[],
) {
  if (points.length === 0) return;
  ctx.moveTo(points[0].x, points[0].y);
  if (points.length === 1) return;
  if (points.length === 2) {
    ctx.lineTo(points[1].x, points[1].y);
    return;
  }
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];
    const cp1x = p1.x + (p2.x - p0.x) / 6;
    const cp1y = p1.y + (p2.y - p0.y) / 6;
    const cp2x = p2.x - (p3.x - p1.x) / 6;
    const cp2y = p2.y - (p3.y - p1.y) / 6;
    ctx.bezierCurveTo(cp1x, cp1y, cp2x, cp2y, p2.x, p2.y);
  }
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

  const [size, setSize] = useState({ width: 0, height: 230 });
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);
  const [hiddenKeys, setHiddenKeys] = useState<ReadonlySet<SampleKey>>(() => new Set());

  useEffect(() => {
    if (!active) return;
    const container = containerRef.current;
    if (!container) return;
    const sync = () => {
      const nextWidth = Math.round(container.clientWidth);
      const nextHeight = Math.round(container.clientHeight) || 230;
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

  const layout = useMemo(() => {
    const width = Math.max(240, size.width);
    const height = Math.max(140, size.height);
    const plotLeft = percent ? 44 : 68;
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

  // Direct rAF HiDPI Canvas rendering (eliminates SVG DOM reconciliation on every telemetry tick)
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

      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, layout.width, layout.height);

      // Horizontal gridlines + Y labels
      ctx.font = '11px "Segoe UI", "Microsoft YaHei", sans-serif';
      ctx.textBaseline = "middle";
      layout.yTicks.forEach((tick, idx) => {
        ctx.save();
        ctx.strokeStyle = lineColor;
        ctx.globalAlpha = idx === 0 ? 0.7 : resolved === "dark" ? 0.4 : 0.65;
        ctx.lineWidth = 1;
        ctx.setLineDash(idx === 0 ? [] : [4, 4]);
        ctx.beginPath();
        ctx.moveTo(layout.plotLeft, tick.y);
        ctx.lineTo(layout.plotLeft + layout.plotWidth, tick.y);
        ctx.stroke();
        ctx.restore();

        ctx.fillStyle = textColor;
        ctx.textAlign = "right";
        ctx.fillText(tick.label, layout.plotLeft - 8, tick.y);
      });

      // X-axis time labels
      ctx.fillStyle = textColor;
      ctx.textBaseline = "top";
      for (const tick of layout.xTicks) {
        ctx.textAlign = tick.align;
        ctx.fillText(tick.label, tick.x, layout.baselineY + 8);
      }

      // Series area fills + smooth curves
      for (const item of layout.renderedSeries) {
        const seriesIndex = Math.max(
          0,
          series.findIndex((s) => s.key === item.key),
        );
        const dash = SERIES_DASHES[seriesIndex % SERIES_DASHES.length];

        const grad = ctx.createLinearGradient(0, PLOT_TOP, 0, layout.baselineY);
        grad.addColorStop(0, hexWithAlpha(item.color, resolved === "dark" ? 0.28 : 0.18));
        grad.addColorStop(0.65, hexWithAlpha(item.color, resolved === "dark" ? 0.16 : 0.1));
        grad.addColorStop(1, hexWithAlpha(item.color, 0));

        for (const seg of item.segments) {
          if (seg.length === 1) {
            drawCanvasMarker(ctx, seriesIndex, seg[0].x, seg[0].y, 3.5, item.color, surfaceBg);
            continue;
          }
          // Area fill
          ctx.save();
          ctx.beginPath();
          traceSmoothSegment(ctx, seg);
          ctx.lineTo(seg[seg.length - 1].x, layout.baselineY);
          ctx.lineTo(seg[0].x, layout.baselineY);
          ctx.closePath();
          ctx.fillStyle = grad;
          ctx.fill();
          ctx.restore();

          // Smooth line
          ctx.save();
          ctx.beginPath();
          traceSmoothSegment(ctx, seg);
          ctx.strokeStyle = item.color;
          ctx.lineWidth = 2.25;
          ctx.lineCap = "round";
          ctx.lineJoin = "round";
          ctx.setLineDash([...dash]);
          ctx.stroke();
          ctx.restore();
        }
      }

      // Hover crosshair & markers
      if (hoveredSample && hoverX !== null) {
        ctx.save();
        ctx.strokeStyle = visibleSeries[0]?.color ?? lineColor;
        ctx.globalAlpha = 0.65;
        ctx.lineWidth = 1.25;
        ctx.setLineDash([4, 4]);
        ctx.beginPath();
        ctx.moveTo(hoverX, PLOT_TOP);
        ctx.lineTo(hoverX, layout.baselineY);
        ctx.stroke();
        ctx.restore();

        for (const item of visibleSeries) {
          const raw = hoveredSample[item.key];
          if (raw === null || raw === undefined || !Number.isFinite(raw)) continue;
          const clamped = Math.max(0, Math.min(layout.yMax, raw));
          const cy = PLOT_TOP + (1 - clamped / Math.max(1e-6, layout.yMax)) * layout.plotHeight;
          const seriesIndex = Math.max(
            0,
            series.findIndex((s) => s.key === item.key),
          );
          drawCanvasMarker(ctx, seriesIndex, hoverX, cy, 4.5, item.color, surfaceBg);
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

  return (
    <div
      ref={containerRef}
      className={styles.trendChart}
      role="img"
      aria-label={`${title}动态折线图`}
      style={{ position: "relative", userSelect: "none" }}
    >
      {/* Top-right interactive legend */}
      <div
        style={{
          position: "absolute",
          top: 2,
          right: 4,
          display: "flex",
          alignItems: "center",
          gap: 14,
          zIndex: 2,
        }}
      >
        {series.map((item, seriesIndex) => {
          const hidden = hiddenKeys.has(item.key);
          const dash = SERIES_DASHES[seriesIndex % SERIES_DASHES.length];
          return (
            <button
              key={item.key}
              type="button"
              onClick={() => toggleSeries(item.key)}
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
                padding: 0,
                border: "none",
                background: "transparent",
                color: textColor,
                fontSize: 12,
                fontWeight: 500,
                cursor: "pointer",
                opacity: hidden ? 0.38 : 1,
                transition: "opacity var(--motion-fast, 150ms) ease",
              }}
            >
              <svg width={20} height={10} viewBox="0 0 20 10" aria-hidden="true">
                <line
                  x1={1}
                  y1={5}
                  x2={19}
                  y2={5}
                  stroke={item.color}
                  strokeWidth={2}
                  strokeDasharray={dash.length ? dash.join(" ") : undefined}
                  strokeLinecap="round"
                />
                {renderLegendMarker(seriesIndex, 10, 5, 3, item.color, surfaceBg)}
              </svg>
              {item.name}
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

      {/* Floating themed tooltip */}
      {hoveredSample && hoverX !== null && visibleSeries.length > 0 && (
        <div
          style={{
            position: "absolute",
            top: PLOT_TOP + 6,
            left: tooltipFlipLeft ? undefined : Math.min(layout.width - 160, hoverX + 12),
            right: tooltipFlipLeft ? Math.max(8, layout.width - hoverX + 12) : undefined,
            minWidth: 136,
            padding: "10px 12px",
            borderRadius: "var(--radius-card, 10px)",
            border: `1px solid ${lineColor}`,
            background: surfaceBg,
            boxShadow: "var(--shadow-card, 0 6px 18px rgba(0, 0, 0, 0.22))",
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
              borderBottom: `1px solid ${lineColor}`,
              fontVariantNumeric: "tabular-nums",
            }}
          >
            {formatChartTime(hoveredSample.timestamp, true)}
          </div>
          {visibleSeries.map((item) => {
            const raw = hoveredSample[item.key];
            const formatted =
              raw === null || raw === undefined || !Number.isFinite(raw)
                ? "—"
                : percent
                  ? `${raw.toFixed(1)}%`
                  : formatSpeed(raw);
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
                      width: 8,
                      height: 8,
                      borderRadius: 999,
                      background: item.color,
                      boxShadow: `0 0 8px ${item.color}`,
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
