import { Cpu, MemoryStick } from "lucide-react";
import type {
  SysStatus,
  WidgetIconStyle,
  WidgetMetricConfig,
  WidgetMetricKind,
  SpeedUnit,
} from "../types";
import { formatSpeedParts } from "../utils/format";
import "../widgetMetrics.scss";

const LABELS = {
  cpu: "CPU",
  memory: "内存",
  gpu_usage: "GPU",
  gpu_vram: "显存",
};

function ResourceIcon({
  kind,
  style,
}: {
  kind: Exclude<WidgetMetricKind, "network" | "upload" | "download">;
  style: WidgetIconStyle;
}) {
  if (style === "text")
    return (
      <span className="wm-icon-text" aria-hidden="true">
        {LABELS[kind]}
      </span>
    );
  if (style === "outline") {
    if (kind === "gpu_usage") {
      return (
        <span className="wm-icon" aria-hidden="true">
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.9"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <rect x="2.5" y="5.5" width="19" height="11.5" rx="2" />
            <circle cx="9.5" cy="11.25" r="3" />
            <circle cx="9.5" cy="11.25" r="0.6" fill="currentColor" stroke="none" />
            <path d="M15.5 9h3M15.5 11.25h3M15.5 13.5h3" />
            <path d="M6 17v2.5h5V17M14.5 17v2h3.5v-2" />
          </svg>
        </span>
      );
    }
    if (kind === "gpu_vram") {
      return (
        <span className="wm-icon" aria-hidden="true">
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.9"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <rect x="4" y="4" width="16" height="16" rx="3" />
            <path d="M9 2v2M15 2v2M9 20v2M15 20v2" />
            <path d="M8.75 8.75 12 15.75l3.25-7" />
          </svg>
        </span>
      );
    }
    const Icon = kind === "cpu" ? Cpu : MemoryStick;
    return (
      <span className="wm-icon" aria-hidden="true">
        <Icon />
      </span>
    );
  }
  return (
    <span className="wm-icon" aria-hidden="true">
      <svg viewBox="0 0 24 24" fill="currentColor">
        {kind === "cpu" ? (
          <path
            fillRule="evenodd"
            d="M6 4h12v2h2v12h-2v2H6v-2H4V6h2V4zm2 4v8h8V8H8zM8 1h2v3H8zm6 0h2v3h-2zM8 20h2v3H8zm6 0h2v3h-2zM1 8h3v2H1zm0 6h3v2H1zm19-6h3v2h-3zm0 6h3v2h-3z"
          />
        ) : kind === "gpu_usage" ? (
          <path
            fillRule="evenodd"
            d="M4 5h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-2v2h-4v-2h-3v2.5H6V17H4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2zm5.5 2.75a3.25 3.25 0 1 0 0 6.5 3.25 3.25 0 0 0 0-6.5zm0 2a1.25 1.25 0 1 1 0 2.5 1.25 1.25 0 0 1 0-2.5zM15 8.5h4v1.5h-4V8.5zm0 2.75h4v1.5h-4v-1.5z"
          />
        ) : kind === "gpu_vram" ? (
          <path
            fillRule="evenodd"
            d="M8 2h2v2h4V2h2v2h1a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3h-1v2h-2v-2h-4v2H8v-2H7a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3h1V2zm.4 6.5h2.2l1.4 4.1 1.4-4.1h2.2l-2.6 7.2h-2L8.4 8.5z"
          />
        ) : (
          <path
            fillRule="evenodd"
            d="M2 5h20v12h-2v3h-2v-3h-3v3h-2v-3h-3v3H8v-3H5v3H3v-3H2V5zm3 3v6h4V8H5zm6 0v6h3V8h-3zm5 0v6h3V8h-3z"
          />
        )}
      </svg>
    </span>
  );
}

function Direction({ up, style }: { up: boolean; style: WidgetIconStyle }) {
  if (style === "text")
    return (
      <span className="wm-direction-text" aria-hidden="true">
        {up ? "上传" : "下载"}
      </span>
    );
  return (
    <span className="wm-direction" aria-hidden="true">
      <svg viewBox="0 0 12 12">
        {style === "filled" ? (
          <path fill="currentColor" d={up ? "M6 1 11 9H1z" : "M1 3h10L6 11z"} />
        ) : (
          <path
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
            d={up ? "M6 10V2M2 6l4-4 4 4" : "M6 2v8M2 6l4 4 4-4"}
          />
        )}
      </svg>
    </span>
  );
}

export function WidgetMetric({
  metric,
  status,
  speedUnit,
  stale = false,
}: {
  metric: WidgetMetricConfig;
  status: SysStatus | null;
  speedUnit: SpeedUnit;
  stale?: boolean;
}) {
  const style = metric.icon_style;
  if (metric.kind === "network" || metric.kind === "upload" || metric.kind === "download") {
    const speed = (up: boolean) =>
      status?.network_available
        ? formatSpeedParts(up ? status.upload_speed : status.download_speed, speedUnit)
        : { value: "—", unit: "" };
    return (
      <div
        className={`wm-network wm-${metric.row_layout}${style === "text" ? " wm-text-direction" : ""}`}
        aria-label={status ? "实时网速" : stale ? "网速数据已过期" : "网速等待采样"}
      >
        {(metric.kind === "network" ? [true, false] : [metric.kind === "upload"]).map((up) => {
          const value = speed(up);
          return (
            <div
              className="wm-speed-row"
              key={String(up)}
              aria-label={`${up ? "上传" : "下载"} ${value.value} ${value.unit}`}
            >
              <Direction up={up} style={style} />
              <span className="wm-speed-value">{value.value}</span>
              <span className="wm-speed-unit">{value.unit}</span>
            </div>
          );
        })}
      </div>
    );
  }
  const raw = !status
    ? null
    : metric.kind === "cpu"
      ? status.cpu_usage
      : metric.kind === "gpu_usage"
        ? status.gpu_usage
        : metric.kind === "gpu_vram"
          ? status.gpu_vram_percent
          : status.memory_usage;
  const usage = raw == null || !Number.isFinite(raw) ? null : Math.max(0, Math.min(100, raw));
  const text = usage === null ? "—" : `${usage.toFixed(0)}%`;
  const color =
    usage === null
      ? "var(--text-secondary)"
      : usage < 70
        ? "#35c985"
        : usage < 90
          ? "#f2a33a"
          : "#ff5d67";
  const label = `${LABELS[metric.kind]}${usage === null ? (stale ? "数据已过期" : "等待采样") : ` ${text}`}`;
  const radius = 9.5;
  const circumference = 2 * Math.PI * radius;
  return (
    <div
      className={`wm-resource wm-scheme-${metric.usage_scheme} wm-${metric.row_layout}`}
      aria-label={label}
      title={usage === null ? label : undefined}
    >
      <ResourceIcon kind={metric.kind} style={style} />
      <span className="wm-data">
        {metric.usage_scheme === "ring" && (
          <span className="wm-ring">
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <circle
                className="wm-track"
                cx="12"
                cy="12"
                r={radius}
                fill="none"
                strokeWidth="2.8"
              />
              <circle
                cx="12"
                cy="12"
                r={radius}
                fill="none"
                stroke={color}
                strokeWidth="2.8"
                strokeDasharray={`${((usage ?? 0) / 100) * circumference} ${circumference}`}
                transform="rotate(-90 12 12)"
              />
            </svg>
          </span>
        )}
        <span className="wm-value">{text}</span>
      </span>
    </div>
  );
}
