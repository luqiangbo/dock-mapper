import { describe, expect, it, vi } from "vitest";
import {
  consumeEscapeForArrow,
  consumeEscapeForTransientPanel,
  overlayKeyAction,
} from "./useOverlayKeyboard";
const options: Parameters<typeof overlayKeyAction>[1] = {
  blocked: false,
  tool: "arrow",
  phase: "editing",
  hasSelectedText: false,
  hasSelectedNumber: false,
  hasSelectedRaster: false,
  shotReady: true,
  busy: false,
  editorActive: true,
  copyPickerHex: vi.fn(),
  exitPicker: vi.fn(),
  clearSelection: vi.fn(),
  returnToSelect: vi.fn(),
  deleteSelection: vi.fn(),
  cancel: vi.fn(),
  undo: vi.fn(),
  redo: vi.fn(),
  confirm: vi.fn(),
};
const event = (key: string, control = false) => ({
  key,
  ctrlKey: control,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  isComposing: false,
});
describe("截图宿主快捷键", () => {
  it("选中截图文字时复制文字，清除文字选区后恢复复制图片", () => {
    expect(overlayKeyAction(event("c", true), { ...options, selectedOcrText: () => "文字" })).toBe(
      "copy-ocr-selection",
    );
    expect(overlayKeyAction(event("c", true), { ...options, selectedOcrText: () => "" })).toBe(
      "confirm",
    );
  });
  it("保存和贴图仅在图片就绪时响应", () => {
    const output = { ...options, save: vi.fn(), pin: vi.fn() };
    expect(overlayKeyAction(event("s", true), output)).toBe("save");
    expect(overlayKeyAction(event("t", true), output)).toBe("pin");
    expect(overlayKeyAction(event("s", true), { ...output, shotReady: false })).toBeNull();
  });
  it("Shift 加数字及对应符号切换同一个工具", () => {
    const tools = { ...options, changeTool: vi.fn() };
    expect(overlayKeyAction({ ...event("3"), shiftKey: true }, tools)).toBe("tool:arrow");
    expect(overlayKeyAction({ ...event("#"), shiftKey: true }, tools)).toBe("tool:arrow");
    expect(overlayKeyAction({ ...event(")"), shiftKey: true }, tools)).toBeNull();
    expect(overlayKeyAction({ ...event("0"), shiftKey: true }, tools)).toBeNull();
    expect(overlayKeyAction({ ...event("2"), shiftKey: true }, tools)).toBeNull();
    expect(overlayKeyAction({ ...event("@"), shiftKey: true }, tools)).toBeNull();
  });
  it("选中标注对象后 Ctrl+C 留给对象复制", () => {
    expect(overlayKeyAction(event("c", true), { ...options, hasEditorSelection: true })).toBeNull();
  });
  it("Esc 拥有最高优先级，菜单打开、文字编辑、选中对象或切换工具时均直接退出截图", () => {
    expect(
      overlayKeyAction(
        event("Escape"),
        { ...options, blocked: true, hasEditorSelection: true, isEditingText: () => true },
        true,
      ),
    ).toBe("cancel");
    expect(overlayKeyAction({ ...event("Escape"), isComposing: true }, options)).toBe("cancel");
    expect(overlayKeyAction(event("Escape"), { ...options, tool: "arrow" })).toBe("cancel");
    expect(overlayKeyAction(event("Escape"), { ...options, tool: "picker" })).toBe("cancel");
    expect(overlayKeyAction(event("Escape"), { ...options, hasEditorSelection: true })).toBe(
      "cancel",
    );
    expect(overlayKeyAction(event("Escape"), { ...options, busy: true })).toBe("cancel");
  });
  it("Ctrl+C 复制整图，输入框或文字编辑中保留文本复制", () => {
    expect(overlayKeyAction(event("c", true), options)).toBe("confirm");
    expect(overlayKeyAction(event("c", true), options, true)).toBeNull();
    expect(
      overlayKeyAction(event("c", true), { ...options, isEditingText: () => true }),
    ).toBeNull();
    expect(overlayKeyAction(event("c", true), { ...options, busy: true })).toBeNull();
  });
  it("重做和撤销分派给同一编辑器动作", () => {
    expect(overlayKeyAction(event("z", true), options)).toBe("undo");
    expect(overlayKeyAction({ ...event("z", true), shiftKey: true }, options)).toBe("redo");
    expect(overlayKeyAction(event("y", true), options)).toBe("redo");
  });
  it("悬停译文块时 C 复制译文、Shift+C 复制原文，离开或选字后恢复默认快捷键", () => {
    const pair = { original: "Preferences", translated: "首选项" };
    const withHover = {
      ...options,
      tool: "select",
      ocr: vi.fn(),
      hoveredTranslationPair: () => pair,
    };
    expect(overlayKeyAction(event("c"), withHover)).toBe("copy-hovered-translated");
    expect(overlayKeyAction({ ...event("c"), shiftKey: true }, withHover)).toBe(
      "copy-hovered-original",
    );

    const withoutHover = {
      ...withHover,
      hoveredTranslationPair: () => null,
    };
    expect(overlayKeyAction(event("c"), withoutHover)).toBeNull();
    expect(overlayKeyAction({ ...event("c"), shiftKey: true }, withoutHover)).toBe("ocr");

    expect(
      overlayKeyAction(event("c"), { ...withHover, selectedOcrText: () => "选中文字" }),
    ).toBeNull();
    expect(overlayKeyAction(event("c"), { ...withHover, tool: "picker" })).toBeNull();
  });

  it("译文显示时 Ctrl+Shift+C 复制全部译文，无译文时保持原有复制截图行为", () => {
    const withAll = { ...options, canCopyAllTranslation: true };
    expect(overlayKeyAction({ ...event("c", true), shiftKey: true }, withAll)).toBe(
      "copy-all-translation",
    );
    expect(overlayKeyAction(event("c", true), withAll)).toBe("confirm");
    expect(overlayKeyAction({ ...event("c", true), shiftKey: true }, options)).toBe("confirm");
  });

  it("绘制箭头期间 Esc 优先取消手势并阻止传播，取消后再次 Esc 沿用退出逻辑", () => {
    let activeArrow = true;
    const cancelArrow = vi.fn(() => {
      if (!activeArrow) return false;
      activeArrow = false;
      return true;
    });
    const firstEscape = {
      key: "Escape",
      preventDefault: vi.fn(),
      stopImmediatePropagation: vi.fn(),
    };
    expect(consumeEscapeForArrow(firstEscape, cancelArrow)).toBe(true);
    expect(firstEscape.preventDefault).toHaveBeenCalledOnce();
    expect(firstEscape.stopImmediatePropagation).toHaveBeenCalledOnce();

    const secondEscape = {
      key: "Escape",
      preventDefault: vi.fn(),
      stopImmediatePropagation: vi.fn(),
    };
    expect(consumeEscapeForArrow(secondEscape, cancelArrow)).toBe(false);
    expect(secondEscape.preventDefault).not.toHaveBeenCalled();
    expect(overlayKeyAction(event("Escape"), options)).toBe("cancel");
    expect(overlayKeyAction(event("Escape"), { ...options, tool: "select" })).toBe("cancel");
  });

  it("二维码或 OCR 临时面板打开时 Esc 直接退出截图", () => {
    let panelOpen = true;
    const dismissTransientPanel = vi.fn(() => {
      if (!panelOpen) return false;
      panelOpen = false;
      return true;
    });
    const firstEscape = {
      key: "Escape",
      preventDefault: vi.fn(),
      stopImmediatePropagation: vi.fn(),
    };
    expect(consumeEscapeForTransientPanel(firstEscape, dismissTransientPanel)).toBe(true);
    expect(firstEscape.preventDefault).toHaveBeenCalledOnce();
    expect(firstEscape.stopImmediatePropagation).toHaveBeenCalledOnce();

    const secondEscape = {
      key: "Escape",
      preventDefault: vi.fn(),
      stopImmediatePropagation: vi.fn(),
    };
    expect(consumeEscapeForTransientPanel(secondEscape, dismissTransientPanel)).toBe(false);
    expect(secondEscape.preventDefault).not.toHaveBeenCalled();
    expect(overlayKeyAction(event("Escape"), options)).toBe("cancel");
    expect(overlayKeyAction(event("Escape"), { ...options, tool: "picker" })).toBe("cancel");
    expect(overlayKeyAction(event("Escape"), { ...options, tool: "select" })).toBe("cancel");
  });

  it("编辑阶段支持直觉单键切换标注工具，输入文字时不误触发", () => {
    const tools = { ...options, changeTool: vi.fn() };
    expect(overlayKeyAction(event("v"), tools)).toBe("tool:select");
    expect(overlayKeyAction(event("r"), tools)).toBe("tool:rect");
    expect(overlayKeyAction(event("o"), tools)).toBe("tool:ellipse");
    expect(overlayKeyAction(event("a"), tools)).toBe("tool:arrow");
    expect(overlayKeyAction(event("l"), tools)).toBe("tool:line");
    expect(overlayKeyAction(event("p"), tools)).toBe("tool:pen");
    expect(overlayKeyAction(event("m"), tools)).toBe("tool:mosaic");
    expect(overlayKeyAction(event("t"), tools)).toBe("tool:text");
    expect(overlayKeyAction(event("n"), tools)).toBe("tool:number");
    expect(overlayKeyAction(event("e"), tools)).toBe("tool:eraser");
    expect(overlayKeyAction(event("i"), tools)).toBe("tool:picker");
    // 输入框或文字编辑中不触发单键切换
    expect(overlayKeyAction(event("r"), tools, true)).toBeNull();
    expect(overlayKeyAction(event("r"), { ...tools, isEditingText: () => true })).toBeNull();
    // 带 Ctrl 修饰键时不走单键切换
    expect(overlayKeyAction(event("t", true), { ...tools, pin: vi.fn() })).toBe("pin");
  });
});
