use ocr_translate::{OcrService, resolve_resource_dir};

#[cfg(windows)]
fn loaded_module(name: &str) -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetModuleFileNameW(module: *mut std::ffi::c_void, path: *mut u16, size: u32) -> u32;
    }
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let mut path = vec![0u16; 32768];
    let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    assert!(
        len > 0 && (len as usize) < path.len(),
        "无法读取已加载模块路径"
    );
    Some(String::from_utf16_lossy(&path[..len as usize]))
}

/// Explicitly opt in: this loads the actual bundled models and runs CPU inference.
#[tokio::test]
#[ignore = "真实 PP-OCRv6_small 推理，显式使用 --ignored --nocapture 运行"]
async fn model_recognizes_local_image_with_physical_pixel_bounds() {
    let root = resolve_resource_dir().unwrap();
    println!("model_dir={}", root.display());
    let image = include_bytes!("fixtures/ocr-sample.png");
    let result = OcrService::new()
        .unwrap()
        .recognize(image.to_vec())
        .await
        .unwrap();
    println!("OCR text: {}", result.text);
    println!("all_blocks={:?}", result.blocks);
    assert!(result.text.contains("2026"), "未识别出完整年份");
    assert!(result.text.contains("DockMapper"), "未识别出英文产品名");
    assert!(
        result.text.contains("本地文字识别测试"),
        "未识别出完整中文行"
    );
    assert!(result.blocks.len() >= 3);
    for block in &result.blocks {
        println!("block={block:?}");
        assert!(!block.text.trim().is_empty());
        assert!(block.confidence.is_finite() && block.confidence > 0.45);
        assert!(
            [block.x, block.y, block.width, block.height]
                .iter()
                .all(|v| v.is_finite())
        );
        assert!(block.x >= 0.0 && block.y >= 0.0 && block.width > 0.0 && block.height > 0.0);
        assert!(block.x + block.width <= 701.0 && block.y + block.height <= 311.0);
    }
    #[cfg(windows)]
    for name in [
        "onnxruntime.dll",
        "DirectML.dll",
        "onnxruntime_providers_shared.dll",
    ] {
        println!(
            "runtime_module {name}: {}",
            loaded_module(name).unwrap_or_else(|| "未加载为独立 DLL".into())
        );
    }
}
