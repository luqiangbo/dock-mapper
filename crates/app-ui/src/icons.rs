//! Only icons verified against gpui-kit-assets 0.13.0/default-icons.txt.
use gpui_kit::component::IconName;
#[derive(Debug, Clone, Copy)]
pub enum ActionIcon {
    Studio,
    Dashboard,
    History,
    Clipboard,
    KeyMapping,
    Translation,
    Settings,
    Capture,
    Copy,
    Search,
    Pause,
    Resume,
    Close,
}
pub fn icon(action: ActionIcon) -> IconName {
    match action {
        ActionIcon::Studio | ActionIcon::Capture => IconName::Frame,
        ActionIcon::Dashboard => IconName::LayoutDashboard,
        ActionIcon::History => IconName::FileText,
        ActionIcon::Clipboard | ActionIcon::Copy => IconName::Copy,
        ActionIcon::KeyMapping => IconName::Replace,
        ActionIcon::Translation => IconName::Globe,
        ActionIcon::Settings => IconName::Settings,
        ActionIcon::Search => IconName::Search,
        ActionIcon::Pause => IconName::Pause,
        ActionIcon::Resume => IconName::Play,
        ActionIcon::Close => IconName::Close,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::IconNamed as _;
    #[test]
    fn business_icons_are_embedded_in_default_assets() {
        use ActionIcon::*;
        for action in [
            Studio,
            Dashboard,
            History,
            Clipboard,
            KeyMapping,
            Translation,
            Settings,
            Capture,
            Copy,
            Search,
            Pause,
            Resume,
            Close,
        ] {
            let path = icon(action).path();
            assert!(
                gpui_kit::assets::Assets::get(path.as_ref()).is_some(),
                "missing default asset: {path}"
            );
        }
    }
}
