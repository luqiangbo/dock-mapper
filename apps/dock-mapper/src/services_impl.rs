use app_ui::services::{
    CaptureBridge, OcrOutput, OcrRecognizedBlock, QrDecodedItem, TranslatedBlockItem,
};
use ocr_translate::ocr::{OcrService, decode_qr};
use ocr_translate::translation::{
    BlockTranslationRequest, TranslationBlock, translate_ocr_blocks,
};
use ocr_translate::TranslationService;
use platform_win32::clipboard::listener::ClipboardSink;
use platform_win32::events::ClipboardContent;
use platform_win32::pin::{PinGroup, PinRepository, PinSnapshot};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use storage::clipboard::config::ClipboardConfig as StorageClipboardConfig;
use storage::pin_archive::PinRecord;
use storage::settings::LocalStorage;

/// 将 `platform-win32` 的 `PinRepository` 契约接到 `storage::LocalStorage`（含 `PinArchive::export_image`）。
pub struct StoragePinRepository {
    storage: Arc<LocalStorage>,
}

impl StoragePinRepository {
    pub fn new(storage: Arc<LocalStorage>) -> Self {
        Self { storage }
    }
}

impl PinRepository for StoragePinRepository {
    fn save(&self, snapshot: PinSnapshot) -> Result<(), String> {
        let record = PinRecord {
            id: snapshot.id,
            closed: snapshot.closed,
            x: snapshot.geometry.x,
            y: snapshot.geometry.y,
            width: snapshot.geometry.width,
            height: snapshot.geometry.height,
            base_width: snapshot.base_width,
            base_height: snapshot.base_height,
            scale: snapshot.geometry.scale,
            sequence: snapshot.geometry.sequence,
            opacity: snapshot.options.opacity,
            locked: snapshot.options.locked,
            passthrough: snapshot.options.passthrough,
        };
        self.storage.pins.save(&record, &snapshot.png)
    }

    fn remove(&self, id: &str) -> Result<(), String> {
        self.storage.pins.remove(id)
    }

    fn image_path(&self, id: &str) -> Result<PathBuf, String> {
        self.storage.pins.export_image(id)
    }

    fn groups(&self) -> Result<Vec<PinGroup>, String> {
        let groups = storage::pin_groups::list_groups_in(&self.storage.database)?;
        let mut out = Vec::with_capacity(groups.len());
        for g in groups {
            let member_pin_ids =
                storage::pin_groups::group_member_ids(&self.storage.database, &g.id)?;
            out.push(PinGroup {
                id: g.id,
                name: g.name,
                member_pin_ids,
            });
        }
        Ok(out)
    }

    fn assign_group(&self, id: &str, group: Option<&str>) -> Result<(), String> {
        storage::pin_groups::assign_pin_in(&self.storage.database, id, group)
    }
}

/// 将 `platform-win32::clipboard::listener::ClipboardSink` 接到 `storage::clipboard::store`。
pub fn build_clipboard_sink(
    storage: Arc<LocalStorage>,
    config: Arc<Mutex<StorageClipboardConfig>>,
) -> ClipboardSink {
    let media_dir = storage.root.join("clipboard");
    Arc::new(move |content: ClipboardContent| -> Result<Option<String>, String> {
        let cfg = config
            .lock()
            .map_err(|_| "剪贴板配置锁损坏".to_string())?
            .clone();
        match content {
            ClipboardContent::Text(text) => storage::clipboard::store::record_text(
                &storage.database,
                &text,
                None,
                None,
                &cfg,
                &media_dir,
            )
            .map(|opt| opt.map(|item| item.id)),
            ClipboardContent::Image {
                width,
                height,
                rgba,
            } => {
                let img = image::RgbaImage::from_raw(width, height, rgba)
                    .ok_or_else(|| "剪贴板图像像素长度无效".to_string())?;
                storage::clipboard::store::record_rgba_image(
                    &storage.database,
                    &media_dir,
                    &img,
                    None,
                    &cfg,
                )
                .map(|opt| opt.map(|item| item.id))
            }
        }
    })
}

/// 将 `ocr-translate` 封装为 `app-ui` 的 `CaptureBridge` 窄接口。
pub struct LocalCaptureBridge {
    ocr: Arc<OcrService>,
    translation: Arc<TranslationService>,
    runtime: Arc<tokio::runtime::Runtime>,
}

impl LocalCaptureBridge {
    pub fn new(
        ocr: Arc<OcrService>,
        translation: Arc<TranslationService>,
        runtime: Arc<tokio::runtime::Runtime>,
    ) -> Self {
        Self {
            ocr,
            translation,
            runtime,
        }
    }
}

impl CaptureBridge for LocalCaptureBridge {
    fn recognize_png(&self, png: Vec<u8>) -> Result<OcrOutput, String> {
        let ocr = self.ocr.clone();
        let res = self.runtime.block_on(async move { ocr.recognize(png).await })?;
        Ok(OcrOutput {
            text: res.text,
            blocks: res
                .blocks
                .into_iter()
                .map(|b| OcrRecognizedBlock {
                    text: b.text,
                    confidence: b.confidence,
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                })
                .collect(),
        })
    }

    fn translate_blocks(
        &self,
        blocks: Vec<OcrRecognizedBlock>,
    ) -> Result<Vec<TranslatedBlockItem>, String> {
        let (provider, source, target) = {
            let cfg = self
                .translation
                .config
                .lock()
                .map_err(|_| "翻译配置锁损坏".to_string())?;
            (
                cfg.translation_config.provider,
                cfg.translation_config.source,
                cfg.translation_config.target,
            )
        };
        let req_blocks: Vec<TranslationBlock> = blocks
            .iter()
            .enumerate()
            .map(|(idx, b)| TranslationBlock {
                id: idx as u32,
                text: b.text.clone(),
                fixed_source: None,
            })
            .collect();
        let req = BlockTranslationRequest {
            blocks: req_blocks,
            provider,
            source,
            target,
        };
        let state = self.translation.clone();
        let translated = self
            .runtime
            .block_on(async move { translate_ocr_blocks(&state, req).await })?;
        let mut out = Vec::with_capacity(translated.len());
        for item in translated {
            if let Some(orig) = blocks.get(item.id as usize) {
                if !item.text.trim().is_empty() {
                    out.push(TranslatedBlockItem {
                        rect_px: [orig.x, orig.y, orig.width, orig.height],
                        original: orig.text.clone(),
                        translated: item.text,
                    });
                }
            }
        }
        Ok(out)
    }

    fn decode_qr_png(&self, png: &[u8]) -> Result<Vec<QrDecodedItem>, String> {
        let decoded = decode_qr(png.to_vec())?;
        Ok(decoded
            .codes
            .into_iter()
            .map(|c| QrDecodedItem {
                content: c.content,
                center_x: c.center_x,
                center_y: c.center_y,
            })
            .collect())
    }
}
