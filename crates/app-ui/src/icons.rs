//! Only icons verified against gpui-kit-assets 0.13.0/default-icons.txt.
use gpui_kit::assets::IconName;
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
    Sun,
    Moon,
    System,
    Refresh,
    Export,
    Clear,
    Folder,
    Save,
    Reset,
    Eye,
    EyeOff,
    Add,
    Edit,
    Cpu,
    Memory,
    Network,
    Record,
    Ocr,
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
        ActionIcon::Sun => IconName::Sun,
        ActionIcon::Moon => IconName::Moon,
        ActionIcon::System => IconName::WindowMaximize,
        ActionIcon::Refresh => IconName::RefreshCw,
        ActionIcon::Export => IconName::ExternalLink,
        ActionIcon::Clear => IconName::Delete,
        ActionIcon::Folder => IconName::Folder,
        ActionIcon::Save => IconName::Check,
        ActionIcon::Reset => IconName::Undo,
        ActionIcon::Eye => IconName::Eye,
        ActionIcon::EyeOff => IconName::EyeOff,
        ActionIcon::Add => IconName::Plus,
        ActionIcon::Edit => IconName::Inspector,
        ActionIcon::Cpu => IconName::Cpu,
        ActionIcon::Memory => IconName::MemoryStick,
        ActionIcon::Network => IconName::Network,
        ActionIcon::Record => IconName::Play,
        ActionIcon::Ocr => IconName::Search,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            Sun,
            Moon,
            System,
            Refresh,
            Export,
            Clear,
            Folder,
            Save,
            Reset,
            Eye,
            EyeOff,
            Add,
            Edit,
            Cpu,
            Memory,
            Network,
            Record,
            Ocr,
        ] {
            let path = icon(action).path();
            assert!(
                gpui_kit::assets::Assets::get(path.as_ref()).is_some(),
                "missing default asset: {path}"
            );
        }
    }
}
