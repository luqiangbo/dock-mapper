use crate::{
    db::Database, history::HistoryStore, pin_archive::PinArchive, pin_groups::PIN_GROUP_MIGRATIONS,
};
use std::path::PathBuf;

/// All persisted modules share one SQLite connection and one local data root.
pub struct LocalStorage {
    pub database: Database,
    pub history: HistoryStore,
    pub pins: PinArchive,
    pub logs: crate::runtime_logs::LogStore,
    pub monitor: crate::monitor::MonitorStore,
    pub root: PathBuf,
}
impl LocalStorage {
    pub fn open(root: PathBuf) -> Result<Self, String> {
        let database = Database::open(&root.join("dockmapper.db"))?;
        database.apply_migrations("pin_groups", PIN_GROUP_MIGRATIONS)?;
        database.apply_migrations("clipboard", crate::clipboard::store::CLIPBOARD_MIGRATIONS)?;
        let history = HistoryStore::with_database(root.join("history"), database.clone());
        history.initialize()?;
        let pins = PinArchive::new(database.clone(), root.join("pins"))?;
        let logs = crate::runtime_logs::LogStore::new(database.clone())?;
        Ok(Self {
            monitor: crate::monitor::MonitorStore::new(database.clone())?,
            database,
            history,
            pins,
            logs,
            root,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_database_reopens_history_clipboard_groups_and_logs() {
        let root = crate::test_support::temporary_directory("dockmapper-local-storage");
        let services = LocalStorage::open(root.clone()).unwrap();
        let group = crate::pin_groups::create_group_in(&services.database, "参考", None).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(12, 8)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let entry = services.history.create(png.get_ref()).unwrap();
        services
            .logs
            .append(
                crate::runtime_logs::LogLevel::Info,
                crate::runtime_logs::LogSource::Application,
                "M1 persistence",
            )
            .unwrap();
        let config = crate::clipboard::config::ClipboardConfig::default();
        crate::clipboard::store::record_text(
            &services.database,
            "M1 clipboard",
            None,
            None,
            &config,
            &root.join("clipboard"),
        )
        .unwrap();
        let sample = crate::monitor::Sample {
            timestamp_ms: crate::db::now_ms(),
            cpu: 12.5,
            memory: 55.0,
            download: 1024,
            ..Default::default()
        };
        services.monitor.save(&sample).unwrap();
        services.monitor.save(&sample).unwrap();
        // All module tables are reachable through the exact same shared connection.
        let count: i64 = services.database.lock().unwrap().query_row(
            "SELECT (SELECT COUNT(*) FROM history_entries)+(SELECT COUNT(*) FROM clipboard_items)+(SELECT COUNT(*) FROM pin_groups)+(SELECT COUNT(*) FROM runtime_logs)", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 4);
        drop(services);
        let reopened = LocalStorage::open(root.clone()).unwrap();
        let daily = reopened.monitor.daily().unwrap();
        assert_eq!(daily.len(), 1);
        assert_eq!(daily[0].count, 1);
        assert_eq!(daily[0].cpu, 12.5);
        assert_eq!(daily[0].download, 1024.0);
        assert_eq!(reopened.history.image(&entry.id).unwrap(), *png.get_ref());
        assert_eq!(
            crate::pin_groups::list_groups_in(&reopened.database).unwrap()[0].id,
            group.id
        );
        let logs = serde_json::to_value(reopened.logs.snapshot().unwrap()).unwrap();
        assert_eq!(logs["lines"][0]["message"], "M1 persistence");
        reopened.logs.clear().unwrap();
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
}
