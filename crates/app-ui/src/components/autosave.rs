use gpui_kit::component::ColorName;
use gpui_kit::component::tag::Tag;
use gpui_kit::gpui::ParentElement as _;

/// 全仓设置页统一防抖自动保存延迟（毫秒）。
pub const AUTOSAVE_DEBOUNCE_MS: u64 = 450;

/// 设置页实时同步状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoSaveState {
    Saved,
    Saving,
    Conflict(String),
}

/// 代际防抖自动保存状态机：仅当最新一次编辑的代际匹配时才落盘或更新状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoSaveTracker {
    pub generation: u64,
    pub state: AutoSaveState,
}

impl Default for AutoSaveTracker {
    fn default() -> Self {
        Self {
            generation: 0,
            state: AutoSaveState::Saved,
        }
    }
}

impl AutoSaveTracker {
    pub fn mark_pending(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.state = AutoSaveState::Saving;
        self.generation
    }

    pub fn accepts(&self, generation: u64) -> bool {
        self.generation == generation
    }

    pub fn mark_saved(&mut self, generation: u64) {
        if self.generation == generation {
            self.state = AutoSaveState::Saved;
        }
    }

    pub fn mark_conflict(&mut self, generation: u64, reason: impl Into<String>) {
        if self.generation == generation {
            self.state = AutoSaveState::Conflict(reason.into());
        }
    }

    pub fn reset_saved(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.state = AutoSaveState::Saved;
    }

    pub fn status_label(&self) -> &'static str {
        match &self.state {
            AutoSaveState::Saved => "已自动保存",
            AutoSaveState::Saving => "保存中…",
            AutoSaveState::Conflict(_) => "存在冲突未保存",
        }
    }

    pub fn status_tag(&self) -> Tag {
        match &self.state {
            AutoSaveState::Saved => Tag::color(ColorName::Green).child("已自动保存"),
            AutoSaveState::Saving => Tag::color(ColorName::Blue).child("保存中…"),
            AutoSaveState::Conflict(_) => Tag::color(ColorName::Amber).child("存在冲突未保存"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autosave_tracker_debounces_stale_generations_and_tracks_conflicts() {
        let mut tracker = AutoSaveTracker::default();
        assert_eq!(tracker.state, AutoSaveState::Saved);
        assert_eq!(tracker.status_label(), "已自动保存");

        let g1 = tracker.mark_pending();
        assert_eq!(tracker.state, AutoSaveState::Saving);
        assert!(tracker.accepts(g1));

        let g2 = tracker.mark_pending();
        assert!(!tracker.accepts(g1));
        assert!(tracker.accepts(g2));

        // 过期代际不会覆盖当前 Saving 状态
        tracker.mark_saved(g1);
        assert_eq!(tracker.state, AutoSaveState::Saving);

        tracker.mark_conflict(g2, "热键冲突");
        assert_eq!(tracker.status_label(), "存在冲突未保存");

        let g3 = tracker.mark_pending();
        tracker.mark_saved(g3);
        assert_eq!(tracker.state, AutoSaveState::Saved);
    }
}
