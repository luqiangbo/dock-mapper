use crate::db::{Database, Migration};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MIGRATIONS: &[Migration] = &[Migration { version: 1, sql: "
CREATE TABLE pin_archive (id TEXT PRIMARY KEY, closed INTEGER NOT NULL, metadata TEXT NOT NULL, png BLOB NOT NULL);
" }];
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PinRecord {
    pub id: String,
    pub closed: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub base_width: u32,
    pub base_height: u32,
    pub scale: f64,
    pub sequence: u64,
    pub opacity: f64,
    pub locked: bool,
    pub passthrough: bool,
}
#[derive(Clone)]
pub struct PinArchive {
    db: Database,
    media_dir: PathBuf,
}
impl PinArchive {
    pub fn new(db: Database, media_dir: PathBuf) -> Result<Self, String> {
        db.apply_migrations("pin_archive", MIGRATIONS)?;
        Ok(Self { db, media_dir })
    }
    pub fn save(&self, record: &PinRecord, png: &[u8]) -> Result<(), String> {
        self.image_path(&record.id)?;
        if image::load_from_memory_with_format(png, image::ImageFormat::Png).is_err() {
            return Err("贴图不是有效 PNG".into());
        }
        let json = serde_json::to_string(record).map_err(|e| e.to_string())?;
        self.db.lock()?.execute("INSERT INTO pin_archive(id,closed,metadata,png) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET closed=excluded.closed,metadata=excluded.metadata,png=excluded.png", rusqlite::params![record.id, record.closed, json, png]).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn list(&self) -> Result<Vec<PinRecord>, String> {
        let conn = self.db.lock()?;
        let mut stmt = conn
            .prepare("SELECT metadata FROM pin_archive ORDER BY rowid")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.map(|row| {
            serde_json::from_str(&row.map_err(|e| e.to_string())?).map_err(|e| e.to_string())
        })
        .collect()
    }
    pub fn image(&self, id: &str) -> Result<Vec<u8>, String> {
        self.db
            .lock()?
            .query_row("SELECT png FROM pin_archive WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())
    }
    pub fn image_path(&self, id: &str) -> Result<PathBuf, String> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("贴图 ID 无效".into());
        }
        Ok(self.media_dir.join(format!("{id}.png")))
    }
    /// Materialize an export only on demand. SQLite remains the source of truth.
    pub fn export_image(&self, id: &str) -> Result<PathBuf, String> {
        let path = self.image_path(id)?;
        crate::paths::write_atomic(&path, &self.image(id)?)?;
        Ok(path)
    }
    pub fn remove(&self, id: &str) -> Result<(), String> {
        self.db
            .lock()?
            .execute("DELETE FROM pin_archive WHERE id=?1", [id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_roundtrip_closed_state_image_and_invalid_path() {
        let root = crate::test_support::temporary_directory("dockmapper-pin-archive");
        let db_path = root.join("data.db");
        let archive =
            PinArchive::new(Database::open(&db_path).unwrap(), root.join("pins")).unwrap();
        let record = PinRecord {
            id: "pin-1".into(),
            closed: true,
            x: -120,
            y: 50,
            width: 20,
            height: 30,
            base_width: 20,
            base_height: 30,
            scale: 1.5,
            sequence: 2,
            opacity: 0.8,
            locked: true,
            passthrough: false,
        };
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(20, 30)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        archive.save(&record, png.get_ref()).unwrap();
        let reopened =
            PinArchive::new(Database::open(&db_path).unwrap(), root.join("pins")).unwrap();
        assert_eq!(reopened.list().unwrap(), vec![record]);
        assert_eq!(
            std::fs::read(reopened.export_image("pin-1").unwrap()).unwrap(),
            *png.get_ref()
        );
        assert!(reopened.export_image("../escape").is_err());
        reopened.remove("pin-1").unwrap();
        assert!(reopened.list().unwrap().is_empty());
        drop(reopened);
        drop(archive);
        std::fs::remove_dir_all(root).unwrap();
    }
}
