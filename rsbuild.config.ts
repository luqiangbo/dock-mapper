import { defineConfig } from "@rsbuild/core";
import { pluginReact } from "@rsbuild/plugin-react";
import { pluginSass } from "@rsbuild/plugin-sass";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { randomUUID } from "node:crypto";

// One identity per dev-server/config startup or packaged frontend, stable in HMR.
const defaultsBuildId = randomUUID();

let commit = process.env.DOCKMAPPER_COMMIT ?? "";
if (!commit) {
  try {
    commit = execFileSync("git", ["rev-parse", "HEAD"], {
      encoding: "utf8",
      windowsHide: true,
    }).trim();
  } catch {
    console.warn("无法读取开发提交信息，关于页面将显示提交未知。");
  }
}
const releaseVersion = process.env.DOCKMAPPER_RELEASE_VERSION ?? "";
if (releaseVersion) {
  const cargoVersion = readFileSync("src-tauri/Cargo.toml", "utf8").match(
    /\[package\][\s\S]*?\nversion\s*=\s*"([^"]+)"/,
  )?.[1];
  if (cargoVersion !== releaseVersion || !/^[a-f0-9]{40}$/.test(commit)) {
    throw new Error("发布版本或提交信息与构建源码不一致");
  }
}

export default defineConfig(({ command }) => ({
  plugins: [pluginReact(), pluginSass()],
  // Compile dynamic imports up front; keep runtime loading independent of HMR.
  dev: { lazyCompilation: false },
  source: {
    define: {
      __DOCKMAPPER_DEV_MODE__: JSON.stringify(command === "dev"),
      __DOCKMAPPER_DEFAULTS_BUILD_ID__: JSON.stringify(defaultsBuildId),
      __DOCKMAPPER_BUILD__: JSON.stringify({ releaseVersion, commit }),
    },
    entry: {
      index: "./src/main-entry.tsx",
      screenshot: "./src/screenshot-entry.tsx",
      "quick-paste": "./src/quick-paste-entry.tsx",
      "history-preview": "./src/history-preview-entry.tsx",
      widget: "./src/widget-entry.tsx",
      "key-visualizer-effects": "./src/key-visualizer-effects-entry.tsx",
      "key-visualizer": "./src/key-visualizer-entry.tsx",
      "tray-menu": "./src/tray-menu-entry.tsx",
      "region-capture": "./src/region-capture-entry.tsx",
      "region-capture-frame": "./src/region-capture-frame-entry.tsx",
    },
  },
  html: {
    template({ entryName }) {
      if (entryName === "key-visualizer-effects") return "./key-visualizer-effects.html";
      if (entryName === "widget") {
        return "./widget.html";
      }
      if (entryName === "key-visualizer") {
        return "./key-visualizer.html";
      }
      if (entryName === "screenshot") return "./screenshot.html";
      if (entryName === "quick-paste") return "./quick-paste.html";
      if (entryName === "history-preview") return "./history-preview.html";
      if (entryName === "tray-menu") return "./tray-menu.html";
      if (entryName === "region-capture") return "./region-capture.html";
      if (entryName === "region-capture-frame") return "./region-capture-frame.html";
      return "./index.html";
    },
  },
  output: {
    // The HTML and its entry must refer to the same compilation after dev reloads.
    // Production already uses this pattern; enable it for development as well.
    filename: { js: "[name].[contenthash:10].js" },
  },
  server: {
    headers: { "Cache-Control": "no-store" },
    host: "127.0.0.1",
    port: 21420,
    strictPort: true,
  },
}));
