use rusqlite::{Connection, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug)]
pub struct Migration {
    pub version: i64,
    pub sql: &'static str,
}

const CORE_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "
        CREATE TABLE IF NOT EXISTS module_configs (
            module_id TEXT PRIMARY KEY,
            payload TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
    ",
}];

#[derive(Clone)]
pub struct Database {
    #[allow(dead_code)]
    path: Option<PathBuf>,
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建数据库目录失败：{error}"))?;
        }
        let conn =
            Connection::open(path).map_err(|error| format!("打开 SQLite 数据库失败：{error}"))?;
        let db = Self {
            path: Some(path.to_path_buf()),
            conn: Arc::new(Mutex::new(conn)),
        };
        db.configure()?;
        db.apply_migrations("core", CORE_MIGRATIONS)?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|error| format!("打开内存 SQLite 数据库失败：{error}"))?;
        let db = Self {
            path: None,
            conn: Arc::new(Mutex::new(conn)),
        };
        db.configure()?;
        db.apply_migrations("core", CORE_MIGRATIONS)?;
        Ok(db)
    }

    #[allow(dead_code)]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn lock(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.conn
            .lock()
            .map_err(|_| "SQLite 连接锁已损坏".to_string())
    }

    /// 主动收缩 SQLite 连接页缓存，在最小化到托盘或空闲时归还物理内存。
    pub fn shrink_memory(&self) {
        if let Ok(conn) = self.conn.lock() {
            if let Err(err) = conn.execute_batch("PRAGMA shrink_memory;") {
                tracing::debug!("收缩 SQLite 缓存忽略：{err}");
            }
        }
    }

    fn configure(&self) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA temp_store = MEMORY;
            PRAGMA mmap_size = 0;
            PRAGMA cache_size = -2048;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            CREATE TABLE IF NOT EXISTS schema_migrations (
                module_id TEXT NOT NULL,
                version INTEGER NOT NULL,
                applied_at INTEGER NOT NULL,
                PRIMARY KEY (module_id, version)
            );
            ",
        )
        .map_err(|error| format!("初始化 SQLite 参数失败：{error}"))
    }

    pub fn apply_migrations(
        &self,
        module_id: &str,
        migrations: &[Migration],
    ) -> Result<(), String> {
        let mut conn = self.lock()?;
        for migration in migrations {
            let applied: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE module_id = ?1 AND version = ?2)",
                    params![module_id, migration.version],
                    |row| row.get(0),
                )
                .map_err(|error| format!("检查模块 {module_id} 迁移状态失败：{error}"))?;
            if applied {
                continue;
            }
            let tx = conn
                .transaction()
                .map_err(|error| format!("开启模块 {module_id} 迁移事务失败：{error}"))?;
            tx.execute_batch(migration.sql).map_err(|error| {
                format!(
                    "执行模块 {module_id} v{} 迁移失败：{error}",
                    migration.version
                )
            })?;
            tx.execute(
                "INSERT INTO schema_migrations (module_id, version, applied_at) VALUES (?1, ?2, ?3)",
                params![module_id, migration.version, now_ms()],
            )
            .map_err(|error| format!("记录模块 {module_id} 迁移版本失败：{error}"))?;
            tx.commit()
                .map_err(|error| format!("提交模块 {module_id} 迁移事务失败：{error}"))?;
        }
        Ok(())
    }

    pub fn read_module_config<T: DeserializeOwned>(
        &self,
        module_id: &str,
    ) -> Result<Option<T>, String> {
        let conn = self.lock()?;
        let payload: Option<String> = match conn.query_row(
            "SELECT payload FROM module_configs WHERE module_id = ?1",
            params![module_id],
            |row| row.get(0),
        ) {
            Ok(value) => Some(value),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(error) => return Err(format!("读取模块 {module_id} 配置失败：{error}")),
        };
        match payload {
            Some(raw) => serde_json::from_str(&raw)
                .map(Some)
                .map_err(|error| format!("解析模块 {module_id} 配置失败：{error}")),
            None => Ok(None),
        }
    }

    pub fn write_module_config<T: Serialize>(
        &self,
        module_id: &str,
        config: &T,
    ) -> Result<(), String> {
        let payload = serde_json::to_string(config)
            .map_err(|error| format!("序列化模块 {module_id} 配置失败：{error}"))?;
        let conn = self.lock()?;
        conn.execute(
            UPSERT_MODULE_CONFIG,
            params![module_id, payload, now_ms()],
        )
        .map_err(|error| format!("写入模块 {module_id} 配置失败：{error}"))?;
        Ok(())
    }
}

pub(crate) const UPSERT_MODULE_CONFIG: &str = "INSERT INTO module_configs (module_id, payload, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(module_id) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at
             WHERE module_configs.payload <> excluded.payload";

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct SampleConfig {
        enabled: bool,
        limit: u32,
    }

    #[test]
    fn migrations_are_idempotent_and_rollback_on_failure() {
        let db = Database::open_in_memory().unwrap();
        let migrations = [
            Migration {
                version: 1,
                sql: "CREATE TABLE demo (id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
            },
            Migration {
                version: 2,
                sql: "ALTER TABLE demo ADD COLUMN note TEXT;",
            },
        ];
        db.apply_migrations("demo", &migrations).unwrap();
        db.apply_migrations("demo", &migrations).unwrap();

        let bad = [Migration {
            version: 3,
            sql: "INSERT INTO demo (id, name) VALUES (1, 'ok'); INVALID SQL HERE;",
        }];
        assert!(db.apply_migrations("demo", &bad).is_err());
        let count: i64 = db
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM demo", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn module_config_round_trips_and_fts5_is_enabled() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(
            db.read_module_config::<SampleConfig>("sample").unwrap(),
            None
        );
        let cfg = SampleConfig {
            enabled: true,
            limit: 500,
        };
        db.write_module_config("sample", &cfg).unwrap();
        assert_eq!(
            db.read_module_config::<SampleConfig>("sample").unwrap(),
            Some(cfg)
        );
        db.lock()
            .unwrap()
            .execute_batch("CREATE VIRTUAL TABLE fts_probe USING fts5(content);")
            .unwrap();
    }
}
