//! 全量 `gpui-kit` 亮/暗双组主题注册表与持久化回退解析。
//! 亮色组首位固定为 `Default Light`，暗色组首位固定为 `Default Dark`，
//! 并在应用启动时通过 `ThemeRegistry::load_themes_from_str` 一次性注册全部内置主题。

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::gpui::{App, SharedString};
use std::rc::Rc;

pub const DEFAULT_LIGHT_THEME: &str = "GitHub Light";
pub const DEFAULT_DARK_THEME: &str = "GitHub Dark";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeCatalogEntry {
    pub name: &'static str,
    pub label: &'static str,
    pub mode: ThemeMode,
}

/// 亮色主题目录（第 1 项固定为 `GitHub Light`）。
pub const LIGHT_THEME_CATALOG: &[ThemeCatalogEntry] = &[
    ThemeCatalogEntry { name: "GitHub Light", label: "GitHub Light（默认亮色）", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Default Light", label: "Default Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Adventure Light", label: "Adventure Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Ayu Light", label: "Ayu Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Catppuccin Latte", label: "Catppuccin Latte", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Everforest Light", label: "Everforest Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Gruvbox Light", label: "Gruvbox Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Harper Light", label: "Harper Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "macOS Classic Light", label: "macOS Classic Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Mellifluous Light", label: "Mellifluous Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Monochrome Light", label: "Monochrome Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Nord Light", label: "Nord Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "One Light", label: "One Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Rose Pine Dawn", label: "Rose Pine Dawn", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Solarized Light", label: "Solarized Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Tokyo Night Light", label: "Tokyo Night Light", mode: ThemeMode::Light },
];

/// 暗色主题目录（第 1 项固定为 `GitHub Dark`）。
pub const DARK_THEME_CATALOG: &[ThemeCatalogEntry] = &[
    ThemeCatalogEntry { name: "GitHub Dark", label: "GitHub Dark（默认暗色）", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Default Dark", label: "Default Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Adventure Dark", label: "Adventure Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Ayu Dark", label: "Ayu Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Catppuccin Frappe", label: "Catppuccin Frappé", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Catppuccin Macchiato", label: "Catppuccin Macchiato", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Catppuccin Mocha", label: "Catppuccin Mocha", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Dracula", label: "Dracula", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Everforest Dark", label: "Everforest Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Gruvbox Dark", label: "Gruvbox Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Harper Dark", label: "Harper Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "macOS Classic Dark", label: "macOS Classic Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Mellifluous Dark", label: "Mellifluous Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Molokai", label: "Molokai", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Monochrome Dark", label: "Monochrome Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Nord Dark", label: "Nord Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "One Dark", label: "One Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Rose Pine", label: "Rose Pine", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Solarized Dark", label: "Solarized Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Tokyo Night", label: "Tokyo Night", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Twilight", label: "Twilight", mode: ThemeMode::Dark },
];

struct PaletteSpec {
    name: &'static str,
    dark: bool,
    bg: &'static str,
    fg: &'static str,
    surface: &'static str,
    sidebar: &'static str,
    border: &'static str,
    muted: &'static str,
    muted_fg: &'static str,
    primary: &'static str,
    primary_fg: &'static str,
    accent: &'static str,
    accent_fg: &'static str,
    list_active: &'static str,
    list_active_border: &'static str,
    danger: &'static str,
    success: &'static str,
    warning: &'static str,
    info: &'static str,
}

const EXTRA_PALETTES: &[PaletteSpec] = &[
    // ── Light Themes ──────────────────────────────────────────────────────
    PaletteSpec {
        name: "Adventure Light",
        dark: false,
        bg: "#FAF6EF",
        fg: "#2B2620",
        surface: "#F2ECE1",
        sidebar: "#F5F0E6",
        border: "#DFD6C7",
        muted: "#EAE2D4",
        muted_fg: "#766B5D",
        primary: "#B85D19",
        primary_fg: "#FFFDF9",
        accent: "#E7DEC8",
        accent_fg: "#2B2620",
        list_active: "#B85D1924",
        list_active_border: "#B85D19",
        danger: "#C93B2B",
        success: "#2E7D32",
        warning: "#C27D0E",
        info: "#1E6F9F",
    },
    PaletteSpec {
        name: "Ayu Light",
        dark: false,
        bg: "#FAFAFA",
        fg: "#5C6166",
        surface: "#F3F4F5",
        sidebar: "#F8F9FA",
        border: "#E0E4E8",
        muted: "#ECEFF2",
        muted_fg: "#8A9199",
        primary: "#FF9940",
        primary_fg: "#FFFFFF",
        accent: "#E8EEF5",
        accent_fg: "#3E4348",
        list_active: "#399EE624",
        list_active_border: "#399EE6",
        danger: "#F07171",
        success: "#86B300",
        warning: "#F2AE49",
        info: "#399EE6",
    },
    PaletteSpec {
        name: "Catppuccin Latte",
        dark: false,
        bg: "#EFF1F5",
        fg: "#4C4F69",
        surface: "#E6E9EF",
        sidebar: "#E6E9EF",
        border: "#CCD0DA",
        muted: "#DCE0E8",
        muted_fg: "#6C6F85",
        primary: "#1E66F5",
        primary_fg: "#EFF1F5",
        accent: "#DCE0E8",
        accent_fg: "#4C4F69",
        list_active: "#1E66F526",
        list_active_border: "#1E66F5",
        danger: "#D20F39",
        success: "#40A02B",
        warning: "#DF8E1D",
        info: "#04A5E5",
    },
    PaletteSpec {
        name: "Everforest Light",
        dark: false,
        bg: "#FDF6E3",
        fg: "#5C6A72",
        surface: "#F4F0D9",
        sidebar: "#F3EAD3",
        border: "#DDD8BE",
        muted: "#EAE4CA",
        muted_fg: "#829181",
        primary: "#8DA101",
        primary_fg: "#FDF6E3",
        accent: "#E6E2CC",
        accent_fg: "#4A565D",
        list_active: "#8DA10126",
        list_active_border: "#8DA101",
        danger: "#F85552",
        success: "#8DA101",
        warning: "#DFA000",
        info: "#3A94C5",
    },
    PaletteSpec {
        name: "GitHub Light",
        dark: false,
        bg: "#FFFFFF",
        fg: "#1F2328",
        surface: "#F6F8FA",
        sidebar: "#F6F8FA",
        border: "#D0D7DE",
        muted: "#EFF2F5",
        muted_fg: "#656D76",
        primary: "#0969DA",
        primary_fg: "#FFFFFF",
        accent: "#EAEEF2",
        accent_fg: "#1F2328",
        list_active: "#0969DA22",
        list_active_border: "#0969DA",
        danger: "#CF222E",
        success: "#1A7F37",
        warning: "#9A6700",
        info: "#0969DA",
    },
    PaletteSpec {
        name: "Gruvbox Light",
        dark: false,
        bg: "#FBF1C7",
        fg: "#3C3836",
        surface: "#F2E5BC",
        sidebar: "#EBDBB2",
        border: "#D5C4A1",
        muted: "#E5D5AD",
        muted_fg: "#665C54",
        primary: "#AF3A03",
        primary_fg: "#FBF1C7",
        accent: "#DFCFA8",
        accent_fg: "#282828",
        list_active: "#07667826",
        list_active_border: "#076678",
        danger: "#CC241D",
        success: "#79740E",
        warning: "#B57614",
        info: "#076678",
    },
    PaletteSpec {
        name: "Harper Light",
        dark: false,
        bg: "#F7F8FA",
        fg: "#24292F",
        surface: "#EDF0F5",
        sidebar: "#F0F3F7",
        border: "#D5DCE4",
        muted: "#E4E9F0",
        muted_fg: "#57606A",
        primary: "#2F6FEB",
        primary_fg: "#FFFFFF",
        accent: "#E1E7F0",
        accent_fg: "#24292F",
        list_active: "#2F6FEB24",
        list_active_border: "#2F6FEB",
        danger: "#D93025",
        success: "#1E8E3E",
        warning: "#E37400",
        info: "#1A73E8",
    },
    PaletteSpec {
        name: "macOS Classic Light",
        dark: false,
        bg: "#FFFFFF",
        fg: "#1D1D1F",
        surface: "#F5F5F7",
        sidebar: "#F2F2F7",
        border: "#D2D2D7",
        muted: "#ECECF0",
        muted_fg: "#6E6E73",
        primary: "#007AFF",
        primary_fg: "#FFFFFF",
        accent: "#E5E5EA",
        accent_fg: "#1D1D1F",
        list_active: "#007AFF24",
        list_active_border: "#007AFF",
        danger: "#FF3B30",
        success: "#34C759",
        warning: "#FF9500",
        info: "#007AFF",
    },
    PaletteSpec {
        name: "Mellifluous Light",
        dark: false,
        bg: "#F7F5F2",
        fg: "#2E2B28",
        surface: "#EFECE7",
        sidebar: "#F1EEE9",
        border: "#DDD7CE",
        muted: "#E7E2DA",
        muted_fg: "#726B63",
        primary: "#6B5CA5",
        primary_fg: "#FFFFFF",
        accent: "#E5DFD6",
        accent_fg: "#2E2B28",
        list_active: "#6B5CA524",
        list_active_border: "#6B5CA5",
        danger: "#C44536",
        success: "#3D7A5A",
        warning: "#B87D2B",
        info: "#457B9D",
    },
    PaletteSpec {
        name: "Monochrome Light",
        dark: false,
        bg: "#FAFAFA",
        fg: "#111111",
        surface: "#F2F2F2",
        sidebar: "#F4F4F4",
        border: "#D8D8D8",
        muted: "#EAEAEA",
        muted_fg: "#666666",
        primary: "#1A1A1A",
        primary_fg: "#FAFAFA",
        accent: "#E2E2E2",
        accent_fg: "#111111",
        list_active: "#1A1A1A1A",
        list_active_border: "#444444",
        danger: "#DC2626",
        success: "#16A34A",
        warning: "#CA8A04",
        info: "#2563EB",
    },
    PaletteSpec {
        name: "Nord Light",
        dark: false,
        bg: "#ECEFF4",
        fg: "#2E3440",
        surface: "#E5E9F0",
        sidebar: "#E5E9F0",
        border: "#D8DEE9",
        muted: "#DDE3EC",
        muted_fg: "#4C566A",
        primary: "#5E81AC",
        primary_fg: "#ECEFF4",
        accent: "#D8DEE9",
        accent_fg: "#2E3440",
        list_active: "#5E81AC28",
        list_active_border: "#5E81AC",
        danger: "#BF616A",
        success: "#A3BE8C",
        warning: "#D08770",
        info: "#81A1C1",
    },
    PaletteSpec {
        name: "One Light",
        dark: false,
        bg: "#FAFAFA",
        fg: "#383A42",
        surface: "#F0F0F1",
        sidebar: "#EAEAEB",
        border: "#D4D4D6",
        muted: "#E5E5E6",
        muted_fg: "#696C77",
        primary: "#4078F2",
        primary_fg: "#FFFFFF",
        accent: "#DFDFE1",
        accent_fg: "#383A42",
        list_active: "#4078F226",
        list_active_border: "#4078F2",
        danger: "#E45649",
        success: "#50A14F",
        warning: "#C18401",
        info: "#0184BC",
    },
    PaletteSpec {
        name: "Rose Pine Dawn",
        dark: false,
        bg: "#FAF4ED",
        fg: "#575279",
        surface: "#F2E9E1",
        sidebar: "#F2E9E1",
        border: "#DFDAD9",
        muted: "#EAE0D7",
        muted_fg: "#797593",
        primary: "#D7827E",
        primary_fg: "#FAF4ED",
        accent: "#EAE0D7",
        accent_fg: "#575279",
        list_active: "#28698324",
        list_active_border: "#286983",
        danger: "#B4637A",
        success: "#56949F",
        warning: "#EA9D34",
        info: "#286983",
    },
    PaletteSpec {
        name: "Solarized Light",
        dark: false,
        bg: "#FDF6E3",
        fg: "#586E75",
        surface: "#EEE8D5",
        sidebar: "#EEE8D5",
        border: "#D9D2BE",
        muted: "#E6DFCB",
        muted_fg: "#839496",
        primary: "#268BD2",
        primary_fg: "#FDF6E3",
        accent: "#E3DCC7",
        accent_fg: "#073642",
        list_active: "#268BD226",
        list_active_border: "#268BD2",
        danger: "#DC322F",
        success: "#859900",
        warning: "#B58900",
        info: "#2AA198",
    },
    PaletteSpec {
        name: "Tokyo Night Light",
        dark: false,
        bg: "#E1E2E7",
        fg: "#3760BF",
        surface: "#D5D6DB",
        sidebar: "#D8D9DF",
        border: "#C4C6CE",
        muted: "#CECFD6",
        muted_fg: "#6172B0",
        primary: "#2E7DE9",
        primary_fg: "#FFFFFF",
        accent: "#C9CBD4",
        accent_fg: "#283457",
        list_active: "#2E7DE926",
        list_active_border: "#2E7DE9",
        danger: "#F52A65",
        success: "#587539",
        warning: "#8C6C3E",
        info: "#007197",
    },
    // ── Dark Themes ───────────────────────────────────────────────────────
    PaletteSpec {
        name: "Adventure Dark",
        dark: true,
        bg: "#191714",
        fg: "#EFE9DF",
        surface: "#221F1B",
        sidebar: "#1E1B18",
        border: "#363029",
        muted: "#2C2721",
        muted_fg: "#A89F91",
        primary: "#E08B3E",
        primary_fg: "#191714",
        accent: "#332D26",
        accent_fg: "#EFE9DF",
        list_active: "#E08B3E30",
        list_active_border: "#E08B3E",
        danger: "#E5534B",
        success: "#57AB5A",
        warning: "#E09F3E",
        info: "#58A6FF",
    },
    PaletteSpec {
        name: "Ayu Dark",
        dark: true,
        bg: "#0B0E14",
        fg: "#BFBDB6",
        surface: "#11151C",
        sidebar: "#0F131A",
        border: "#1F2430",
        muted: "#1A1F29",
        muted_fg: "#6C7380",
        primary: "#E6B450",
        primary_fg: "#0B0E14",
        accent: "#1C222E",
        accent_fg: "#E6E1CF",
        list_active: "#39BAE62E",
        list_active_border: "#39BAE6",
        danger: "#F07178",
        success: "#AAD94C",
        warning: "#FFB454",
        info: "#59C2FF",
    },
    PaletteSpec {
        name: "Catppuccin Frappe",
        dark: true,
        bg: "#303446",
        fg: "#C6D0F5",
        surface: "#292C3C",
        sidebar: "#232634",
        border: "#414559",
        muted: "#3B3F52",
        muted_fg: "#A5ADCE",
        primary: "#8CAAEE",
        primary_fg: "#232634",
        accent: "#414559",
        accent_fg: "#C6D0F5",
        list_active: "#8CAAEE33",
        list_active_border: "#8CAAEE",
        danger: "#E78284",
        success: "#A6D189",
        warning: "#E5C890",
        info: "#85C1DC",
    },
    PaletteSpec {
        name: "Catppuccin Macchiato",
        dark: true,
        bg: "#24273A",
        fg: "#CAD3F5",
        surface: "#1E2030",
        sidebar: "#181926",
        border: "#363A4F",
        muted: "#30344A",
        muted_fg: "#A5ADCB",
        primary: "#8AADF4",
        primary_fg: "#181926",
        accent: "#363A4F",
        accent_fg: "#CAD3F5",
        list_active: "#8AADF433",
        list_active_border: "#8AADF4",
        danger: "#ED8796",
        success: "#A6DA95",
        warning: "#EED49F",
        info: "#7DC4E4",
    },
    PaletteSpec {
        name: "Catppuccin Mocha",
        dark: true,
        bg: "#1E1E2E",
        fg: "#CDD6F4",
        surface: "#181825",
        sidebar: "#11111B",
        border: "#313244",
        muted: "#2A2B3D",
        muted_fg: "#A6ADC8",
        primary: "#89B4FA",
        primary_fg: "#11111B",
        accent: "#313244",
        accent_fg: "#CDD6F4",
        list_active: "#89B4FA33",
        list_active_border: "#89B4FA",
        danger: "#F38BA8",
        success: "#A6E3A1",
        warning: "#F9E2AF",
        info: "#89DCEB",
    },
    PaletteSpec {
        name: "Dracula",
        dark: true,
        bg: "#282A36",
        fg: "#F8F8F2",
        surface: "#21222C",
        sidebar: "#1D1E27",
        border: "#44475A",
        muted: "#343746",
        muted_fg: "#9EA4C1",
        primary: "#BD93F9",
        primary_fg: "#1D1E27",
        accent: "#44475A",
        accent_fg: "#F8F8F2",
        list_active: "#BD93F933",
        list_active_border: "#BD93F9",
        danger: "#FF5555",
        success: "#50FA7B",
        warning: "#F1FA8C",
        info: "#8BE9FD",
    },
    PaletteSpec {
        name: "Everforest Dark",
        dark: true,
        bg: "#2D353B",
        fg: "#D3C6AA",
        surface: "#272E33",
        sidebar: "#232A2E",
        border: "#475258",
        muted: "#343F44",
        muted_fg: "#9DA9A0",
        primary: "#A7C080",
        primary_fg: "#232A2E",
        accent: "#3D484D",
        accent_fg: "#D3C6AA",
        list_active: "#A7C08030",
        list_active_border: "#A7C080",
        danger: "#E67E80",
        success: "#A7C080",
        warning: "#DBBC7F",
        info: "#7FBBB3",
    },
    PaletteSpec {
        name: "GitHub Dark",
        dark: true,
        bg: "#0D1117",
        fg: "#E6EDF3",
        surface: "#161B22",
        sidebar: "#010409",
        border: "#30363D",
        muted: "#21262D",
        muted_fg: "#8B949E",
        primary: "#2F81F7",
        primary_fg: "#FFFFFF",
        accent: "#21262D",
        accent_fg: "#E6EDF3",
        list_active: "#2F81F733",
        list_active_border: "#2F81F7",
        danger: "#F85149",
        success: "#3FB950",
        warning: "#D29922",
        info: "#58A6FF",
    },
    PaletteSpec {
        name: "Gruvbox Dark",
        dark: true,
        bg: "#282828",
        fg: "#EBDBB2",
        surface: "#1D2021",
        sidebar: "#1D2021",
        border: "#3C3836",
        muted: "#32302F",
        muted_fg: "#A89984",
        primary: "#FE8019",
        primary_fg: "#1D2021",
        accent: "#3C3836",
        accent_fg: "#FBF1C7",
        list_active: "#83A59833",
        list_active_border: "#83A598",
        danger: "#FB4934",
        success: "#B8BB26",
        warning: "#FABD2F",
        info: "#83A598",
    },
    PaletteSpec {
        name: "Harper Dark",
        dark: true,
        bg: "#14181F",
        fg: "#E4E9F2",
        surface: "#1B212C",
        sidebar: "#10141A",
        border: "#2A3342",
        muted: "#222A38",
        muted_fg: "#8D99AE",
        primary: "#5B9BFF",
        primary_fg: "#0E131B",
        accent: "#252F3F",
        accent_fg: "#E4E9F2",
        list_active: "#5B9BFF30",
        list_active_border: "#5B9BFF",
        danger: "#F87171",
        success: "#4ADE80",
        warning: "#FBBF24",
        info: "#38BDF8",
    },
    PaletteSpec {
        name: "macOS Classic Dark",
        dark: true,
        bg: "#1E1E1E",
        fg: "#F5F5F7",
        surface: "#252526",
        sidebar: "#1C1C1E",
        border: "#38383A",
        muted: "#2C2C2E",
        muted_fg: "#98989D",
        primary: "#0A84FF",
        primary_fg: "#FFFFFF",
        accent: "#3A3A3C",
        accent_fg: "#F5F5F7",
        list_active: "#0A84FF33",
        list_active_border: "#0A84FF",
        danger: "#FF453A",
        success: "#30D158",
        warning: "#FF9F0A",
        info: "#64D2FF",
    },
    PaletteSpec {
        name: "Mellifluous Dark",
        dark: true,
        bg: "#1A1A1A",
        fg: "#DAD6D0",
        surface: "#212121",
        sidebar: "#161616",
        border: "#323232",
        muted: "#292929",
        muted_fg: "#99938B",
        primary: "#A899D6",
        primary_fg: "#161616",
        accent: "#2E2E2E",
        accent_fg: "#DAD6D0",
        list_active: "#A899D630",
        list_active_border: "#A899D6",
        danger: "#D67A76",
        success: "#88B38F",
        warning: "#D6B076",
        info: "#7FA6C7",
    },
    PaletteSpec {
        name: "Molokai",
        dark: true,
        bg: "#1B1D1E",
        fg: "#F8F8F2",
        surface: "#232526",
        sidebar: "#161819",
        border: "#383A3B",
        muted: "#2C2E2F",
        muted_fg: "#8F908A",
        primary: "#A6E22E",
        primary_fg: "#1B1D1E",
        accent: "#333536",
        accent_fg: "#F8F8F2",
        list_active: "#66D9EF30",
        list_active_border: "#66D9EF",
        danger: "#F92672",
        success: "#A6E22E",
        warning: "#FD971F",
        info: "#66D9EF",
    },
    PaletteSpec {
        name: "Monochrome Dark",
        dark: true,
        bg: "#121212",
        fg: "#F2F2F2",
        surface: "#1B1B1B",
        sidebar: "#0D0D0D",
        border: "#2E2E2E",
        muted: "#242424",
        muted_fg: "#999999",
        primary: "#EAEAEA",
        primary_fg: "#121212",
        accent: "#2A2A2A",
        accent_fg: "#F2F2F2",
        list_active: "#FFFFFF24",
        list_active_border: "#888888",
        danger: "#F87171",
        success: "#4ADE80",
        warning: "#FACC15",
        info: "#60A5FA",
    },
    PaletteSpec {
        name: "Nord Dark",
        dark: true,
        bg: "#2E3440",
        fg: "#ECEFF4",
        surface: "#3B4252",
        sidebar: "#272C36",
        border: "#4C566A",
        muted: "#3B4252",
        muted_fg: "#A5B1C6",
        primary: "#88C0D0",
        primary_fg: "#2E3440",
        accent: "#434C5E",
        accent_fg: "#ECEFF4",
        list_active: "#88C0D033",
        list_active_border: "#88C0D0",
        danger: "#BF616A",
        success: "#A3BE8C",
        warning: "#EBCB8B",
        info: "#81A1C1",
    },
    PaletteSpec {
        name: "One Dark",
        dark: true,
        bg: "#282C34",
        fg: "#ABB2BF",
        surface: "#21252B",
        sidebar: "#21252B",
        border: "#3A3F4B",
        muted: "#2F343F",
        muted_fg: "#7F848E",
        primary: "#61AFEF",
        primary_fg: "#21252B",
        accent: "#353B45",
        accent_fg: "#DCDFE4",
        list_active: "#61AFEF33",
        list_active_border: "#61AFEF",
        danger: "#E06C75",
        success: "#98C379",
        warning: "#E5C07B",
        info: "#56B6C2",
    },
    PaletteSpec {
        name: "Rose Pine",
        dark: true,
        bg: "#191724",
        fg: "#E0DEF4",
        surface: "#1F1D2E",
        sidebar: "#14121E",
        border: "#312E47",
        muted: "#26233A",
        muted_fg: "#908CAA",
        primary: "#EBBCBA",
        primary_fg: "#191724",
        accent: "#2A273F",
        accent_fg: "#E0DEF4",
        list_active: "#C4A7E733",
        list_active_border: "#C4A7E7",
        danger: "#EB6F92",
        success: "#9CCFD8",
        warning: "#F6C177",
        info: "#31748F",
    },
    PaletteSpec {
        name: "Solarized Dark",
        dark: true,
        bg: "#002B36",
        fg: "#93A1A1",
        surface: "#073642",
        sidebar: "#00212B",
        border: "#154652",
        muted: "#0B3E4B",
        muted_fg: "#657B83",
        primary: "#268BD2",
        primary_fg: "#FDF6E3",
        accent: "#0E4654",
        accent_fg: "#EEE8D5",
        list_active: "#268BD233",
        list_active_border: "#268BD2",
        danger: "#DC322F",
        success: "#859900",
        warning: "#B58900",
        info: "#2AA198",
    },
    PaletteSpec {
        name: "Tokyo Night",
        dark: true,
        bg: "#1A1B26",
        fg: "#C0CAF5",
        surface: "#16161E",
        sidebar: "#16161E",
        border: "#292E42",
        muted: "#24283B",
        muted_fg: "#7AA2F7",
        primary: "#7AA2F7",
        primary_fg: "#16161E",
        accent: "#292E42",
        accent_fg: "#C0CAF5",
        list_active: "#7AA2F733",
        list_active_border: "#7AA2F7",
        danger: "#F7768E",
        success: "#9ECE6A",
        warning: "#E0AF68",
        info: "#7DCFFF",
    },
    PaletteSpec {
        name: "Twilight",
        dark: true,
        bg: "#141414",
        fg: "#F7F7F7",
        surface: "#1C1C1C",
        sidebar: "#111111",
        border: "#2E2E2E",
        muted: "#242424",
        muted_fg: "#999999",
        primary: "#7587A6",
        primary_fg: "#FFFFFF",
        accent: "#2B2B2B",
        accent_fg: "#F7F7F7",
        list_active: "#7587A633",
        list_active_border: "#7587A6",
        danger: "#CF6A4C",
        success: "#8F9D6A",
        warning: "#F9EE98",
        info: "#7587A6",
    },
];

fn build_builtin_theme_set_json() -> String {
    let themes: Vec<serde_json::Value> = EXTRA_PALETTES
        .iter()
        .map(|p| {
            let mode = if p.dark { "dark" } else { "light" };
            let switch_bg = p.border;
            let scroll_thumb = if p.dark { "#FFFFFF3A" } else { "#00000033" };
            let scroll_hover = if p.dark { "#FFFFFF60" } else { "#00000055" };
            let overlay = if p.dark { "#0000004D" } else { "#00000012" };
            let color_entries: &[(&str, &str)] = &[
                ("background", p.bg),
                ("foreground", p.fg),
                ("border", p.border),
                ("window.border", p.border),
                ("input.border", p.border),
                ("ring", p.primary),
                ("caret", p.fg),
                ("primary.background", p.primary),
                ("primary.hover.background", p.primary),
                ("primary.active.background", p.primary),
                ("primary.foreground", p.primary_fg),
                ("secondary.background", p.muted),
                ("secondary.hover.background", p.accent),
                ("secondary.active.background", p.accent),
                ("secondary.foreground", p.fg),
                ("accent.background", p.accent),
                ("accent.foreground", p.accent_fg),
                ("muted.background", p.muted),
                ("muted.foreground", p.muted_fg),
                ("popover.background", p.bg),
                ("popover.foreground", p.fg),
                ("group_box.background", p.surface),
                ("group_box.foreground", p.fg),
                ("accordion.background", p.bg),
                ("sidebar.background", p.sidebar),
                ("sidebar.foreground", p.fg),
                ("sidebar.border", p.border),
                ("sidebar.accent.background", p.list_active),
                ("sidebar.accent.foreground", p.primary),
                ("sidebar.primary.background", p.primary),
                ("sidebar.primary.foreground", p.primary_fg),
                ("title_bar.background", p.surface),
                ("title_bar.border", p.border),
                ("status_bar.background", p.surface),
                ("status_bar.border", p.border),
                ("tab_bar.background", p.surface),
                ("tab_bar.segmented.background", p.surface),
                ("tab.background", "#00000000"),
                ("tab.foreground", p.muted_fg),
                ("tab.active.background", p.bg),
                ("tab.active.foreground", p.primary),
                ("list.background", p.bg),
                ("list.even.background", p.surface),
                ("list.head.background", p.surface),
                ("list.hover.background", p.accent),
                ("list.active.background", p.list_active),
                ("list.active.border", p.list_active_border),
                ("list.highlight.foreground", p.primary),
                ("table.background", p.bg),
                ("table.even.background", p.surface),
                ("table.head.background", p.surface),
                ("table.head.foreground", p.muted_fg),
                ("table.hover.background", p.accent),
                ("table.active.background", p.list_active),
                ("table.active.border", p.list_active_border),
                ("table.row.border", p.border),
                ("progress_bar.background", p.primary),
                ("slider.bar.background", p.primary),
                ("slider.thumb.background", p.bg),
                ("switch.background", switch_bg),
                ("skeleton.background", p.surface),
                ("selection.background", p.list_active),
                ("drag_border", p.primary),
                ("drop_target.background", p.list_active),
                ("link", p.primary),
                ("link.hover", p.primary),
                ("link.active", p.primary),
                ("scrollbar.background", "#00000000"),
                ("scrollbar.thumb.background", scroll_thumb),
                ("scrollbar.thumb.hover.background", scroll_hover),
                ("danger.background", p.danger),
                ("danger.foreground", "#FFFFFF"),
                ("success.background", p.success),
                ("success.foreground", "#FFFFFF"),
                ("warning.background", p.warning),
                ("warning.foreground", "#FFFFFF"),
                ("info.background", p.info),
                ("info.foreground", "#FFFFFF"),
                ("overlay", overlay),
            ];
            let colors: serde_json::Map<String, serde_json::Value> = color_entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_string())))
                .collect();
            serde_json::json!({
                "is_default": false,
                "name": p.name,
                "mode": mode,
                "colors": serde_json::Value::Object(colors)
            })
        })
        .collect();

    serde_json::json!({
        "name": "DockMapper Built-in gpui-kit Themes",
        "themes": themes
    })
    .to_string()
}

/// 将全套内置亮/暗主题幂等注册到 `gpui-kit` 全局 `ThemeRegistry`。
pub fn ensure_builtin_themes_loaded(cx: &mut App) {
    let already_loaded = ThemeRegistry::global(cx)
        .themes()
        .contains_key(&SharedString::from("Tokyo Night"));
    if already_loaded {
        return;
    }
    let json = build_builtin_theme_set_json();
    if let Err(err) = ThemeRegistry::global_mut(cx).load_themes_from_str(&json) {
        tracing::error!("加载内置 gpui-kit 主题集合失败：{err}");
    }
}

/// 解析亮色主题名（不合法、为空或误传暗色名时回退至亮色第 1 项 `Default Light`）。
pub fn resolve_light_theme_name(raw: &str) -> &'static str {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return DEFAULT_LIGHT_THEME;
    }
    LIGHT_THEME_CATALOG
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(trimmed))
        .map(|e| e.name)
        .unwrap_or(DEFAULT_LIGHT_THEME)
}

/// 解析暗色主题名（不合法、为空或误传亮色名时回退至暗色第 1 项 `Default Dark`）。
pub fn resolve_dark_theme_name(raw: &str) -> &'static str {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return DEFAULT_DARK_THEME;
    }
    DARK_THEME_CATALOG
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(trimmed))
        .map(|e| e.name)
        .unwrap_or(DEFAULT_DARK_THEME)
}

/// 根据外观模式（`light`/`dark`/`system`）与系统深色状态解析生效模式与具体主题名。
pub fn resolve_active_theme_for_mode(
    theme_mode: &str,
    system_is_dark: bool,
    light_theme_name: &str,
    dark_theme_name: &str,
) -> (ThemeMode, &'static str) {
    let resolved_light = resolve_light_theme_name(light_theme_name);
    let resolved_dark = resolve_dark_theme_name(dark_theme_name);
    match theme_mode.trim().to_ascii_lowercase().as_str() {
        "dark" => (ThemeMode::Dark, resolved_dark),
        "system" => {
            if system_is_dark {
                (ThemeMode::Dark, resolved_dark)
            } else {
                (ThemeMode::Light, resolved_light)
            }
        }
        _ => (ThemeMode::Light, resolved_light),
    }
}

/// 统一将外观模式、亮色主题、暗色主题与 UI 字体应用到全局 `gpui-kit` 主题系统。
pub fn apply_theme_and_font(
    theme_mode: &str,
    light_theme_name: &str,
    dark_theme_name: &str,
    ui_font: &str,
    cx: &mut App,
) {
    ensure_builtin_themes_loaded(cx);

    let light_key = SharedString::from(resolve_light_theme_name(light_theme_name));
    let dark_key = SharedString::from(resolve_dark_theme_name(dark_theme_name));

    let (light_cfg, dark_cfg) = {
        let registry = ThemeRegistry::global(cx);
        let light = registry
            .themes()
            .get(&light_key)
            .cloned()
            .unwrap_or_else(|| Rc::clone(registry.default_light_theme()));
        let dark = registry
            .themes()
            .get(&dark_key)
            .cloned()
            .unwrap_or_else(|| Rc::clone(registry.default_dark_theme()));
        (light, dark)
    };

    Theme::update(cx, |theme| {
        theme.light_theme = light_cfg;
        theme.dark_theme = dark_cfg;
    });

    match theme_mode.trim().to_ascii_lowercase().as_str() {
        "dark" => Theme::change(ThemeMode::Dark, None, cx),
        "system" => Theme::sync_system_appearance(None, cx),
        _ => Theme::change(ThemeMode::Light, None, cx),
    }

    let font = ui_font.trim();
    if !font.is_empty() {
        let font_owned = font.to_string();
        Theme::update(cx, |theme| {
            theme.font_family = font_owned.into();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::theme::ThemeSet;
    use std::collections::HashSet;

    #[test]
    fn builtin_theme_set_json_parses_cleanly_and_covers_all_catalog_entries() {
        let json = build_builtin_theme_set_json();
        let parsed: ThemeSet =
            serde_json::from_str(&json).expect("built-in gpui-kit ThemeSet JSON must parse");
        let parsed_names: HashSet<String> =
            parsed.themes.iter().map(|t| t.name.to_string()).collect();

        assert_eq!(LIGHT_THEME_CATALOG[0].name, "GitHub Light");
        assert_eq!(DARK_THEME_CATALOG[0].name, "GitHub Dark");
        assert_eq!(LIGHT_THEME_CATALOG[0].name, DEFAULT_LIGHT_THEME);
        assert_eq!(DARK_THEME_CATALOG[0].name, DEFAULT_DARK_THEME);

        for entry in LIGHT_THEME_CATALOG
            .iter()
            .filter(|e| e.name != "Default Light")
        {
            assert!(
                parsed_names.contains(entry.name),
                "missing light theme in JSON: {}",
                entry.name
            );
            let cfg = parsed
                .themes
                .iter()
                .find(|t| t.name.as_ref() == entry.name)
                .unwrap();
            assert!(!cfg.mode.is_dark(), "light theme must have light mode: {}", entry.name);
        }
        for entry in DARK_THEME_CATALOG
            .iter()
            .filter(|e| e.name != "Default Dark")
        {
            assert!(
                parsed_names.contains(entry.name),
                "missing dark theme in JSON: {}",
                entry.name
            );
            let cfg = parsed
                .themes
                .iter()
                .find(|t| t.name.as_ref() == entry.name)
                .unwrap();
            assert!(cfg.mode.is_dark(), "dark theme must have dark mode: {}", entry.name);
        }
    }

    #[test]
    fn light_and_dark_groups_are_disjoint_and_fallback_to_first_default() {
        let light_names: HashSet<&str> = LIGHT_THEME_CATALOG.iter().map(|e| e.name).collect();
        let dark_names: HashSet<&str> = DARK_THEME_CATALOG.iter().map(|e| e.name).collect();
        assert!(light_names.is_disjoint(&dark_names));

        // Legacy/empty/cross-mode names fall back to each group's #1 default
        assert_eq!(resolve_light_theme_name(""), DEFAULT_LIGHT_THEME);
        assert_eq!(resolve_light_theme_name("Default"), DEFAULT_LIGHT_THEME);
        assert_eq!(resolve_light_theme_name("Tokyo Night"), DEFAULT_LIGHT_THEME);
        assert_eq!(resolve_light_theme_name("catppuccin latte"), "Catppuccin Latte");

        assert_eq!(resolve_dark_theme_name(""), DEFAULT_DARK_THEME);
        assert_eq!(resolve_dark_theme_name("Default"), DEFAULT_DARK_THEME);
        assert_eq!(resolve_dark_theme_name("Ayu Light"), DEFAULT_DARK_THEME);
        assert_eq!(resolve_dark_theme_name("tokyo night"), "Tokyo Night");
    }

    #[test]
    fn mode_and_system_mapping_selects_matching_group_theme() {
        assert_eq!(
            resolve_active_theme_for_mode("light", true, "Nord Light", "Tokyo Night"),
            (ThemeMode::Light, "Nord Light")
        );
        assert_eq!(
            resolve_active_theme_for_mode("dark", false, "Nord Light", "Tokyo Night"),
            (ThemeMode::Dark, "Tokyo Night")
        );
        assert_eq!(
            resolve_active_theme_for_mode("system", false, "Nord Light", "Tokyo Night"),
            (ThemeMode::Light, "Nord Light")
        );
        assert_eq!(
            resolve_active_theme_for_mode("system", true, "Nord Light", "Tokyo Night"),
            (ThemeMode::Dark, "Tokyo Night")
        );
    }
}
