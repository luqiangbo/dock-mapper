import { useEffect } from "react";

interface Options {
  blocked: boolean;
  tool: string | null;
  phase: string;
  hasSelectedText: boolean;
  hasSelectedNumber: boolean;
  hasSelectedRaster: boolean;
  shotReady: boolean;
  busy: boolean;
  editorActive?: boolean;
  hasEditorSelection?: boolean;
  isEditingText?: () => boolean;
  dismissTransientPanel?: () => boolean;
  copyPickerHex: () => void;
  exitPicker: () => void;
  cancelArrow?: () => boolean;
  clearSelection: () => void;
  returnToSelect: () => void;
  deleteSelection: () => void;
  cancel: () => void;
  undo: () => void;
  redo: () => void;
  confirm: () => void;
  save?: () => void;
  pin?: () => void;
  ocr?: () => void;
  selectedOcrText?: () => string;
  copyOcrSelection?: (text: string) => void;
  hoveredTranslationPair?: () => { original: string; translated: string } | null;
  copyHoveredTranslation?: (text: string, kind: "translated" | "original") => void;
  canCopyAllTranslation?: boolean;
  copyAllTranslation?: () => void;
  canPeekOriginal?: boolean;
  onPeekOriginalChange?: (peeking: boolean) => void;
  changeTool?: (tool: string) => void;
}

export function consumeEscapeForArrow(
  event: Pick<KeyboardEvent, "key" | "preventDefault" | "stopImmediatePropagation">,
  cancelArrow?: () => boolean,
): boolean {
  if (event.key !== "Escape" || !cancelArrow?.()) return false;
  event.preventDefault();
  event.stopImmediatePropagation();
  return true;
}

export function consumeEscapeForTransientPanel(
  event: Pick<KeyboardEvent, "key" | "preventDefault" | "stopImmediatePropagation">,
  dismissTransientPanel?: () => boolean,
): boolean {
  if (event.key !== "Escape" || !dismissTransientPanel?.()) return false;
  event.preventDefault();
  event.stopImmediatePropagation();
  return true;
}

export function overlayKeyAction(
  event: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey" | "isComposing">,
  options: Options,
  textInput = false,
):
  | "cancel"
  | "clear"
  | "exit-picker"
  | "exit-tool"
  | "confirm"
  | "undo"
  | "redo"
  | "picker"
  | "save"
  | "pin"
  | "ocr"
  | "copy-ocr-selection"
  | "copy-hovered-translated"
  | "copy-hovered-original"
  | "copy-all-translation"
  | `tool:${string}`
  | null {
  if (event.key === "Escape") return "cancel";
  if (event.isComposing || event.key === "Process") return null;
  if (textInput || options.isEditingText?.()) return null;
  if (options.blocked) return null;
  if (options.busy) return null;
  const modifier = event.ctrlKey || event.metaKey;
  const key = event.key.toLowerCase();
  if (modifier && key === "c" && options.selectedOcrText?.()) return "copy-ocr-selection";
  if (
    modifier &&
    event.shiftKey &&
    !event.altKey &&
    key === "c" &&
    options.phase === "editing" &&
    options.shotReady &&
    options.canCopyAllTranslation
  ) {
    return "copy-all-translation";
  }
  if (modifier && key === "c")
    return options.phase === "editing" && options.shotReady && !options.hasEditorSelection
      ? "confirm"
      : null;
  if (options.phase === "editing" && options.shotReady) {
    if (modifier && !event.shiftKey && key === "s" && options.save) return "save";
    if (modifier && !event.shiftKey && key === "t" && options.pin) return "pin";
    if (
      !modifier &&
      !event.altKey &&
      key === "c" &&
      options.tool !== "picker" &&
      !options.selectedOcrText?.() &&
      options.hoveredTranslationPair?.()
    ) {
      return event.shiftKey ? "copy-hovered-original" : "copy-hovered-translated";
    }
    if (!modifier && !event.altKey && event.shiftKey && key === "c" && options.ocr) return "ocr";
    if (!modifier && !event.altKey && event.shiftKey && options.changeTool) {
      const tools: Record<string, string> = {
        "1": "rect",
        "!": "rect",
        "3": "arrow",
        "#": "arrow",
        "4": "number",
        $: "number",
        "5": "pen",
        "%": "pen",
        "6": "highlight",
        "^": "highlight",
        "7": "mosaic",
        "&": "mosaic",
        "8": "text",
        "*": "text",
        "9": "eraser",
        "(": "eraser",
      };
      if (tools[key]) return `tool:${tools[key]}`;
    }
    if (!modifier && !event.altKey && !event.shiftKey && options.tool !== "picker" && options.changeTool) {
      const singleKeyTools: Record<string, string> = {
        v: "select",
        r: "rect",
        o: "ellipse",
        a: "arrow",
        l: "line",
        p: "pen",
        m: "mosaic",
        t: "text",
        n: "number",
        e: "eraser",
        i: "picker",
      };
      if (singleKeyTools[key]) return `tool:${singleKeyTools[key]}`;
    }
  }
  if (modifier && key === "z" && options.phase === "editing")
    return event.shiftKey ? "redo" : "undo";
  if (modifier && key === "y" && options.phase === "editing") return "redo";
  if (event.key === "Enter" && options.phase === "editing" && options.shotReady) return "confirm";
  // The active pixel-picker owns C/Space/arrows, including its locked sample.
  return null;
}
export function useOverlayKeyboard(options: Options): void {
  useEffect(() => {
    let composing = false;
    const beginComposition = () => {
      composing = true;
    };
    const endComposition = () => {
      composing = false;
    };
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        options.cancelArrow?.();
        options.cancel();
        return;
      }
      if (event.isComposing || event.keyCode === 229) return;
      if (composing) return;
      const target = event.target;
      if (
        event.key === "Enter" &&
        target instanceof Element &&
        target.closest("[data-picker-controls]")
      )
        return;
      const textInput =
        target instanceof Element &&
        Boolean(target.closest('input, textarea, [contenteditable="true"]'));
      if (
        (event.code === "Space" || event.key === " ") &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        !textInput &&
        !options.isEditingText?.() &&
        !options.blocked &&
        options.tool !== "picker" &&
        options.canPeekOriginal
      ) {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!event.repeat) options.onPeekOriginalChange?.(true);
        return;
      }
      const action = overlayKeyAction(event, options, textInput);
      if (!action) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (action === "cancel") options.cancel();
      else if (action === "clear") options.clearSelection();
      else if (action === "exit-picker") options.exitPicker();
      else if (action === "exit-tool") options.returnToSelect();
      else if (action === "confirm") options.confirm();
      else if (action === "undo") options.undo();
      else if (action === "redo") options.redo();
      else if (action === "save") options.save?.();
      else if (action === "pin") options.pin?.();
      else if (action === "ocr") options.ocr?.();
      else if (action === "copy-ocr-selection")
        options.copyOcrSelection?.(options.selectedOcrText?.() ?? "");
      else if (action === "copy-all-translation") options.copyAllTranslation?.();
      else if (action === "copy-hovered-translated") {
        const pair = options.hoveredTranslationPair?.();
        if (pair) options.copyHoveredTranslation?.(pair.translated, "translated");
      } else if (action === "copy-hovered-original") {
        const pair = options.hoveredTranslationPair?.();
        if (pair) options.copyHoveredTranslation?.(pair.original, "original");
      } else if (action.startsWith("tool:")) options.changeTool?.(action.slice(5));
      else options.copyPickerHex();
    };
    const onKeyUp = (event: KeyboardEvent): void => {
      if ((event.code === "Space" || event.key === " ") && options.canPeekOriginal) {
        options.onPeekOriginalChange?.(false);
      }
    };
    const onBlur = (): void => {
      composing = false;
      if (options.canPeekOriginal) options.onPeekOriginalChange?.(false);
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("blur", onBlur);
    window.addEventListener("compositionstart", beginComposition, true);
    window.addEventListener("compositionend", endComposition, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("compositionstart", beginComposition, true);
      window.removeEventListener("compositionend", endComposition, true);
    };
  }, [options]);
}
