use crate::db::{Database, Migration, now_ms};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

static GROUP_ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub const PIN_GROUP_MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: "
        CREATE TABLE IF NOT EXISTS pin_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            color TEXT NOT NULL DEFAULT '#1677ff',
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS pin_group_members (
            pin_id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL REFERENCES pin_groups(id) ON DELETE CASCADE,
            assigned_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_pin_group_members_group ON pin_group_members(group_id);
    ",
}];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub member_pin_ids: Vec<String>,
    pub created_at: i64,
}

pub fn list_groups_in(db: &Database) -> Result<Vec<PinGroup>, String> {
    let conn = db.lock()?;
    let mut stmt = conn
        .prepare("SELECT id, name, color, created_at FROM pin_groups ORDER BY created_at ASC")
        .map_err(|error| format!("读取贴图分组失败：{error}"))?;
    let mut groups: Vec<PinGroup> = stmt
        .query_map([], |row| {
            Ok(PinGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                member_pin_ids: Vec::new(),
                created_at: row.get(3)?,
            })
        })
        .map_err(|error| format!("解析贴图分组失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("收集贴图分组失败：{error}"))?;

    let mut member_stmt = conn
        .prepare("SELECT pin_id, group_id FROM pin_group_members ORDER BY assigned_at ASC")
        .map_err(|error| format!("读取贴图分组成员失败：{error}"))?;
    let rows = member_stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| format!("解析贴图分组成员失败：{error}"))?;
    for row in rows {
        let (pin_id, group_id) = row.map_err(|error| format!("读取成员失败：{error}"))?;
        if let Some(group) = groups.iter_mut().find(|g| g.id == group_id) {
            group.member_pin_ids.push(pin_id);
        }
    }
    Ok(groups)
}

pub fn create_group_in(db: &Database, name: &str, color: Option<&str>) -> Result<PinGroup, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 24 {
        return Err("分组名称需为 1–24 个字符".into());
    }
    let color = color
        .map(str::trim)
        .filter(|value| value.starts_with('#') && (value.len() == 4 || value.len() == 7))
        .unwrap_or("#1677ff");
    let now = now_ms();
    let seq = GROUP_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let id = format!("pg-{now}-{seq}");
    let conn = db.lock()?;
    conn.execute(
        "INSERT INTO pin_groups (id, name, color, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![id, trimmed, color, now],
    )
    .map_err(|error| {
        if error.to_string().contains("UNIQUE") {
            "已存在同名贴图分组".to_string()
        } else {
            format!("创建贴图分组失败：{error}")
        }
    })?;
    Ok(PinGroup {
        id,
        name: trimmed.to_string(),
        color: color.to_string(),
        member_pin_ids: Vec::new(),
        created_at: now,
    })
}

pub fn delete_group_in(db: &Database, group_id: &str) -> Result<(), String> {
    let conn = db.lock()?;
    conn.execute("DELETE FROM pin_groups WHERE id = ?1", params![group_id])
        .map_err(|error| format!("删除贴图分组失败：{error}"))?;
    Ok(())
}

pub fn assign_pin_in(db: &Database, pin_id: &str, group_id: Option<&str>) -> Result<(), String> {
    let conn = db.lock()?;
    match group_id {
        Some(gid) => {
            conn.execute(
                "INSERT INTO pin_group_members (pin_id, group_id, assigned_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(pin_id) DO UPDATE SET group_id = excluded.group_id, assigned_at = excluded.assigned_at",
                params![pin_id, gid, now_ms()],
            )
            .map_err(|error| format!("分配贴图分组失败：{error}"))?;
        }
        None => {
            conn.execute(
                "DELETE FROM pin_group_members WHERE pin_id = ?1",
                params![pin_id],
            )
            .map_err(|error| format!("移出贴图分组失败：{error}"))?;
        }
    }
    Ok(())
}

pub fn group_member_ids(db: &Database, group_id: &str) -> Result<Vec<String>, String> {
    let conn = db.lock()?;
    let mut stmt = conn
        .prepare("SELECT pin_id FROM pin_group_members WHERE group_id = ?1")
        .map_err(|error| format!("查询贴图分组成员失败：{error}"))?;
    let rows = stmt
        .query_map(params![group_id], |row| row.get(0))
        .map_err(|error| format!("读取贴图分组成员失败：{error}"))?;
    rows.collect::<Result<Vec<String>, _>>()
        .map_err(|error| format!("收集贴图分组成员失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_groups_create_assign_reassign_and_cascade_delete() {
        let db = Database::open_in_memory().unwrap();
        db.apply_migrations("pin_groups", PIN_GROUP_MIGRATIONS)
            .unwrap();

        let g1 = create_group_in(&db, "设计稿", Some("#1677ff")).unwrap();
        let g2 = create_group_in(&db, "报错日志", Some("#ff4d4f")).unwrap();
        assert!(create_group_in(&db, "设计稿", None).is_err());

        assign_pin_in(&db, "pin-1", Some(&g1.id)).unwrap();
        assign_pin_in(&db, "pin-2", Some(&g1.id)).unwrap();
        assign_pin_in(&db, "pin-2", Some(&g2.id)).unwrap();

        let groups = list_groups_in(&db).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].member_pin_ids, vec!["pin-1"]);
        assert_eq!(groups[1].member_pin_ids, vec!["pin-2"]);

        delete_group_in(&db, &g1.id).unwrap();
        assert_eq!(list_groups_in(&db).unwrap().len(), 1);
        assert!(group_member_ids(&db, &g1.id).unwrap().is_empty());
    }
}
