use dock_mapper_core::screenshot::CaptureMode;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    #[default]
    Craft,
    Legacy,
    Community,
}
impl Backend {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut result = Self::Craft;
        for arg in args {
            if let Some(value) = arg.strip_prefix("--capture-editor=") {
                result = match value {
                    "craft" => Self::Craft,
                    "legacy" => Self::Legacy,
                    "community" if cfg!(debug_assertions) => Self::Community,
                    "community" => return Err("社区截图原型仅在调试构建中提供".into()),
                    _ => {
                        return Err(format!(
                            "未知截图交互后端：{value}；可用 craft、legacy 或 community"
                        ))
                    }
                };
            }
        }
        Ok(result)
    }
    pub fn community_for(self, mode: CaptureMode) -> bool {
        self == Self::Community && mode == CaptureMode::Screenshot
    }
}
#[cfg(test)]
mod tests {
    use super::Backend;
    use dock_mapper_core::screenshot::CaptureMode;
    #[test]
    fn default_backend_is_craft() {
        assert_eq!(Backend::default(), Backend::Craft);
        assert_eq!(Backend::parse(Vec::new()).unwrap(), Backend::Craft);
        for mode in [CaptureMode::Screenshot, CaptureMode::QuickOcr, CaptureMode::OcrMarkdown, CaptureMode::SavePath] {
            assert!(!Backend::Craft.community_for(mode));
        }
        assert_eq!(Backend::parse(vec!["--capture-editor=legacy".into()]).unwrap(), Backend::Legacy);
    }
    #[test]
    fn prototype_is_explicit_and_never_intercepts_quick_ocr_or_save_path() {
        assert_eq!(Backend::parse(Vec::new()).unwrap(), Backend::Craft);
        assert_eq!(Backend::parse(vec!["--capture-editor=craft".into()]).unwrap(), Backend::Craft);
        let backend = Backend::parse(vec!["--capture-editor=community".into()]).unwrap();
        assert!(backend.community_for(CaptureMode::Screenshot));
        for mode in [
            CaptureMode::QuickOcr,
            CaptureMode::OcrMarkdown,
            CaptureMode::SavePath,
        ] {
            assert!(!backend.community_for(mode));
        }
        assert!(Backend::parse(vec!["--capture-editor=invalid".into()]).is_err());
    }
}
