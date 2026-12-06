import "./utils/disableBrowserContextMenu";
import { createRoot } from "react-dom/client";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Alert, Button, ConfigProvider, Empty, Input, Spin, theme } from "antd";
import type { InputRef } from "antd";
import { Code, FileText, Image, ScanText, Search } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ThemeProvider, useTheme } from "./ThemeContext";
import { clipboardApi, errorMessage } from "./api/commands";
import { invokeCommand } from "./api/ipc";
import type { ClipboardItem } from "./types";
import { nextPasteIndex } from "./components/quickPasteNavigation";
import "./global.scss";
import "./quick-paste.scss";

function itemIcon(item: ClipboardItem) {
  if (item.kind === "code") return <Code size={14} />;
  if (item.kind === "image") return <Image size={14} />;
  if (item.kind === "ocr") return <ScanText size={14} />;
  return <FileText size={14} />;
}

function itemLabel(item: ClipboardItem): string {
  if (item.kind === "image") {
    return `图片 · ${item.width ?? "?"}×${item.height ?? "?"}`;
  }
  return item.preview.replace(/\s+/g, " ").trim() || "(空白文本)";
}

function QuickPasteContent() {
  const { resolved, accentColor } = useTheme();
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<ClipboardItem[]>([]);
  const [index, setIndex] = useState(0);
  const [initialLoading, setInitialLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [loadError, setLoadError] = useState("");
  const [notice, setNotice] = useState("");
  const [retry, setRetry] = useState(0);
  const submitting = useRef(false);
  const selectedRef = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<InputRef>(null);

  const antdTheme = useMemo(
    () => ({
      algorithm: resolved === "dark" ? theme.darkAlgorithm : theme.defaultAlgorithm,
      token: { colorPrimary: accentColor, borderRadius: 8 },
    }),
    [resolved, accentColor],
  );

  // Refresh & reset when the shortcut re-focuses an already-open popup.
  useEffect(() => {
    let active = true;
    const unlistenPromise = listen("quick-paste-opened", () => {
      if (!active) return;
      setQuery("");
      setNotice("");
      setLoadError("");
      setRetry((n) => n + 1);
      inputRef.current?.focus();
    });
    return () => {
      active = false;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  // Auto-dismiss when clicking outside the popup (unless an action is in flight).
  useEffect(() => {
    const onBlur = () => {
      if (!submitting.current) {
        void getCurrentWindow().close();
      }
    };
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, []);

  useEffect(() => {
    let active = true;
    const timer = window.setTimeout(
      () => {
        setLoadError("");
        void clipboardApi
          .list("all", query, 60)
          .then((rows) => {
            if (!active) return;
            setItems(rows);
            setIndex(0);
          })
          .catch((reason) => {
            if (!active) return;
            setItems([]);
            setLoadError(errorMessage(reason));
          })
          .finally(() => {
            if (active) setInitialLoading(false);
          });
      },
      query ? 70 : 0,
    );
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [query, retry]);

  useEffect(() => {
    selectedRef.current?.scrollIntoView({ block: "nearest" });
  }, [index]);

  const paste = useCallback(
    async (item?: ClipboardItem) => {
      if (!item || initialLoading || submitting.current) return;
      submitting.current = true;
      setBusy(true);
      setLoadError("");
      setNotice("");
      try {
        const pasted = await invokeCommand("quick_paste_item", { id: item.id });
        if (pasted) {
          await getCurrentWindow().close();
        } else {
          setNotice("已复制到系统剪贴板，请切回目标窗口按 Ctrl+V 手动粘贴。");
        }
      } catch (reason) {
        setLoadError(errorMessage(reason));
      } finally {
        submitting.current = false;
        setBusy(false);
      }
    },
    [initialLoading],
  );

  return (
    <ConfigProvider theme={antdTheme}>
      <main
        className="quick-paste-shell"
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Escape") {
            e.preventDefault();
            if (!busy) void getCurrentWindow().close();
            return;
          }
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            setIndex((i) => nextPasteIndex(i, e.key === "ArrowDown" ? 1 : -1, items.length));
            return;
          }
          if (e.key === "Enter" && items[index]) {
            e.preventDefault();
            void paste(items[index]);
          }
        }}
      >
        <Input
          ref={inputRef}
          autoFocus
          allowClear
          prefix={<Search size={14} />}
          aria-label="搜索剪贴板"
          placeholder="搜索剪贴板历史…"
          value={query}
          disabled={busy}
          onChange={(e) => {
            setNotice("");
            setQuery(e.target.value);
          }}
        />

        {loadError && (
          <Alert
            type="error"
            showIcon
            title={loadError}
            action={
              <Button size="small" onClick={() => setRetry((n) => n + 1)}>
                重试
              </Button>
            }
          />
        )}

        {notice && <Alert type="info" showIcon title={notice} />}

        {initialLoading ? (
          <div className="quick-paste-state">
            <Spin />
          </div>
        ) : items.length === 0 ? (
          <div className="quick-paste-state">
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={query ? "没有匹配的剪贴板记录" : "暂无剪贴板记录"}
            />
          </div>
        ) : (
          <div className="quick-paste-list" role="listbox" aria-label="剪贴板记录">
            {items.map((item, i) => {
              const active = i === index;
              return (
                <button
                  key={item.id}
                  ref={active ? selectedRef : undefined}
                  type="button"
                  role="option"
                  aria-selected={active}
                  disabled={busy}
                  className={`quick-paste-item${active ? " is-active" : ""}`}
                  onMouseEnter={() => setIndex(i)}
                  onClick={() => void paste(item)}
                >
                  <span className="quick-paste-item__icon">{itemIcon(item)}</span>
                  <span className="quick-paste-item__text">{itemLabel(item)}</span>
                </button>
              );
            })}
          </div>
        )}

        <footer className="quick-paste-footer">
          <span>↑↓ 选择 · Enter 粘贴 · Esc 关闭</span>
          <span>{items.length} 条记录</span>
        </footer>
      </main>
    </ConfigProvider>
  );
}

createRoot(document.getElementById("root")!).render(
  <ThemeProvider>
    <QuickPasteContent />
  </ThemeProvider>,
);
