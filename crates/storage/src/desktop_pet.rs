use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopPetWeather {
    #[default]
    None,
    Sunny,
    Rainy,
    Snowy,
    Night,
    Sakura,
}
impl DesktopPetWeather {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Sunny,
        Self::Rainy,
        Self::Snowy,
        Self::Night,
        Self::Sakura,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无",
            Self::Sunny => "晴天",
            Self::Rainy => "小雨",
            Self::Snowy => "飘雪",
            Self::Night => "夜晚",
            Self::Sakura => "樱花",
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
    /// 亲密停驻区半径（相对小狐狸身长的百分比，100..=300，默认 150 即 1.5 倍）。
    /// 光标在该范围内移动时狐狸原地停稳不动，方便点击头顶/背部/尾巴或抚摸，拉远出圈才重新追随。
    pub pet_zone_percent: u16,
}
impl Default for DesktopPetConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            size: 78,
            replace_pointer: false,
            weather: DesktopPetWeather::None,
            hide_on_capture: false,
            pet_zone_percent: 150,
        }
    }
}
impl DesktopPetConfig {
    pub const MIN_SIZE: u16 = 50;
    pub const MAX_SIZE: u16 = 150;
    pub const MIN_PET_ZONE_PERCENT: u16 = 100;
    pub const MAX_PET_ZONE_PERCENT: u16 = 300;

    pub fn normalize(&mut self) {
        self.size = self.size.clamp(Self::MIN_SIZE, Self::MAX_SIZE);
        self.pet_zone_percent = self
            .pet_zone_percent
            .clamp(Self::MIN_PET_ZONE_PERCENT, Self::MAX_PET_ZONE_PERCENT);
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
        assert_eq!(cfg.size, DesktopPetConfig::MAX_SIZE);
        cfg.size = 10;
        cfg.normalize();
        assert_eq!(cfg.size, DesktopPetConfig::MIN_SIZE);
        assert!(!DesktopPetConfig::default().enabled);
    }
}
