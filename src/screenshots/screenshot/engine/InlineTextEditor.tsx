import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { TextStyle } from "../components/annotationTypes";
import {
  resolveCanvasFontFamily,
  textBackdropColors,
  textLineHeight,
} from "./annotationRenderer";

interface InlineTextEditorProps {
  value: string;
  x: number;
  y: number;
  containerWidth: number;
  containerHeight: number;
  scaleX: number;
  scaleY: number;
  style: TextStyle;
  onChange: (value: string) => void;
  onMove: (deltaClientX: number, deltaClientY: number) => void;
  onStyleChange: (patch: Partial<TextStyle>) => void;
  onCommit: (value: string) => void;
  onCancel: () => void;
}

const TOOLBAR_CONTROL_SELECTOR =
  ".tool-options, .wx-toolbar, .ant-select-dropdown, .ant-color-picker, .ant-popover, .ant-dropdown";

export default function InlineTextEditor({
  value,
  x,
  y,
  containerWidth,
  containerHeight,
  scaleX,
  scaleY,
  style,
  onChange,
  onMove,
  onStyleChange,
  onCommit,
  onCancel,
}: InlineTextEditorProps) {
  const ref = useRef<HTMLTextAreaElement | null>(null);
  const composingRef = useRef(false);
  const committedRef = useRef(false);
  const blurArmedRef = useRef(false);
  const dragRef = useRef<{ pointerId: number; lastX: number; lastY: number } | null>(null);
  const [ctrlHeld, setCtrlHeld] = useState(false);
  const [boxSize, setBoxSize] = useState({ width: 72, height: 32 });

  useEffect(() => {
    blurArmedRef.current = false;
    const focusNow = () => {
      const el = ref.current;
      if (!el) return;
      el.focus({ preventScroll: true });
      el.setSelectionRange(el.value.length, el.value.length);
    };
    focusNow();
    const raf = requestAnimationFrame(() => {
      focusNow();
      blurArmedRef.current = true;
    });
    return () => cancelAnimationFrame(raf);
  }, []);

  // Track Ctrl/Meta key for PS-style "hold Ctrl to drag text" cursor feedback
  useEffect(() => {
    const down = (event: KeyboardEvent) => {
      if (event.key === "Control" || event.key === "Meta") setCtrlHeld(true);
    };
    const up = (event: KeyboardEvent) => {
      if (event.key === "Control" || event.key === "Meta") setCtrlHeld(false);
    };
    const reset = () => setCtrlHeld(false);
    window.addEventListener("keydown", down, true);
    window.addEventListener("keyup", up, true);
    window.addEventListener("blur", reset);
    return () => {
      window.removeEventListener("keydown", down, true);
      window.removeEventListener("keyup", up, true);
      window.removeEventListener("blur", reset);
    };
  }, []);

  const lineHeightCss = textLineHeight(style.fontSize) * scaleY;
  const lineCount = Math.max(1, (value || "").split("\n").length);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.width = "1px";
    el.style.height = "1px";
    const minW = Math.max(64, Math.ceil(style.fontSize * scaleX * 1.8));
    const maxAllowedW = containerWidth > 40 ? Math.max(minW, containerWidth - 16) : 2000;
    const nextW = Math.min(maxAllowedW, Math.max(Math.ceil(el.scrollWidth) + 6, minW));
    const nextH = Math.max(Math.ceil(el.scrollHeight), Math.ceil(lineCount * lineHeightCss));
    el.style.width = `${nextW}px`;
    el.style.height = `${nextH}px`;
    setBoxSize((prev) =>
      prev.width === nextW && prev.height === nextH ? prev : { width: nextW, height: nextH },
    );
  }, [
    value,
    lineCount,
    lineHeightCss,
    style.fontSize,
    style.font,
    style.bold,
    scaleX,
    scaleY,
    containerWidth,
  ]);

  const commit = () => {
    if (committedRef.current) return;
    committedRef.current = true;
    onCommit(ref.current?.value ?? value);
  };

  const backdrop = style.backdrop ? textBackdropColors(style.color) : null;
  const fontSizeCss = style.fontSize * scaleY;
  const padX = backdrop ? 8 * scaleX : 4;
  const padY = backdrop ? 4 * scaleY : 2;
  const totalW = boxSize.width + padX * 2 + 2;
  const totalH = boxSize.height + padY * 2 + 2;
  const clampedLeft =
    containerWidth > 0
      ? Math.max(2, Math.min(Math.max(2, containerWidth - totalW - 2), x - padX))
      : x - padX;
  const clampedTop =
    containerHeight > 0
      ? Math.max(2, Math.min(Math.max(2, containerHeight - totalH - 2), y - padY))
      : y - padY;

  return (
    <textarea
      ref={ref}
      value={value}
      placeholder="输入文字"
      aria-label="编辑标注文字"
      spellCheck={false}
      rows={lineCount}
      onChange={(event) => onChange(event.target.value)}
      onCompositionStart={() => {
        composingRef.current = true;
      }}
      onCompositionEnd={() => {
        composingRef.current = false;
      }}
      onBlur={(event) => {
        if (!blurArmedRef.current || dragRef.current) {
          requestAnimationFrame(() => ref.current?.focus({ preventScroll: true }));
          return;
        }
        const nextFocus = event.relatedTarget;
        if (nextFocus instanceof Element && nextFocus.closest(TOOLBAR_CONTROL_SELECTOR)) {
          return;
        }
        commit();
      }}
      onPointerDown={(event) => {
        event.stopPropagation();
        if ((event.ctrlKey || event.metaKey) && event.button === 0) {
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
          dragRef.current = {
            pointerId: event.pointerId,
            lastX: event.clientX,
            lastY: event.clientY,
          };
        }
      }}
      onPointerMove={(event) => {
        if (!dragRef.current || dragRef.current.pointerId !== event.pointerId) return;
        const dx = event.clientX - dragRef.current.lastX;
        const dy = event.clientY - dragRef.current.lastY;
        dragRef.current.lastX = event.clientX;
        dragRef.current.lastY = event.clientY;
        onMove(dx, dy);
      }}
      onPointerUp={(event) => {
        if (!dragRef.current || dragRef.current.pointerId !== event.pointerId) return;
        dragRef.current = null;
        if (event.currentTarget.hasPointerCapture(event.pointerId)) {
          event.currentTarget.releasePointerCapture(event.pointerId);
        }
        ref.current?.focus({ preventScroll: true });
      }}
      onMouseDown={(event) => event.stopPropagation()}
      onWheel={(event) => {
        if (!(event.ctrlKey || event.metaKey)) return;
        event.preventDefault();
        event.stopPropagation();
        const step = event.deltaY < 0 ? 2 : -2;
        const nextSize = Math.max(10, Math.min(120, style.fontSize + step));
        if (nextSize !== style.fontSize) {
          onStyleChange({ fontSize: nextSize });
        }
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          if (composingRef.current) return;
          committedRef.current = true;
          onCancel();
          return;
        }
        event.stopPropagation();
        if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "b") {
          event.preventDefault();
          onStyleChange({ bold: !style.bold });
          return;
        }
        if (event.key === "Enter") {
          if (composingRef.current) return;
          if (event.ctrlKey || event.metaKey) {
            event.preventDefault();
            const target = event.currentTarget;
            const start = target.selectionStart ?? value.length;
            const end = target.selectionEnd ?? value.length;
            const next = `${value.slice(0, start)}\n${value.slice(end)}`;
            onChange(next);
            requestAnimationFrame(() => {
              target.setSelectionRange(start + 1, start + 1);
            });
            return;
          }
          if (!event.shiftKey) {
            event.preventDefault();
            commit();
          }
        }
      }}
      style={{
        position: "absolute",
        left: clampedLeft,
        top: clampedTop,
        padding: `${padY}px ${padX}px`,
        margin: 0,
        border: backdrop ? `1px solid ${backdrop.border}` : "1px dashed rgba(59,130,246,0.9)",
        borderRadius: backdrop ? `${Math.min(8, lineHeightCss * 0.28)}px` : "3px",
        outline: "none",
        resize: "none",
        overflow: "hidden",
        whiteSpace: "pre",
        background: backdrop ? backdrop.background : "rgba(15, 23, 42, 0.12)",
        color: style.color,
        caretColor: style.color,
        opacity: Math.max(0, Math.min(1, style.opacity / 100)),
        fontFamily: resolveCanvasFontFamily(style.font),
        fontSize: `${fontSizeCss}px`,
        fontWeight: style.bold ? 700 : 400,
        lineHeight: `${lineHeightCss}px`,
        textAlign: style.textAlign,
        paintOrder: "stroke fill",
        WebkitTextStroke:
          style.strokeWidth > 0
            ? `${Math.max(1, style.strokeWidth * 1.4 * scaleY)}px ${style.strokeColor}`
            : undefined,
        cursor: ctrlHeld ? "move" : "text",
        pointerEvents: "auto",
        userSelect: "text",
        zIndex: 25,
        boxSizing: "content-box",
      }}
    />
  );
}
