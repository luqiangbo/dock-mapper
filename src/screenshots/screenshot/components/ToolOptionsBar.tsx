import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  PaintBucket,
} from "lucide-react";
import { Button, ColorPicker, Divider, Segmented, Select, Tooltip } from "antd";
import { NumberToolOptions } from "./NumberToolOptions";
import {
  forwardRef,
  useCallback,
  useEffect,
  useRef,
  type CSSProperties,
  type ReactNode,
} from "react";
import type { AnnotationOutlineConfig, ColorPaletteConfig, ScreenshotConfig } from "../../../types";
import { STROKE_COLORS, type AnnotTool } from "./AnnotationToolbar";
import { annotationStyleCapabilities } from "../engine/annotationModel";
import {
  ARROWHEAD_OPTIONS,
  FILL_STYLE_OPTIONS,
  LINE_STYLE_OPTIONS,
  ROUGHNESS_OPTIONS,
  normalizeArrowStyle,
  type ArrowStyle,
  type Arrowhead,
  type FillStyle,
  type FrameShape,
  type LineStyle,
  type Roughness,
  type TextStyle,
  type ToolSettings,
} from "./annotationTypes";
import { ARROW_SHAPE_CHOICES } from "./ArrowOptionThumbs";
import {
  autoContrastOutlineColor,
  normalizeHexColor,
  selectNumber,
  defaultFirst,
  defaultOptionValue,
} from "./toolOptionValues";
import { SYSTEM_FONTS, systemFontOptions } from "./systemFonts";

interface Props {
  tool: Exclude<AnnotTool, null>;
  settings: ToolSettings;
  mosaicBlurSupported?: boolean;
  styleSaveFailed?: boolean;
  styleSaveAttempted?: boolean;
  styleSaving?: boolean;
  onRetryStyleSave?: () => void;
  onChange: (changes: Partial<ToolSettings>) => void;
  onPreviewChange?: (changes: Partial<ToolSettings>) => void;
  onColorCommit?: (color: string) => void;
  onPopupOpenChange: (open: boolean) => void;
  palette?: ColorPaletteConfig;
  paletteBusy?: boolean;
  paletteLoading?: boolean;
  paletteSessionKey?: number;
  paletteError?: string | null;
  onPaletteReload?: () => Promise<void>;
  onPaletteCopy?: (color: string) => Promise<void>;
  onPaletteFavorite?: (color: string, favorite: boolean) => Promise<boolean>;
  selectedTools?: AnnotTool[];
  fontFavorites?: string[];
  style?: CSSProperties;
}

function Outline({
  value,
  change,
  commit,
  popup,
}: {
  value: AnnotationOutlineConfig;
  change: (value: AnnotationOutlineConfig) => void;
  commit: (value: AnnotationOutlineConfig) => void;
  popup: (key: string, open: boolean) => void;
}) {
  const applyColor = (color: string): AnnotationOutlineConfig => ({
    ...value,
    color,
  });
  return (
    <span className="tool-options__group" aria-label="描边颜色">
      <ColorPicker
        mode="single"
        value={value.color}
        disabledAlpha
        disabledFormat
        arrow={false}
        classNames={{ popup: { root: "screenshot-text-style-popup" } }}
        presets={[{ label: "描边", colors: ["#ffffff", "#000000", ...STROKE_COLORS] }]}
        placement="bottomLeft"
        onOpenChange={(open) => popup("annotation-outline", open)}
        onChange={(color) => change(applyColor(normalizeHexColor(color.toHexString())))}
        onChangeComplete={(color) => commit(applyColor(normalizeHexColor(color.toHexString())))}
      >
        <Button
          type="text"
          className={`tool-options__outline-trigger${value.enabled ? "" : " is-disabled"}`}
          aria-label={`描边颜色：${value.color}`}
          title={`描边颜色 ${value.color}`}
        >
          <span style={{ borderColor: value.color }} />
        </Button>
      </ColorPicker>
    </span>
  );
}
const QUICK_COLOR_DOTS = [
  "#e03131",
  "#f08c00",
  "#2f9e44",
  "#1971c2",
  "#171717",
  "#ffffff",
] as const;

const QUICK_WIDTH_DOTS = [
  { value: 2, size: 4, label: "细 (2px)" },
  { value: 4, size: 6, label: "中 (4px)" },
  { value: 6, size: 8, label: "粗 (6px)" },
  { value: 10, size: 11, label: "特粗 (10px)" },
] as const;

function QuickSwatches({
  value,
  onSelect,
}: {
  value: string;
  onSelect: (hex: string) => void;
}) {
  const current = normalizeHexColor(value);
  return (
    <span className="tool-options__group" role="group" aria-label="快捷颜色" style={{ gap: 4 }}>
      {QUICK_COLOR_DOTS.map((hex) => {
        const active = current === hex;
        return (
          <button
            key={hex}
            type="button"
            aria-label={`快捷色 ${hex}`}
            title={`快捷色 ${hex}`}
            aria-pressed={active}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => onSelect(hex)}
            style={{
              width: 16,
              height: 16,
              borderRadius: "50%",
              padding: 0,
              cursor: "pointer",
              backgroundColor: hex,
              border: active
                ? "2px solid var(--ant-color-primary, #1677ff)"
                : hex === "#ffffff"
                  ? "1px solid rgba(15, 23, 42, 0.28)"
                  : "1px solid rgba(255, 255, 255, 0.25)",
              boxShadow: active ? "0 0 0 1px rgba(255, 255, 255, 0.8)" : undefined,
            }}
          />
        );
      })}
    </span>
  );
}

function QuickWidthDots({
  value,
  onSelect,
  mixed = false,
}: {
  value: number;
  onSelect: (width: number) => void;
  mixed?: boolean;
}) {
  return (
    <span className="tool-options__group" role="group" aria-label="线宽快捷档位" style={{ gap: 2 }}>
      {QUICK_WIDTH_DOTS.map((dot) => {
        const active = !mixed && value === dot.value;
        return (
          <Button
            key={dot.value}
            size="small"
            type={active ? "primary" : "text"}
            aria-label={dot.label}
            title={dot.label}
            onClick={() => onSelect(dot.value)}
            style={{
              width: 24,
              height: 24,
              padding: 0,
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
            }}
          >
            <span
              style={{
                width: dot.size,
                height: dot.size,
                borderRadius: "50%",
                backgroundColor: "currentColor",
                display: "block",
              }}
            />
          </Button>
        );
      })}
    </span>
  );
}

const PICKER_FORMAT_OPTIONS: Array<{
  value: ScreenshotConfig["color_copy_format"];
  label: string;
}> = [
  { value: "hex", label: "HEX" },
  { value: "rgb", label: "RGB" },
  { value: "hsl", label: "HSL" },
];

function IconToggle({
  label,
  active,
  onClick,
  children,
}: {
  label: string;
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Tooltip title={label} placement="top" mouseEnterDelay={0.35}>
      <Button
        size="small"
        type={active ? "primary" : "text"}
        aria-label={label}
        aria-pressed={active}
        onMouseDown={(event) => event.preventDefault()}
        onClick={onClick}
        style={{
          width: 24,
          height: 24,
          padding: 0,
          display: "inline-flex",
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        {children}
      </Button>
    </Tooltip>
  );
}

function LineStyleIcons({
  value,
  mixed = false,
  onSelect,
}: {
  value: LineStyle;
  mixed?: boolean;
  onSelect: (style: LineStyle) => void;
}) {
  const items: Array<{ value: LineStyle; label: string; dash?: string }> = [
    { value: "solid", label: "实线" },
    { value: "dashed", label: "虚线", dash: "4 2" },
    { value: "dotted", label: "点线", dash: "1.5 2" },
  ];
  return (
    <span className="tool-options__group" role="group" aria-label="线条样式" style={{ gap: 2 }}>
      {items.map((item) => (
        <IconToggle
          key={item.value}
          label={item.label}
          active={!mixed && value === item.value}
          onClick={() => onSelect(item.value)}
        >
          <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
            <line
              x1="1"
              y1="7"
              x2="13"
              y2="7"
              stroke="currentColor"
              strokeWidth="1.8"
              strokeLinecap="round"
              strokeDasharray={item.dash}
            />
          </svg>
        </IconToggle>
      ))}
    </span>
  );
}

function TextAlignIcons({
  value,
  mixed = false,
  onSelect,
}: {
  value: TextStyle["textAlign"];
  mixed?: boolean;
  onSelect: (align: TextStyle["textAlign"]) => void;
}) {
  return (
    <span className="tool-options__group" role="group" aria-label="对齐方式" style={{ gap: 2 }}>
      <IconToggle
        label="左对齐"
        active={!mixed && value === "left"}
        onClick={() => onSelect("left")}
      >
        <AlignLeft size={14} />
      </IconToggle>
      <IconToggle
        label="居中对齐"
        active={!mixed && value === "center"}
        onClick={() => onSelect("center")}
      >
        <AlignCenter size={14} />
      </IconToggle>
      <IconToggle
        label="右对齐"
        active={!mixed && value === "right"}
        onClick={() => onSelect("right")}
      >
        <AlignRight size={14} />
      </IconToggle>
    </span>
  );
}

const WIDTHS = [
  { value: 1, label: "1 px" },
  { value: 2, label: "2 px" },
  { value: 3, label: "3 px" },
  { value: 4, label: "4 px" },
  { value: 6, label: "6 px" },
  { value: 8, label: "8 px" },
  { value: 12, label: "12 px" },
];
const OPACITIES = [25, 50, 75, 100].map((value) => ({ value, label: `${value}%` }));
const ROUNDNESS_OPTIONS = [
  { value: "sharp", label: "尖角" },
  { value: "round", label: "圆角" },
];
const TEXT_ALIGN_OPTIONS = [
  { value: "left", label: "左对齐" },
  { value: "center", label: "居中" },
  { value: "right", label: "右对齐" },
];
const PRESETS = [{ label: "快捷色", colors: [...STROKE_COLORS] }];
const FORMATS: Array<{ value: ScreenshotConfig["color_copy_format"]; label: string }> = [
  "hex",
  "rgb",
  "hsl",
  "hsv",
  "css",
].map((value) => ({
  value: value as ScreenshotConfig["color_copy_format"],
  label: value.toUpperCase(),
}));

function Group({ label, children }: { label: string; children: ReactNode }) {
  return (
    <Tooltip title={label} placement="top" mouseEnterDelay={0.35}>
      <span className="tool-options__group" aria-label={label}>
        {children}
      </span>
    </Tooltip>
  );
}
function Color({
  label,
  value,
  name,
  change,
  commit,
  popup,
  palette,
  quickColors = STROKE_COLORS,
  presetLabel = "快捷色",
  compact = false,
  empty = false,
  clear,
}: {
  label: string;
  value: string;
  name: string;
  change: (value: string) => void;
  commit?: (value: string) => void;
  popup: (key: string, open: boolean) => void;
  palette?: ColorPaletteConfig;
  quickColors?: readonly string[];
  presetLabel?: string;
  compact?: boolean;
  empty?: boolean;
  clear?: () => void;
}) {
  const presets = [
    { label: presetLabel, colors: [...quickColors] },
    ...(palette?.favorites.length
      ? [{ label: "收藏", colors: palette.favorites.slice(0, 5) }]
      : []),
    ...(palette?.recent.length ? [{ label: "最近吸取", colors: palette.recent.slice(0, 5) }] : []),
  ];
  const picker = (
    <ColorPicker
      mode="single"
      value={empty ? "transparent" : value}
      allowClear={Boolean(clear)}
      onClear={clear}
      disabledAlpha
      disabledFormat
      arrow={false}
      presets={presets}
      classNames={
        name === "text-color" ? { popup: { root: "screenshot-text-style-popup" } } : undefined
      }
      placement="bottomLeft"
      onOpenChange={(open) => popup(name, open)}
      onChange={(color) => {
        if (!color.cleared) change(normalizeHexColor(color.toHexString()));
      }}
      onChangeComplete={(color) => {
        if (!color.cleared) commit?.(normalizeHexColor(color.toHexString()));
      }}
    >
      <Button
        type="text"
        className="tool-options__color-trigger"
        aria-label={`${label}：${empty ? "无填充" : value}`}
        title={`${label} ${empty ? "无填充" : value}`}
      >
        <span
          className={`tool-options__color-swatch${empty ? " tool-options__color-swatch--empty" : ""}`}
          style={{ backgroundColor: empty ? "transparent" : value }}
        />
      </Button>
    </ColorPicker>
  );
  return (
    <span
      className={
        compact ? "tool-options__group tool-options__group--color-only" : "tool-options__group"
      }
      aria-label={label}
    >
      {picker}
    </span>
  );
}
function Choice({
  label,
  value,
  options,
  name,
  change,
  popup,
  compactWidth,
  mixed = false,
}: {
  label: string;
  value: string | number;
  options: Array<{ value: string | number; label: ReactNode; disabled?: boolean }>;
  name: string;
  change: (value: string | number) => void;
  popup: (key: string, open: boolean) => void;
  compactWidth?: number;
  mixed?: boolean;
}) {
  return (
    <Group label={label}>
      <Select
        size="small"
        aria-label={label}
        value={mixed ? undefined : value}
        placeholder={mixed ? "混合" : undefined}
        options={defaultFirst(options, defaultOptionValue(name)).map((option) => ({
          ...option,
          label:
            option.value === defaultOptionValue(name) ? <>{option.label}（默认）</> : option.label,
        }))}
        labelRender={({ label, value }) =>
          options.find((option) => option.value === value)?.label ??
          label ??
          SYSTEM_FONTS.find((font) => font.key === value)?.label ??
          value
        }
        style={{ width: compactWidth ?? 68 }}
        popupMatchSelectWidth={false}
        classNames={
          name.startsWith("text-") ? { popup: { root: "screenshot-text-style-popup" } } : undefined
        }
        onOpenChange={(open) => popup(name, open)}
        onChange={change}
      />
    </Group>
  );
}

const ToolOptionsBar = forwardRef<HTMLDivElement, Props>(function ToolOptionsBar(
  {
    tool,
    settings,
    mosaicBlurSupported = true,
    styleSaveFailed = false,
    styleSaveAttempted = false,
    styleSaving = false,
    onRetryStyleSave,
    onChange,
    onPreviewChange,
    onColorCommit,
    onPopupOpenChange,
    palette = { recent: [], favorites: [] },
    paletteBusy,
    paletteLoading,
    paletteSessionKey,
    paletteError,
    onPaletteReload,
    onPaletteCopy,
    onPaletteFavorite,
    selectedTools = [],
    fontFavorites,
    style,
  },
  ref,
) {
  const opened = useRef(new Set<string>());
  const popupCallback = useRef(onPopupOpenChange);
  popupCallback.current = onPopupOpenChange;
  useEffect(() => () => popupCallback.current(false), []);
  const popup = useCallback((key: string, open: boolean) => {
    if (open) opened.current.add(key);
    else opened.current.delete(key);
    popupCallback.current(opened.current.size > 0);
  }, []);
  const isMixed = (property: string) => settings.mixedProperties?.includes(property) ?? false;
  const previewChange = onPreviewChange ?? onChange;
  const fillColorChanges = (fillColor: string): Partial<ToolSettings> => ({
    fillColor,
    ...(settings.fillStyle === "none" && !isMixed("fillStyle")
      ? { fillStyle: "solid" as const }
      : {}),
  });
  const color = (
    <Color
      label={tool === "text" ? "文字颜色" : "颜色"}
      value={settings.strokeColor}
      name={`${tool}-color`}
      change={(strokeColor) => previewChange({ strokeColor })}
      commit={(strokeColor) => {
        onChange({ strokeColor });
        onColorCommit?.(strokeColor);
      }}
      popup={popup}
      palette={palette}
      quickColors={PRESETS[0].colors}
      compact={tool !== "text"}
    />
  );
  const width = (
    <Choice
      label="线宽"
      value={settings.strokeWidth}
      options={WIDTHS}
      name={`${tool}-width`}
      change={(value) => onChange({ strokeWidth: selectNumber(value) })}
      popup={popup}
      compactWidth={62}
      mixed={isMixed("strokeWidth")}
    />
  );
  const opacity = (
    <Choice
      label="不透明度"
      value={settings.opacity}
      options={OPACITIES}
      name={`${tool}-opacity`}
      change={(value) => onChange({ opacity: selectNumber(value) })}
      popup={popup}
      mixed={isMixed("opacity")}
    />
  );
  const selectedKinds = [
    ...new Set(selectedTools.filter((value): value is Exclude<AnnotTool, null> => value !== null)),
  ];
  const capabilities = annotationStyleCapabilities(selectedKinds);
  const mixedKinds = selectedKinds.length > 1;
  const sharedOptions = mixedKinds ? (
    <>
      {color}
      {capabilities.fill && (
        <>
          <Color
            label="填充"
            value={settings.fillColor}
            empty={settings.fillStyle === "none"}
            clear={() => onChange({ fillStyle: "none" })}
            name="shared-fill-color"
            change={(fillColor) => previewChange(fillColorChanges(fillColor))}
            commit={(fillColor) => onChange(fillColorChanges(fillColor))}
            popup={popup}
            palette={palette}
            compact
          />
        </>
      )}
      {capabilities.strokeWidth && width}
      {capabilities.fill && (
        <>
          <Choice
            label="填充"
            value={settings.fillStyle}
            options={[...FILL_STYLE_OPTIONS]}
            name="shared-fill-style"
            change={(value) => onChange({ fillStyle: value as FillStyle })}
            popup={popup}
            mixed={isMixed("fillStyle")}
          />
        </>
      )}
      {capabilities.lineStyle && capabilities.roughness && (
        <>
          <Choice
            label="样式"
            value={settings.lineStyle}
            options={[...LINE_STYLE_OPTIONS]}
            name="shared-line-style"
            compactWidth={76}
            change={(value) => onChange({ lineStyle: value as LineStyle })}
            popup={popup}
            mixed={isMixed("lineStyle")}
          />
          <Choice
            label="笔触"
            value={settings.roughness === 0 ? 0 : 2}
            options={[...ROUGHNESS_OPTIONS]}
            name="shared-roughness"
            change={(value) => onChange({ roughness: value as Roughness })}
            popup={popup}
            mixed={isMixed("roughness")}
          />
        </>
      )}
      {capabilities.opacity && opacity}
    </>
  ) : null;
  return (
    <div
      ref={ref}
      className={`tool-options${tool === "picker" ? " tool-options--picker" : ""}`}
      style={style}
      onPointerDown={(e) => e.stopPropagation()}
    >
      {settings.mixedProperties?.length ? (
        <span
          className="tool-options__mixed"
          title={`混合属性：${settings.mixedProperties.join("、")}`}
        >
          混合
        </span>
      ) : null}
      {styleSaveFailed && (
        <span role="status" className="tool-options__hint">
          保存失败
          <Button size="small" loading={styleSaving} onClick={onRetryStyleSave}>
            重试
          </Button>
        </span>
      )}

      {tool === "highlight" && (
        <>
          {color}
          <Choice
            label="宽度"
            value={settings.highlightWidth}
            options={[12, 16, 20, 24, 32].map((value) => ({ value, label: `${value} px` }))}
            name="highlight-width"
            change={(value) => onChange({ highlightWidth: selectNumber(value) })}
            popup={popup}
          />
          <Choice
            label="不透明度"
            value={Math.round(settings.highlightOpacity * 100)}
            options={[20, 32, 50, 75].map((value) => ({ value, label: `${value}%` }))}
            name="highlight-opacity"
            change={(value) => onChange({ highlightOpacity: selectNumber(value) / 100 })}
            popup={popup}
          />
        </>
      )}
      {tool === "number" && (
        <NumberToolOptions
          style={settings.numberStyle}
          change={(numberStyle) => onChange({ numberStyle })}
          popup={popup}
        />
      )}
      {tool === "picker" && (
        <Segmented<ScreenshotConfig["color_copy_format"]>
          size="small"
          aria-label="复制格式"
          value={
            settings.pickerFormat === "rgb" || settings.pickerFormat === "hsl"
              ? settings.pickerFormat
              : "hex"
          }
          options={PICKER_FORMAT_OPTIONS}
          onChange={(value) => onChange({ pickerFormat: value })}
        />
      )}
      {tool === "mosaic" && (
        <>
          <Choice
            label="效果"
            value={settings.mosaicEffect}
            options={[
              { value: "pixelate", label: "像素块" },
              { value: "random_pixelate", label: "随机像素块" },
              {
                value: "blur",
                label: (
                  <span title={mosaicBlurSupported ? undefined : "当前环境不支持柔和模糊"}>
                    柔和模糊
                  </span>
                ),
                disabled: !mosaicBlurSupported,
              },
            ]}
            name="mosaic-effect"
            compactWidth={98}
            change={(value) =>
              onChange({
                mosaicEffect: value === "blur" || value === "random_pixelate" ? value : "pixelate",
              })
            }
            popup={popup}
          />
          <Choice
            label={settings.mosaicEffect === "blur" ? "强度" : "颗粒"}
            value={settings.mosaicEffect === "blur" ? settings.blurRadius : settings.mosaicBlock}
            options={[4, 8, 12, 16, 24, 32].map((value) => ({ value, label: `${value}px` }))}
            name="mosaic-strength"
            compactWidth={70}
            change={(value) =>
              onChange(
                settings.mosaicEffect === "blur"
                  ? { blurRadius: selectNumber(value) }
                  : { mosaicBlock: selectNumber(value) },
              )
            }
            popup={popup}
          />
          {!mosaicBlurSupported && (
            <span role="status" className="tool-options__hint">
              当前环境不支持模糊，请使用像素块
            </span>
          )}
        </>
      )}
      {sharedOptions
        ? sharedOptions
        : (tool === "rect" || tool === "ellipse" || tool === "diamond") && (
            <>
              <QuickSwatches
                value={settings.strokeColor}
                onSelect={(strokeColor) => {
                  onChange({ strokeColor });
                  onColorCommit?.(strokeColor);
                }}
              />
              {color}
              <Color
                label="填充"
                value={settings.fillColor}
                empty={settings.fillStyle === "none"}
                clear={() => onChange({ fillStyle: "none" })}
                name="frame-fill-color"
                change={(fillColor) => previewChange(fillColorChanges(fillColor))}
                commit={(fillColor) => onChange(fillColorChanges(fillColor))}
                popup={popup}
                palette={palette}
                compact
              />
              <Divider type="vertical" style={{ margin: "0 2px" }} />
              <QuickWidthDots
                value={settings.strokeWidth}
                mixed={isMixed("strokeWidth")}
                onSelect={(strokeWidth) => onChange({ strokeWidth })}
              />
              <Divider type="vertical" style={{ margin: "0 2px" }} />
              <LineStyleIcons
                value={settings.lineStyle}
                mixed={isMixed("lineStyle")}
                onSelect={(lineStyle) => onChange({ lineStyle })}
              />
              {tool === "rect" && (
                <IconToggle
                  label={settings.roundness === "round" ? "圆角矩形（点击切直角）" : "直角矩形（点击切圆角）"}
                  active={!isMixed("roundness") && settings.roundness === "round"}
                  onClick={() =>
                    onChange({ roundness: settings.roundness === "round" ? "sharp" : "round" })
                  }
                >
                  <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
                    <rect
                      x="2"
                      y="3"
                      width="10"
                      height="8"
                      rx={settings.roundness === "round" ? 3 : 0}
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="1.6"
                    />
                  </svg>
                </IconToggle>
              )}
              <IconToggle
                label={settings.roughness === 0 ? "规整线条（点击切手绘）" : "手绘笔触（点击切规整）"}
                active={!isMixed("roughness") && settings.roughness !== 0}
                onClick={() => onChange({ roughness: settings.roughness === 0 ? 2 : 0 })}
              >
                <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
                  <path
                    d="M2 9 C4 4, 6 10, 8 5 C10 2, 11 9, 12 7"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                  />
                </svg>
              </IconToggle>
            </>
          )}
      {!sharedOptions && (tool === "arrow" || tool === "line") && (
        <>
          <QuickSwatches
            value={settings.strokeColor}
            onSelect={(strokeColor) => {
              onChange({ strokeColor });
              onColorCommit?.(strokeColor);
            }}
          />
          {color}
          <Divider type="vertical" style={{ margin: "0 2px" }} />
          <QuickWidthDots
            value={settings.strokeWidth}
            mixed={isMixed("strokeWidth")}
            onSelect={(strokeWidth) => onChange({ strokeWidth })}
          />
          <Divider type="vertical" style={{ margin: "0 2px" }} />
          <LineStyleIcons
            value={settings.lineStyle}
            mixed={isMixed("lineStyle")}
            onSelect={(lineStyle) => onChange({ lineStyle })}
          />
          {tool === "arrow" && (
            <Choice
              label="形状"
              value={normalizeArrowStyle(settings.arrowStyle)}
              options={ARROW_SHAPE_CHOICES}
              name="arrow-style"
              compactWidth={76}
              change={(value) => onChange({ arrowStyle: value as ArrowStyle })}
              popup={popup}
              mixed={isMixed("arrowStyle")}
            />
          )}
          <IconToggle
            label={settings.roughness === 0 ? "规整线条（点击切手绘）" : "手绘笔触（点击切规整）"}
            active={!isMixed("roughness") && settings.roughness !== 0}
            onClick={() => onChange({ roughness: settings.roughness === 0 ? 2 : 0 })}
          >
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
              <path
                d="M2 9 C4 4, 6 10, 8 5 C10 2, 11 9, 12 7"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
              />
            </svg>
          </IconToggle>
        </>
      )}
      {!sharedOptions && tool === "pen" && (
        <>
          <QuickSwatches
            value={settings.strokeColor}
            onSelect={(strokeColor) => {
              onChange({ strokeColor });
              onColorCommit?.(strokeColor);
            }}
          />
          {color}
          <Divider type="vertical" style={{ margin: "0 2px" }} />
          <QuickWidthDots
            value={settings.penWidth}
            mixed={isMixed("strokeWidth")}
            onSelect={(penWidth) => onChange({ penWidth })}
          />
        </>
      )}
      {!sharedOptions && tool === "text" && (
        <>
          <span
            className="tool-options__style-section"
            role="group"
            aria-label="文字样式"
            data-screenshot-text-style
          >
            <QuickSwatches
              value={settings.strokeColor}
              onSelect={(strokeColor) => {
                onChange({ strokeColor });
                onColorCommit?.(strokeColor);
              }}
            />
            {color}
            <Choice
              label="字体"
              value={settings.textStyle.font}
              options={systemFontOptions(fontFavorites)}
              name="text-font"
              compactWidth={112}
              change={(value) =>
                onChange({ textStyle: { ...settings.textStyle, font: value as TextStyle["font"] } })
              }
              popup={popup}
              mixed={isMixed("fontFamily")}
            />
            <Choice
              label="字号"
              value={settings.textStyle.fontSize}
              options={[14, 16, 20, 24, 32, 40, 48].map((value) => ({
                value,
                label: `${value}px`,
              }))}
              name="text-size"
              compactWidth={62}
              change={(value) =>
                onChange({
                  textStyle: {
                    ...settings.textStyle,
                    fontSize: selectNumber(value) as TextStyle["fontSize"],
                  },
                })
              }
              popup={popup}
              mixed={isMixed("fontSize")}
            />
            <TextAlignIcons
              value={settings.textStyle.textAlign}
              mixed={isMixed("textAlign")}
              onSelect={(textAlign) =>
                onChange({
                  textStyle: { ...settings.textStyle, textAlign },
                })
              }
            />
          </span>
          <Divider vertical className="tool-options__style-divider" />
          <span
            className="tool-options__style-section"
            role="group"
            aria-label="描边样式"
            data-screenshot-text-style
          >
            <Outline
              value={settings.outline}
              change={(outline) => previewChange({ outline })}
              commit={(outline) => onChange({ outline })}
              popup={popup}
            />
            <Choice
              label="描边粗细"
              value={settings.outline.enabled ? settings.outline.width : 0}
              options={[0, 0.5, 1, 2, 3, 4, 6, 8].map((value) => ({
                value,
                label: value === 0 ? "无" : `${value} px`,
              }))}
              name="text-outline-width"
              change={(value) => {
                const width = selectNumber(value);
                onChange({
                  outline: {
                    ...settings.outline,
                    enabled: width > 0,
                    width: width || settings.outline.width,
                  },
                });
              }}
              popup={popup}
              compactWidth={64}
            />
            <IconToggle
              label="自动反色描边"
              active={
                settings.outline.enabled &&
                normalizeHexColor(settings.outline.color) ===
                  autoContrastOutlineColor(settings.strokeColor)
              }
              onClick={() => {
                const autoColor = autoContrastOutlineColor(settings.strokeColor);
                const isAlreadyAuto =
                  settings.outline.enabled &&
                  normalizeHexColor(settings.outline.color) === autoColor;
                onChange({
                  outline: isAlreadyAuto
                    ? { ...settings.outline, enabled: false }
                    : {
                        enabled: true,
                        color: autoColor,
                        width: settings.outline.width || 1,
                      },
                });
              }}
            >
              <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
                <circle cx="7" cy="7" r="5.2" fill="none" stroke="currentColor" strokeWidth="1.4" />
                <path d="M7 1.8 A5.2 5.2 0 0 1 7 12.2 Z" fill="currentColor" />
              </svg>
            </IconToggle>
            <Divider type="vertical" style={{ margin: "0 2px" }} />
            <IconToggle
              label="文字底色胶囊"
              active={Boolean(settings.textStyle.backdrop)}
              onClick={() =>
                onChange({
                  textStyle: {
                    ...settings.textStyle,
                    backdrop: !settings.textStyle.backdrop,
                  },
                })
              }
            >
              <PaintBucket size={14} />
            </IconToggle>
          </span>
        </>
      )}
    </div>
  );
});
export default ToolOptionsBar;
