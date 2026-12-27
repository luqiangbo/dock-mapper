use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopPetWeather {
    #[default]
    Sunny,
    Rainy,
    Snowy,
    Night,
}
impl DesktopPetWeather {
    pub const ALL: [Self; 4] = [Self::Sunny, Self::Rainy, Self::Snowy, Self::Night];
    pub fn label(self) -> &'static str {
        match self {
            Self::Sunny => "晴天",
            Self::Rainy => "小雨",
            Self::Snowy => "飘雪",
            Self::Night => "夜晚",
        }
    }
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPetConfig {
    pub enabled: bool,
    pub size: u16,
    pub replace_pointer: bool,
    pub weather: DesktopPetWeather,
    /// 截屏、长截图与录屏时是否隐藏桌面宠物（默认关闭，允许被截取到画面中）。
    pub hide_on_capture: bool,
}
impl Default for DesktopPetConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            size: 78,
            replace_pointer: false,
            weather: DesktopPetWeather::Sunny,
            hide_on_capture: false,
        }
    }
}
impl DesktopPetConfig {
    pub fn normalize(&mut self) {
        self.size = self.size.clamp(35, 180);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_pet_config_normalizes_size() {
        let mut cfg: DesktopPetConfig =
            serde_json::from_str(r#"{"enabled":true,"size":116,"replace_pointer":false}"#).unwrap();
        cfg.normalize();
        assert!(cfg.enabled);
        assert_eq!(cfg.size, 116);
        cfg.size = u16::MAX;
        cfg.normalize();
        assert_eq!(cfg.size, 180);
        assert!(!DesktopPetConfig::default().enabled);
    }
}
