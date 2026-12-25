//! Minute snapshots are independent of the live chart and session counters.
use crate::db::{Database, Migration, now_ms};
use rusqlite::params;
use std::sync::atomic::{AtomicI64, AtomicU16, Ordering};

pub const DEFAULT_DAYS: u16 = 30;
pub const PERIODS: [u16; 3] = [7, 14, 30];
const DAY_MS: i64 = 86_400_000;

pub fn retention_days(days: u16) -> u16 {
    if PERIODS.contains(&days) {
        days
    } else if days > 0 && days < 14 {
        7
    } else if days >= 14 && days < 30 {
        14
    } else {
        DEFAULT_DAYS
    }
}

pub struct MonitorStore {
    db: Database,
    days: AtomicU16,
    last_minute: AtomicI64,
}

#[derive(Default)]
pub struct Sample {
    pub timestamp_ms: i64,
    pub cpu: f32,
    pub memory: f32,
    pub gpu: Option<f32>,
    pub vram: Option<f32>,
    pub download: u64,
    pub upload: u64,
    pub disk_read: f64,
    pub disk_write: f64,
}

pub struct DaySummary {
    pub date: String,
    pub count: u32,
    pub cpu: f64,
    pub memory: f64,
    pub gpu: Option<f64>,
    pub vram: Option<f64>,
    pub download: f64,
    pub upload: f64,
    pub disk_read: f64,
    pub disk_write: f64,
}

impl MonitorStore {
    pub fn new(db: Database) -> Result<Self, String> {
        db.apply_migrations(
            "monitor",
            &[Migration {
                version: 1,
                sql: "CREATE TABLE IF NOT EXISTS monitor_samples (
                minute INTEGER PRIMARY KEY, timestamp_ms INTEGER NOT NULL,
                cpu REAL NOT NULL, memory REAL NOT NULL, gpu REAL, vram REAL,
                download_bps INTEGER NOT NULL, upload_bps INTEGER NOT NULL,
                disk_read_bps REAL NOT NULL, disk_write_bps REAL NOT NULL
            );
            CREATE INDEX IF NOT EXISTS monitor_timestamp ON monitor_samples(timestamp_ms);",
            }],
        )?;
        Ok(Self {
            db,
            days: AtomicU16::new(DEFAULT_DAYS),
            last_minute: AtomicI64::new(i64::MIN),
        })
    }

    pub fn set_days(&self, days: u16) {
        let days = retention_days(days);
        if self.days.swap(days, Ordering::AcqRel) != days {
            // Recheck expiry on the next sample, even in the same minute.
            self.last_minute.store(i64::MIN, Ordering::Release);
        }
    }

    pub fn days(&self) -> u16 {
        self.days.load(Ordering::Acquire)
    }

    fn cutoff(&self, now: i64) -> i64 {
        now.saturating_sub(i64::from(self.days()) * DAY_MS)
    }

    pub fn prune(&self) -> Result<(), String> {
        self.prune_at(now_ms())
    }

    fn prune_at(&self, now: i64) -> Result<(), String> {
        self.db
            .lock()?
            .execute(
                "DELETE FROM monitor_samples WHERE timestamp_ms < ?1",
                [self.cutoff(now)],
            )
            .map_err(|e| format!("清理过期监控记录失败：{e}"))?;
        Ok(())
    }

    pub fn save(&self, s: &Sample) -> Result<(), String> {
        let minute = s.timestamp_ms.div_euclid(60_000);
        if self.last_minute.swap(minute, Ordering::AcqRel) == minute {
            return Ok(());
        }
        let now = now_ms();
        self.prune_at(now)?;
        self.insert(s, now)
    }

    fn insert(&self, s: &Sample, now: i64) -> Result<(), String> {
        if s.timestamp_ms < self.cutoff(now) {
            return Ok(());
        }
        self.db.lock()?.execute(
            "INSERT INTO monitor_samples
            (minute,timestamp_ms,cpu,memory,gpu,vram,download_bps,upload_bps,disk_read_bps,disk_write_bps)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(minute) DO NOTHING",
            params![s.timestamp_ms.div_euclid(60_000),s.timestamp_ms,s.cpu,s.memory,s.gpu,s.vram,s.download,s.upload,s.disk_read,s.disk_write]
        ).map_err(|e| format!("保存监控记录失败：{e}"))?;
        Ok(())
    }

    pub fn daily(&self) -> Result<Vec<DaySummary>, String> {
        self.daily_at(now_ms())
    }

    fn daily_at(&self, now: i64) -> Result<Vec<DaySummary>, String> {
        let db = self.db.lock()?;
        let mut stmt = db
            .prepare(
                "SELECT date(timestamp_ms / 1000, 'unixepoch', 'localtime'), count(*),
             avg(cpu), avg(memory), avg(gpu), avg(vram), avg(download_bps), avg(upload_bps),
             avg(disk_read_bps), avg(disk_write_bps)
             FROM monitor_samples WHERE timestamp_ms BETWEEN ?1 AND ?2
             GROUP BY 1 ORDER BY 1 DESC",
            )
            .map_err(|e| format!("查询监控历史失败：{e}"))?;
        stmt.query_map([self.cutoff(now), now], |r| {
            Ok(DaySummary {
                date: r.get(0)?,
                count: r.get(1)?,
                cpu: r.get(2)?,
                memory: r.get(3)?,
                gpu: r.get(4)?,
                vram: r.get(5)?,
                download: r.get(6)?,
                upload: r.get(7)?,
                disk_read: r.get(8)?,
                disk_write: r.get(9)?,
            })
        })
        .and_then(|rows| rows.collect())
        .map_err(|e| format!("读取监控历史失败：{e}"))
    }

    /// 读取指定本地日期（`YYYY-MM-DD`）的分钟级监控快照，按时间升序排列。
    pub fn samples_for_date(&self, date: &str) -> Result<Vec<Sample>, String> {
        let db = self.db.lock()?;
        let mut stmt = db
            .prepare(
                "SELECT timestamp_ms, cpu, memory, gpu, vram, download_bps, upload_bps, disk_read_bps, disk_write_bps
                 FROM monitor_samples
                 WHERE date(timestamp_ms / 1000, 'unixepoch', 'localtime') = ?1
                 ORDER BY timestamp_ms ASC",
            )
            .map_err(|e| format!("查询单日监控记录失败：{e}"))?;
        stmt.query_map([date], |r| {
            Ok(Sample {
                timestamp_ms: r.get(0)?,
                cpu: r.get(1)?,
                memory: r.get(2)?,
                gpu: r.get(3)?,
                vram: r.get(4)?,
                download: r.get::<_, i64>(5)?.max(0) as u64,
                upload: r.get::<_, i64>(6)?.max(0) as u64,
                disk_read: r.get(7)?,
                disk_write: r.get(8)?,
            })
        })
        .and_then(|rows| rows.collect())
        .map_err(|e| format!("读取单日监控记录失败：{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_deduplication_and_rolling_expiry() {
        let db = Database::open_in_memory().unwrap();
        let store = MonitorStore::new(db.clone()).unwrap();
        let now = 1_800_000_000_000;
        store.set_days(30);
        for age in [0, 7 * DAY_MS, 14 * DAY_MS, 30 * DAY_MS, 30 * DAY_MS + 1] {
            let sample = Sample {
                timestamp_ms: now - age,
                cpu: 42.0,
                ..Default::default()
            };
            store.insert(&sample, now).unwrap();
            store.insert(&sample, now).unwrap();
        }
        let reopened = MonitorStore::new(db.clone()).unwrap();
        assert_eq!(reopened.days(), 30);
        reopened.prune_at(now).unwrap();
        let rows = reopened.daily_at(now).unwrap();
        assert_eq!(rows.len(), 4);
        assert!(
            rows.iter()
                .all(|r| r.count == 1 && r.cpu == 42.0 && r.gpu.is_none())
        );
        let first_date = rows[0].date.clone();
        let day_samples = reopened.samples_for_date(&first_date).unwrap();
        assert_eq!(day_samples.len(), 1);
        assert_eq!(day_samples[0].cpu, 42.0);

        reopened.set_days(7);
        reopened.prune_at(now).unwrap();
        reopened.set_days(30);
        assert_eq!(reopened.daily_at(now).unwrap().len(), 2);
        reopened.set_days(0);
        assert_eq!(reopened.days(), 30);
    }
}
