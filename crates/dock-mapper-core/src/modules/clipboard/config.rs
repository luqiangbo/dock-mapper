use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub record_images: bool,
    pub max_items: u32,
    pub max_age_days: u32,
    pub shortcut: String,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            record_images: true,
            max_items: 500,
            max_age_days: 30,
            shortcut: "Control+Shift+V".into(),
        }
    }
}

impl ClipboardConfig {
    pub fn normalize(&mut self) {
        self.max_items = self.max_items.clamp(20, 5000);
        self.max_age_days = self.max_age_days.clamp(1, 365);
        self.shortcut = self.shortcut.trim().to_string();
    }
}
