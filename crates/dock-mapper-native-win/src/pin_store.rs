//! Local pin ownership and recovery. PNGs are independent of screenshot history.
use dock_mapper_core::config::write_atomic_file;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct PinTransform {
    pub turns: u8,
    pub flip: bool,
}

impl PinTransform {
    pub fn rotate(&mut self) {
        self.turns = (self.turns + 1) % 4;
    }
    pub fn flip_h(&mut self) {
        self.turns = (4 - self.turns) % 4;
        self.flip = !self.flip;
    }
    pub fn flip_v(&mut self) {
        self.turns = (6 - self.turns) % 4;
        self.flip = !self.flip;
    }
    pub fn render(self, base: image::RgbaImage) -> image::RgbaImage {
        let base = if self.flip {
            image::imageops::flip_horizontal(&base)
        } else {
            base
        };
        match self.turns {
            1 => image::imageops::rotate90(&base),
            2 => image::imageops::rotate180(&base),
            3 => image::imageops::rotate270(&base),
            _ => base,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PersistedPinEntry {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_opacity")]
    pub opacity: u8,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub thumbnail: bool,
    #[serde(default)]
    pub transform: PinTransform,
}
fn default_scale() -> f32 {
    1.0
}
fn default_opacity() -> u8 {
    255
}

#[derive(Serialize)]
struct Manifest<'a> {
    version: u32,
    next_id: u64,
    entries: &'a BTreeMap<String, PersistedPinEntry>,
}

pub(crate) struct PinStore {
    pub dir: PathBuf,
    pub entries: BTreeMap<String, PersistedPinEntry>,
    next_id: u64,
    pub problems: Vec<String>,
    blocked: bool,
    legacy: Option<Vec<u8>>,
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl PinStore {
    pub fn protect(&mut self, reason: String) {
        self.blocked = true;
        self.problems.push(reason);
    }
    pub fn load(dir: PathBuf) -> Self {
        let mut store = Self {
            dir,
            entries: BTreeMap::new(),
            next_id: 1,
            problems: Vec::new(),
            blocked: false,
            legacy: None,
        };
        let result = store.read_manifest();
        if let Err(e) = result {
            store.problems.push(e);
            store.blocked = true;
        }
        // Old closed pins still own their PNG names. Never reuse those IDs.
        match std::fs::read_dir(&store.dir) {
            Ok(files) => {
                for file in files {
                    match file {
                        Ok(file) => {
                            if let Some(id) = file.path().file_stem().and_then(|s| s.to_str()) {
                                store.observe_id(id);
                            }
                        }
                        Err(e) => {
                            store.problems.push(format!("读取贴图目录失败：{e}"));
                            store.blocked = true;
                        }
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                store.problems.push(format!("读取贴图目录失败：{e}"));
                store.blocked = true;
            }
        }
        store
    }

    pub fn observe_id(&mut self, id: &str) {
        if let Some(n) = id.strip_prefix("pin-").and_then(|s| s.parse::<u64>().ok()) {
            self.next_id = self.next_id.max(n.saturating_add(1));
        }
    }

    fn read_manifest(&mut self) -> Result<(), String> {
        let raw = match std::fs::read(self.dir.join("manifest.json")) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("读取贴图清单失败：{e}")),
        };
        let json: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|e| format!("贴图清单损坏，已保护原文件：{e}"))?;
        let values: Vec<serde_json::Value> = if let Some(array) = json.as_array() {
            self.legacy = Some(raw);
            array.clone()
        } else {
            if json["version"].as_u64() != Some(2) {
                return Err("贴图清单版本不支持，已保护原文件".into());
            }
            self.next_id = json["next_id"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or("贴图序列无效，已保护原文件")?;
            json["entries"]
                .as_object()
                .ok_or("贴图清单条目无效")?
                .iter()
                .map(|(id, value)| {
                    if value["id"].as_str() != Some(id) {
                        serde_json::Value::Null
                    } else {
                        value.clone()
                    }
                })
                .collect()
        };
        let mut seen = HashSet::new();
        for value in values {
            match serde_json::from_value::<PersistedPinEntry>(value) {
                Ok(entry)
                    if valid_id(&entry.id)
                        && entry.scale.is_finite()
                        && entry.scale > 0.0
                        && entry.transform.turns < 4
                        && seen.insert(entry.id.clone()) =>
                {
                    self.observe_id(&entry.id);
                    self.entries.insert(entry.id.clone(), entry);
                }
                _ => {
                    self.problems.push(
                        "贴图清单有无效或重复条目；有效条目可恢复，修复清单后重试保存".into(),
                    );
                    self.blocked = true;
                }
            }
        }
        Ok(())
    }

    fn write(
        &self,
        entries: &BTreeMap<String, PersistedPinEntry>,
        next_id: u64,
    ) -> Result<(), String> {
        if self.blocked {
            return Err("贴图清单受保护，未覆盖原文件；请修复清单后重试".into());
        }
        if let Some(raw) = &self.legacy {
            let backup = self.dir.join("manifest.legacy.json");
            if !backup.exists() {
                write_atomic_file(&backup, raw)?;
            }
        }
        let bytes = serde_json::to_vec_pretty(&Manifest {
            version: 2,
            next_id,
            entries,
        })
        .map_err(|e| e.to_string())?;
        write_atomic_file(&self.dir.join("manifest.json"), &bytes)
    }

    pub fn allocate_id(&mut self) -> Result<String, String> {
        let next = self.next_id.checked_add(1).ok_or("贴图 ID 序列已耗尽")?;
        self.write(&self.entries, next)?;
        let id = format!("pin-{}", self.next_id);
        self.next_id = next;
        Ok(id)
    }

    pub fn save(
        &mut self,
        updates: Vec<(PersistedPinEntry, Option<Vec<u8>>)>,
        removed: &[String],
    ) -> Result<(), String> {
        if self.blocked {
            return Err("贴图清单受保护，未覆盖原文件；请修复清单后重试".into());
        }
        let mut entries = self.entries.clone();
        for id in removed {
            entries.remove(id);
        }
        for (entry, png) in updates {
            if !valid_id(&entry.id) {
                return Err("贴图 ID 无效".into());
            }
            let path = self.dir.join(format!("{}.png", entry.id));
            if !path.is_file() {
                let png = png.ok_or_else(|| format!("贴图 {} 的原图缺失", entry.id))?;
                write_atomic_file(&path, &png)?;
            }
            entries.insert(entry.id.clone(), entry);
        }
        self.write(&entries, self.next_id)?;
        self.entries = entries;
        Ok(())
    }

    pub fn png_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.png"))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct WorkArea {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub(crate) fn display_size(width: u32, height: u32, scale: f32, thumbnail: bool) -> (i32, i32) {
    if thumbnail {
        let s = 112.0 / width.max(height).max(1) as f32;
        (
            (width as f32 * s).round().clamp(56.0, 112.0) as i32,
            (height as f32 * s).round().clamp(56.0, 112.0) as i32,
        )
    } else {
        (
            (width as f32 * scale).round().clamp(64.0, 4096.0) as i32,
            (height as f32 * scale).round().clamp(64.0, 4096.0) as i32,
        )
    }
}

pub(crate) fn fit_position(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f32,
    thumbnail: bool,
    area: WorkArea,
) -> (i32, i32, f32) {
    let aw = (area.right as i64 - area.left as i64).max(1) as f32;
    let ah = (area.bottom as i64 - area.top as i64).max(1) as f32;
    let scale = scale.clamp(0.2, 4.0);
    let scale = if thumbnail {
        scale
    } else {
        scale
            .min(aw / width.max(1) as f32)
            .min(ah / height.max(1) as f32)
    };
    let (w, h) = display_size(width, height, scale, thumbnail);
    (
        x.clamp(area.left, area.right.saturating_sub(w).max(area.left)),
        y.clamp(area.top, area.bottom.saturating_sub(h).max(area.top)),
        scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dock_mapper_core::{
        core::db::Database, events::EventBus, history::HistoryStore, modules::pin_groups,
    };
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            loop {
                let path = std::env::temp_dir().join(format!(
                    "dockmapper-v2-{}-{}",
                    std::process::id(),
                    SEQ.fetch_add(1, Ordering::Relaxed)
                ));
                match std::fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("fixture: {e}"),
                }
            }
        }
        fn store(&self) -> PinStore {
            PinStore::load(self.0.join("pins"))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn entry(id: &str) -> PersistedPinEntry {
        PersistedPinEntry {
            id: id.into(),
            x: -500,
            y: 30,
            scale: 1.5,
            opacity: 180,
            locked: true,
            thumbnail: false,
            transform: PinTransform::default(),
        }
    }
    fn png() -> Vec<u8> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                &[10, 20, 30, 255, 40, 50, 60, 255],
                2,
                1,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn legacy_id_and_group_members_survive_new_pin_and_two_restarts() {
        let fixture = Fixture::new();
        let dir = fixture.0.join("pins");
        std::fs::create_dir(&dir).unwrap();
        let legacy = br#"[{"id":"pin-1","x":-500,"y":30}]"#;
        std::fs::write(dir.join("manifest.json"), legacy).unwrap();
        std::fs::write(dir.join("pin-1.png"), png()).unwrap();
        let db = Database::open(&fixture.0.join("groups.db")).unwrap();
        db.apply_migrations("pin_groups", pin_groups::PIN_GROUP_MIGRATIONS)
            .unwrap();
        let events = EventBus::default();
        let group = pin_groups::create_group(&db, &events, "test", None).unwrap();
        pin_groups::assign_pin(&db, &events, "pin-1", Some(&group.id)).unwrap();
        let mut store = fixture.store();
        assert_eq!(store.entries["pin-1"].scale, 1.0);
        assert_eq!(store.entries["pin-1"].opacity, 255);
        let id = store.allocate_id().unwrap();
        assert_eq!(id, "pin-2");
        store.save(vec![(entry(&id), Some(png()))], &[]).unwrap();
        pin_groups::assign_pin(&db, &events, &id, Some(&group.id)).unwrap();
        assert_eq!(
            std::fs::read(dir.join("manifest.legacy.json")).unwrap(),
            legacy
        );
        let mut reopened = fixture.store();
        assert!(reopened.entries.contains_key("pin-1"));
        assert!(reopened.entries.contains_key(&id));
        let members = pin_groups::group_member_ids(&db, &group.id).unwrap();
        assert!(members.contains(&"pin-1".into()) && members.contains(&id));
        // User close removes recovery membership but preserves group identity/PNG.
        reopened.save(vec![], std::slice::from_ref(&id)).unwrap();
        assert!(reopened.png_path(&id).is_file());
        assert_eq!(
            pin_groups::group_member_ids(&db, &group.id).unwrap().len(),
            2
        );
        assert_eq!(fixture.store().allocate_id().unwrap(), "pin-3");
        // Delete group only removes the label, never the remaining pin.
        pin_groups::delete_group(&db, &events, &group.id).unwrap();
        assert!(pin_groups::list_groups(&db).unwrap().is_empty());
        assert!(fixture.store().entries.contains_key("pin-1"));
    }

    #[test]
    fn closed_pngs_and_orphan_group_ids_are_not_reused() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        std::fs::create_dir_all(&store.dir).unwrap();
        std::fs::write(store.png_path("pin-50"), png()).unwrap();
        store = fixture.store();
        store.observe_id("pin-80");
        assert_eq!(store.allocate_id().unwrap(), "pin-81");
        assert_eq!(fixture.store().allocate_id().unwrap(), "pin-82");
    }

    #[test]
    fn exit_snapshot_preserves_pins_while_explicit_close_removes_only_requested_ids() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        let first = store.allocate_id().unwrap();
        let second = store.allocate_id().unwrap();
        store
            .save(
                vec![(entry(&first), Some(png())), (entry(&second), Some(png()))],
                &[],
            )
            .unwrap();
        // Exit flushes updates without treating window disposal as user-close.
        store
            .save(vec![(entry(&first), None), (entry(&second), None)], &[])
            .unwrap();
        assert_eq!(fixture.store().entries.len(), 2);
        store
            .save(vec![(entry(&second), None)], std::slice::from_ref(&first))
            .unwrap();
        let reopened = fixture.store();
        assert!(!reopened.entries.contains_key(&first));
        assert!(reopened.entries.contains_key(&second));
        assert!(reopened.png_path(&first).exists());
    }

    #[test]
    fn invalid_manifest_is_protected_and_valid_entries_remain_available() {
        for raw in [
            "{broken",
            r#"{"version":99,"entries":{}}"#,
            r#"[{"id":"pin-1","x":0,"y":0},{"id":"../escape","x":0,"y":0}]"#,
            r#"[{"id":"pin-1","x":0,"y":0},{"id":"pin-1","x":1,"y":1}]"#,
        ] {
            let fixture = Fixture::new();
            let dir = fixture.0.join("pins");
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("manifest.json"), raw).unwrap();
            let mut store = fixture.store();
            assert!(!store.problems.is_empty());
            if raw.starts_with('[') {
                assert_eq!(store.entries.len(), 1);
            }
            assert!(store.allocate_id().is_err());
            assert!(store.save(vec![], &[]).is_err());
            assert_eq!(
                std::fs::read_to_string(dir.join("manifest.json")).unwrap(),
                raw
            );
        }
    }

    #[test]
    fn failed_save_keeps_previous_manifest_and_can_retry() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        let id = store.allocate_id().unwrap();
        store.save(vec![(entry(&id), Some(png()))], &[]).unwrap();
        let original = std::fs::read(store.dir.join("manifest.json")).unwrap();
        // Deny replacement of the actual destination; do not depend on a private temp name.
        use std::os::windows::fs::OpenOptionsExt;
        let blocked = std::fs::OpenOptions::new().read(true).share_mode(1)
            .open(store.dir.join("manifest.json")).unwrap();
        let mut moved = entry(&id);
        moved.x = 90;
        assert!(store.save(vec![(moved.clone(), None)], &[]).is_err());
        assert_eq!(store.entries[&id].x, -500);
        assert_eq!(
            std::fs::read(store.dir.join("manifest.json")).unwrap(),
            original
        );
        drop(blocked);
        store.save(vec![(moved, None)], &[]).unwrap();
        assert_eq!(fixture.store().entries[&id].x, 90);
    }

    #[test]
    fn missing_or_bad_image_is_retained_when_other_pins_are_saved() {
        let fixture = Fixture::new();
        let mut store = fixture.store();
        let missing = store.allocate_id().unwrap();
        store
            .save(vec![(entry(&missing), Some(png()))], &[])
            .unwrap();
        std::fs::remove_file(store.png_path(&missing)).unwrap();
        let next = store.allocate_id().unwrap();
        store.save(vec![(entry(&next), Some(png()))], &[]).unwrap();
        let reopened = fixture.store();
        assert_eq!(reopened.entries.len(), 2);
        assert!(!reopened.png_path(&missing).exists());
        std::fs::write(reopened.png_path(&missing), b"bad PNG").unwrap();
        store.save(vec![(entry(&next), None)], &[]).unwrap();
        assert_eq!(fixture.store().entries.len(), 2);
        assert!(image::load_from_memory(&std::fs::read(store.png_path(&next)).unwrap()).is_ok());
        let before = std::fs::read(store.dir.join("manifest.json")).unwrap();
        let failing = store.allocate_id().unwrap();
        std::fs::create_dir(store.png_path(&failing)).unwrap();
        let reserved = std::fs::read(store.dir.join("manifest.json")).unwrap();
        assert!(store
            .save(vec![(entry(&failing), Some(png()))], &[])
            .is_err());
        assert_eq!(
            std::fs::read(store.dir.join("manifest.json")).unwrap(),
            reserved
        );
        assert_ne!(before, reserved); // Only the reserved sequence changed.
    }

    #[test]
    fn deleting_source_history_does_not_affect_independent_pin_pixels() {
        let fixture = Fixture::new();
        let history = HistoryStore::deferred(fixture.0.join("history"));
        history.initialize().unwrap();
        let bytes = png();
        let shot = history.create(&bytes).unwrap();
        let mut store = fixture.store();
        let id = store.allocate_id().unwrap();
        store
            .save(vec![(entry(&id), Some(bytes.clone()))], &[])
            .unwrap();
        assert!(history.delete(&shot.id).unwrap());
        assert_eq!(std::fs::read(fixture.store().png_path(&id)).unwrap(), bytes);
        assert!(fixture.store().entries.contains_key(&id));
    }

    #[test]
    fn transforms_match_operation_order_and_restore_from_base_without_drift() {
        let base = image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 0, 255]));
        let mut transform = PinTransform::default();
        let mut expected = base.clone();
        for op in [0, 1, 0, 2, 0, 1, 2, 0, 0, 0, 0] {
            expected = match op {
                0 => {
                    transform.rotate();
                    image::imageops::rotate90(&expected)
                }
                1 => {
                    transform.flip_h();
                    image::imageops::flip_horizontal(&expected)
                }
                _ => {
                    transform.flip_v();
                    image::imageops::flip_vertical(&expected)
                }
            };
            let persisted = serde_json::to_vec(&transform).unwrap();
            let restored: PinTransform = serde_json::from_slice(&persisted).unwrap();
            assert_eq!(restored.render(base.clone()), expected);
        }
        let mut transform = PinTransform::default();
        for _ in 0..4 {
            transform.rotate();
        }
        transform.flip_h();
        transform.flip_h();
        transform.flip_v();
        transform.flip_v();
        assert_eq!(transform.render(base.clone()), base);
    }

    #[test]
    fn recovery_fits_negative_portrait_taskbar_and_missing_monitor_areas() {
        let negative = WorkArea {
            left: -1920,
            top: -1080,
            right: 0,
            bottom: -40,
        };
        assert_eq!(
            fit_position(-100, -20, 400, 200, 1.5, false, negative),
            (-600, -340, 1.5)
        );
        let portrait = WorkArea {
            left: -1080,
            top: 0,
            right: 0,
            bottom: 1880,
        };
        let (x, y, scale) = fit_position(-100, 1800, 1600, 900, 2.0, false, portrait);
        let (w, h) = display_size(1600, 900, scale, false);
        assert_eq!(x, -1080);
        assert_eq!(w, 1080);
        assert!(y + h <= 1880);
        let primary = WorkArea {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(
            fit_position(8000, 5000, 400, 200, 1.5, false, primary),
            (1320, 740, 1.5)
        );
        let (x, y, s) = fit_position(9000, 9000, 8000, 1000, 4.0, true, primary);
        assert_eq!(s, 4.0);
        assert_eq!((x, y), (1808, 984));
    }
}
