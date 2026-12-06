import { useEffect, useLayoutEffect, useReducer, useRef, useState } from "react";
import { Spin } from "antd";
import CaptureNotice from "../components/CaptureNotice";
import { formatPickerColor, type ColorCopyFormat, type PickerSample } from "../components/pickerColor";
import {
  INITIAL_PICKER_STATE,
  pickerKeyAction,
  pickerReducer,
  type PixelPoint,
} from "../components/pickerState";
import { PickerPanel } from "../components/PickerPanel";
import type { AnnotationElement } from "./annotationModel";
import { renderAnnotationsToCanvas } from "./annotationRenderer";

interface NativePickerOverlayProps {
  base: HTMLCanvasElement;
  elements: readonly AnnotationElement[];
  originX: number;
  originY: number;
  format: ColorCopyFormat;
  keyboardBlocked?: boolean;
  onCopyColor: (color: string, formatted: string) => Promise<void>;
}

export default function NativePickerOverlay({
  base,
  elements,
  originX,
  originY,
  format,
  keyboardBlocked = false,
  onCopyColor,
}: NativePickerOverlayProps) {
  const [state, dispatch] = useReducer(pickerReducer, INITIAL_PICKER_STATE);
  const [image, setImage] = useState<HTMLCanvasElement | null>(null);
  const pixelsRef = useRef<ImageData | null>(null);
  const [prepareError, setPrepareError] = useState<string | null>(null);
  const [sampleError, setSampleError] = useState<string | null>(null);
  const [copyError, setCopyError] = useState<string | null>(null);
  const [copying, setCopying] = useState(false);
  const [copied, setCopied] = useState(false);
  const [anchor, setAnchor] = useState<PixelPoint>({ x: 0, y: 0 });
  const rootRef = useRef<HTMLDivElement | null>(null);
  const activeRef = useRef(true);
  const copyingRef = useRef(false);
  const latestRef = useRef({ state, image, format, onCopyColor });
  latestRef.current = { state, image, format, onCopyColor };

  useEffect(() => {
    activeRef.current = true;
    return () => {
      activeRef.current = false;
    };
  }, []);

  useEffect(() => {
    try {
      const composite = document.createElement("canvas");
      composite.width = base.width;
      composite.height = base.height;
      const ctx = composite.getContext("2d", { willReadFrequently: true });
      if (!ctx) throw new Error("取色画布不可用");
      ctx.drawImage(base, 0, 0);
      if (elements.length > 0) {
        const annot = document.createElement("canvas");
        annot.width = base.width;
        annot.height = base.height;
        renderAnnotationsToCanvas(annot, elements, originX, originY, null, undefined, null, base);
        ctx.drawImage(annot, 0, 0);
      }
      pixelsRef.current =
        composite.width > 0 && composite.height > 0
          ? ctx.getImageData(0, 0, composite.width, composite.height)
          : null;
      setImage(composite);
      setPrepareError(null);
      setCopied(false);
    } catch (error) {
      pixelsRef.current = null;
      setImage(null);
      setPrepareError(String(error));
    }
  }, [base, elements, originX, originY]);

  useEffect(() => {
    setCopied(false);
    setCopyError(null);
  }, [state.point?.x, state.point?.y, format, image]);

  const sampleAt = (source: HTMLCanvasElement, point: PixelPoint): PickerSample => {
    const cached = pixelsRef.current;
    let red: number;
    let green: number;
    let blue: number;
    if (
      cached &&
      cached.width === source.width &&
      cached.height === source.height &&
      point.x >= 0 &&
      point.y >= 0 &&
      point.x < cached.width &&
      point.y < cached.height
    ) {
      const offset = (point.y * cached.width + point.x) * 4;
      red = cached.data[offset];
      green = cached.data[offset + 1];
      blue = cached.data[offset + 2];
    } else {
      const ctx = source.getContext("2d", { willReadFrequently: true });
      if (!ctx) throw new Error("取色画布不可用");
      [red, green, blue] = ctx.getImageData(point.x, point.y, 1, 1).data;
    }
    const hex = [red, green, blue]
      .map((value) => value.toString(16).padStart(2, "0"))
      .join("")
      .toUpperCase();
    return { hex, red, green, blue, imageX: point.x, imageY: point.y, left: 0, top: 0 };
  };

  const [sample, setSample] = useState<PickerSample | null>(null);
  useLayoutEffect(() => {
    setSampleError(null);
    if (!image || !state.point) {
      setSample(null);
      return;
    }
    try {
      setSample(sampleAt(image, state.point));
    } catch (error) {
      setSample(null);
      setSampleError(String(error));
    }
  }, [image, state.point?.x, state.point?.y]);

  const copy = () => {
    const current = latestRef.current;
    if (
      current.state.mode !== "locked" ||
      !current.state.point ||
      !current.image ||
      copyingRef.current
    )
      return;
    let next: PickerSample;
    try {
      next = sampleAt(current.image, current.state.point);
    } catch (error) {
      setCopyError(`读取像素失败：${String(error)}`);
      return;
    }
    const formatted = formatPickerColor(next, current.format);
    copyingRef.current = true;
    setCopying(true);
    setCopyError(null);
    void current
      .onCopyColor(`#${next.hex}`, formatted)
      .then(() => {
        if (activeRef.current) setCopied(true);
      })
      .catch((error) => {
        if (activeRef.current) setCopyError(`复制颜色失败：${String(error)}`);
      })
      .finally(() => {
        copyingRef.current = false;
        if (activeRef.current) setCopying(false);
      });
  };

  useEffect(() => {
    if (keyboardBlocked) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") return;
      const target = event.target;
      const textInput =
        target instanceof Element &&
        Boolean(target.closest('input, textarea, [contenteditable="true"]'));
      const button =
        target instanceof Element && Boolean(target.closest('button, [role="button"]'));
      const action = pickerKeyAction(event, textInput, button, keyboardBlocked);
      if (!action) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (action === "copy") {
        copy();
        return;
      }
      if (action === "toggle") {
        dispatch({ type: "toggle" });
        return;
      }
      const delta =
        action === "up"
          ? { dx: 0, dy: -1 }
          : action === "down"
            ? { dx: 0, dy: 1 }
            : action === "left"
              ? { dx: -1, dy: 0 }
              : { dx: 1, dy: 0 };
      dispatch({
        type: "nudge",
        dx: delta.dx,
        dy: delta.dy,
        width: base.width,
        height: base.height,
      });
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [base.width, base.height, keyboardBlocked]);

  const pointFromClient = (clientX: number, clientY: number): PixelPoint | null => {
    const rect = rootRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0 || rect.height <= 0) return null;
    const x = Math.max(0, Math.min(base.width - 1, Math.floor(((clientX - rect.left) / rect.width) * base.width)));
    const y = Math.max(0, Math.min(base.height - 1, Math.floor(((clientY - rect.top) / rect.height) * base.height)));
    return { x, y };
  };

  return (
    <div
      ref={rootRef}
      className="screenshot-special-layer screenshot-picker-layer"
      onPointerMove={(event) => {
        const pt = pointFromClient(event.clientX, event.clientY);
        if (!pt) return;
        setAnchor({ x: event.clientX, y: event.clientY });
        dispatch({ type: "hover", point: pt, width: base.width, height: base.height });
      }}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        const pt = pointFromClient(event.clientX, event.clientY);
        if (!pt) return;
        setAnchor({ x: event.clientX, y: event.clientY });
        dispatch({ type: "lock", point: pt, width: base.width, height: base.height });
      }}
    >
      {!image && !prepareError && (
        <CaptureNotice progress>
          <Spin size="small" />
          正在准备取色画布…
        </CaptureNotice>
      )}
      {(prepareError || sampleError) && (
        <CaptureNotice error>{prepareError || sampleError}</CaptureNotice>
      )}
      {image && sample && state.point && (
        <PickerPanel
          image={image}
          sample={sample}
          formatted={formatPickerColor(sample, format)}
          anchor={anchor}
          locked={state.mode === "locked"}
          copying={copying}
          copied={copied}
          error={copyError}
          nudge={(dx, dy) => dispatch({ type: "nudge", dx, dy, width: base.width, height: base.height })}
          copy={copy}
          follow={() => dispatch({ type: "toggle" })}
        />
      )}
    </div>
  );
}
