use crate::db::{Database, Migration, now_ms};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

static GROUP_ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub const DEFAULT_PIN_GROUP_ID: &str = "default";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PinGroupSortMode {
    #[default]
    Manual,
    Name,
    CreatedAt,
}

pub const PIN_GROUP_MIGRATIONS: &[Migration] = &[
    Migration {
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
    },
    Migration {
        version: 2,
        sql: "
        ALTER TABLE pin_groups ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;
    ",
    },
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub member_pin_ids: Vec<String>,
    pub created_at: i64,
    #[serde(default)]
    pub sort_order: i64,
}

pub fn list_groups_in(db: &Database) -> Result<Vec<PinGroup>, String> {
    list_groups_sorted_in(db, PinGroupSortMode::Manual)
}

pub fn list_groups_sorted_in(
    db: &Database,
    sort_mode: PinGroupSortMode,
) -> Result<Vec<PinGroup>, String> {
    let conn = db.lock()?;
    let order_sql = match sort_mode {
        PinGroupSortMode::Manual => "ORDER BY sort_order ASC, created_at ASC",
        PinGroupSortMode::Name => "ORDER BY name COLLATE NOCASE ASC, created_at ASC",
        PinGroupSortMode::CreatedAt => "ORDER BY created_at ASC",
    };
    let mut stmt = conn
        .prepare(&format!(
            "SELECT id, name, color, created_at, sort_order FROM pin_groups {order_sql}"
        ))
        .map_err(|error| format!("读取贴图分组失败：{error}"))?;
    let mut groups: Vec<PinGroup> = stmt
        .query_map([], |row| {
            Ok(PinGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                member_pin_ids: Vec::new(),
                created_at: row.get(3)?,
                sort_order: row.get(4)?,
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
    let next_order: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(sort_order), 0) + 1 FROM pin_groups",
            [],
            |r| r.get(0),
        )
        .unwrap_or(1);
    conn.execute(
        "INSERT INTO pin_groups (id, name, color, created_at, sort_order) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, trimmed, color, now, next_order],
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
        sort_order: next_order,
    })
}

pub fn rename_group_in(db: &Database, group_id: &str, new_name: &str) -> Result<(), String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 24 {
        return Err("分组名称需为 1–24 个字符".into());
    }
    let conn = db.lock()?;
    conn.execute(
        "UPDATE pin_groups SET name = ?1 WHERE id = ?2",
        params![trimmed, group_id],
    )
    .map_err(|error| {
        if error.to_string().contains("UNIQUE") {
            "已存在同名贴图分组".to_string()
        } else {
            format!("重命名贴图分组失败：{error}")
        }
    })?;
    Ok(())
}

pub fn update_group_color_in(db: &Database, group_id: &str, color: &str) -> Result<(), String> {
    let trimmed = color.trim();
    if !trimmed.starts_with('#') || (trimmed.len() != 4 && trimmed.len() != 7) {
        return Err("分组颜色格式需为 #RGB 或 #RRGGBB".into());
    }
    let conn = db.lock()?;
    conn.execute(
        "UPDATE pin_groups SET color = ?1 WHERE id = ?2",
        params![trimmed, group_id],
    )
    .map_err(|error| format!("修改贴图分组颜色失败：{error}"))?;
    Ok(())
}

pub fn reorder_groups_in(db: &Database, ordered_ids: &[String]) -> Result<(), String> {
    let conn = db.lock()?;
    for (idx, gid) in ordered_ids.iter().enumerate() {
        conn.execute(
            "UPDATE pin_groups SET sort_order = ?1 WHERE id = ?2",
            params![idx as i64 + 1, gid],
        )
        .map_err(|error| format!("保存贴图分组排序失败：{error}"))?;
    }
    Ok(())
}

pub fn clear_group_in(db: &Database, group_id: &str) -> Result<Vec<String>, String> {
    let members = group_member_ids(db, group_id)?;
    let conn = db.lock()?;
    conn.execute(
        "DELETE FROM pin_group_members WHERE group_id = ?1",
        params![group_id],
    )
    .map_err(|error| format!("清空贴图分组失败：{error}"))?;
    Ok(members)
}

pub fn delete_group_in(db: &Database, group_id: &str) -> Result<(), String> {
    delete_group_with_migration_in(db, group_id, None)
}

/// 删除贴图分组；可选将分组成员迁移至 `migrate_to`（传 `Some("default")` 则移回默认分组即删除绑定）。
pub fn delete_group_with_migration_in(
    db: &Database,
    group_id: &str,
    migrate_to: Option<&str>,
) -> Result<(), String> {
    if group_id == DEFAULT_PIN_GROUP_ID {
        return Err("默认分组不可删除".into());
    }
    let conn = db.lock()?;
    if let Some(target) = migrate_to {
        if target != group_id {
            if target == DEFAULT_PIN_GROUP_ID {
                conn.execute(
                    "DELETE FROM pin_group_members WHERE group_id = ?1",
                    params![group_id],
                )
                .map_err(|error| format!("迁移贴图至默认分组失败：{error}"))?;
            } else {
                conn.execute(
                    "UPDATE pin_group_members SET group_id = ?1 WHERE group_id = ?2",
                    params![target, group_id],
                )
                .map_err(|error| format!("迁移贴图至目标分组失败：{error}"))?;
            }
        }
    }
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

        // Rename, recolor, reorder & migrate-on-delete
        let g3 = create_group_in(&db, "临摹素材", Some("#10b981")).unwrap();
        rename_group_in(&db, &g3.id, "UI参考").unwrap();
        update_group_color_in(&db, &g3.id, "#f59e0b").unwrap();
        reorder_groups_in(&db, &[g3.id.clone(), g2.id.clone()]).unwrap();
        let ordered = list_groups_in(&db).unwrap();
        assert_eq!(ordered[0].id, g3.id);
        assert_eq!(ordered[0].name, "UI参考");
        assert_eq!(ordered[0].color, "#f59e0b");

        assign_pin_in(&db, "pin-9", Some(&g3.id)).unwrap();
        assert!(delete_group_with_migration_in(&db, DEFAULT_PIN_GROUP_ID, None).is_err());
        delete_group_with_migration_in(&db, &g3.id, Some(&g2.id)).unwrap();
        assert!(group_member_ids(&db, &g2.id).unwrap().contains(&"pin-9".to_string()));
    }
}
