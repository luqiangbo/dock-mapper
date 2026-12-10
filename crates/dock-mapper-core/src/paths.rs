//! Standard Windows data, log, and bundled resource path resolution for DockMapper.
//! Preserves 100% path compatibility with existing DockMapper v1 installations.

use std::path::PathBuf;

pub const APP_IDENTIFIER: &str = "com.luqiangbo.dockmapper";

/// Roaming application data directory (`%APPDATA%\com.luqiangbo.dockmapper`).
/// Matches Tauri 2's `app.path().app_data_dir()` on Windows.
pub fn app_data_dir() -> Result<PathBuf, String> {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return Ok(PathBuf::from(appdata).join(APP_IDENTIFIER));
        }
    }
    directories::ProjectDirs::from("com", "luqiangbo", "dockmapper")
        .map(|dirs| dirs.data_dir().to_path_buf())
        .ok_or_else(|| "无法定位应用数据目录".to_string())
}

/// Local application log directory (`%LOCALAPPDATA%\com.luqiangbo.dockmapper\logs`).
/// Matches Tauri 2's `app.path().app_log_dir()` on Windows.
pub fn app_log_dir() -> Result<PathBuf, String> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return Ok(PathBuf::from(local).join(APP_IDENTIFIER).join("logs"));
        }
    }
    Ok(app_data_dir()?.join("logs"))
}

/// Locates the bundled offline INT8 ONNX OCR model directory.
pub fn ocr_resource_dir() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("resources").join("ocr"));
            candidates.push(dir.join("ocr"));
            // Cargo target/{debug,release}/dock-mapper.exe -> repo root/resources/ocr or src-tauri/resources/ocr
            if let Some(target_parent) = dir.parent().and_then(|p| p.parent()) {
                candidates.push(target_parent.join("resources").join("ocr"));
                candidates.push(target_parent.join("src-tauri").join("resources").join("ocr"));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("resources").join("ocr"));
        candidates.push(cwd.join("src-tauri").join("resources").join("ocr"));
    }
    candidates
        .into_iter()
        .find(|root| root.is_dir() && root.join("PP-OCRv6_small_det.onnx").is_file())
        .ok_or_else(|| "内置 OCR 模型缺失，请重新安装 DockMapper。".into())
}
