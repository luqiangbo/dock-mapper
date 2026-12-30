//! 全量 `gpui-kit` 亮/暗双组主题注册表与持久化回退解析。
//! 亮色组首位固定为 `Default Light`（`gpui-kit` 内置默认亮色），
//! 暗色组首位固定为 `Default Dark`（`gpui-kit` 内置默认暗色），
//! 其余官方主题目录与 https://gpui-kit.com/zh-CN/component/theme/ 保持一致。

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::gpui::{App, SharedString};
use std::rc::Rc;

pub mod tokens;

pub const DEFAULT_LIGHT_THEME: &str = "Default Light";
pub const DEFAULT_DARK_THEME: &str = "Default Dark";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeCatalogEntry {
    pub name: &'static str,
    pub label: &'static str,
    pub mode: ThemeMode,
}

/// 亮色主题目录（第 1 项固定为 `gpui-kit` 默认 `Default Light`）。
pub const LIGHT_THEME_CATALOG: &[ThemeCatalogEntry] = &[
    ThemeCatalogEntry { name: "Default Light", label: "Default Light（默认亮色）", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Aurora Light", label: "Aurora Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Ayu Light", label: "Ayu Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Catppuccin Latte", label: "Catppuccin Latte", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Everforest Light", label: "Everforest Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Flexoki Light", label: "Flexoki Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Gruvbox Light", label: "Gruvbox Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Hybrid Light", label: "Hybrid Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "macOS Classic Light", label: "macOS Classic Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Mellifluous Light", label: "Mellifluous Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Molokai Light", label: "Molokai Light", mode: ThemeMode::Light },
    ThemeCatalogEntry { name: "Solarized Light", label: "Solarized Light", mode: ThemeMode::Light },
];

/// 暗色主题目录（第 1 项固定为 `gpui-kit` 默认 `Default Dark`）。
pub const DARK_THEME_CATALOG: &[ThemeCatalogEntry] = &[
    ThemeCatalogEntry { name: "Default Dark", label: "Default Dark（默认暗色）", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Adventure", label: "Adventure", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Adventure Time", label: "Adventure Time", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Alduin", label: "Alduin", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Asciinema", label: "Asciinema", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Ayu Dark", label: "Ayu Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Catppuccin Frappe", label: "Catppuccin Frappé", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Catppuccin Macchiato", label: "Catppuccin Macchiato", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Catppuccin Mocha", label: "Catppuccin Mocha", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Everforest Dark", label: "Everforest Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Fahrenheit", label: "Fahrenheit", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Flexoki Dark", label: "Flexoki Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Gruvbox Dark", label: "Gruvbox Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Harper", label: "Harper", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Hybrid Dark", label: "Hybrid Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Jellybeans", label: "Jellybeans", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Kibble", label: "Kibble", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "macOS Classic Dark", label: "macOS Classic Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Mellifluous Dark", label: "Mellifluous Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Molokai Dark", label: "Molokai Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Solarized Dark", label: "Solarized Dark", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Spaceduck", label: "Spaceduck", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Tokyo Moon", label: "Tokyo Moon", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Tokyo Night", label: "Tokyo Night", mode: ThemeMode::Dark },
    ThemeCatalogEntry { name: "Tokyo Storm", label: "Tokyo Storm", mode: ThemeMode::Dark },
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
        name: "Aurora Light",
        dark: false,
        bg: "#F8FAFC",
        fg: "#1E293B",
        surface: "#F1F5F9",
        sidebar: "#F1F5F9",
        border: "#CBD5E1",
        muted: "#E2E8F0",
        muted_fg: "#64748B",
        primary: "#2563EB",
        primary_fg: "#FFFFFF",
        accent: "#DBEAFE",
        accent_fg: "#1E3A8A",
        list_active: "#2563EB1F",
        list_active_border: "#2563EB",
        danger: "#DC2626",
        success: "#16A34A",
        warning: "#D97706",
        info: "#0284C7",
    },
    PaletteSpec {
        name: "Ayu Light",
        dark: false,
        bg: "#FAFAFA",
        fg: "#5C6166",
        surface: "#F3F4F5",
        sidebar: "#F8F9FA",
        border: "#E6E8EB",
        muted: "#ECEEF0",
        muted_fg: "#8A9199",
        primary: "#FF9940",
        primary_fg: "#FFFFFF",
        accent: "#FCE9D5",
        accent_fg: "#5C6166",
        list_active: "#FF994022",
        list_active_border: "#FF9940",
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
        sidebar: "#DCE0E8",
        border: "#CCD0DA",
        muted: "#DCE0E8",
        muted_fg: "#6C6F85",
        primary: "#1E66F5",
        primary_fg: "#EFF1F5",
        accent: "#CCD0DA",
        accent_fg: "#4C4F69",
        list_active: "#1E66F520",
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
        sidebar: "#EFEBD4",
        border: "#E0DCC7",
        muted: "#EAE4CA",
        muted_fg: "#829181",
        primary: "#8DA101",
        primary_fg: "#FDF6E3",
        accent: "#E5E0C5",
        accent_fg: "#5C6A72",
        list_active: "#8DA10122",
        list_active_border: "#8DA101",
        danger: "#F85552",
        success: "#8DA101",
        warning: "#DFA000",
        info: "#3A94C5",
    },
    PaletteSpec {
        name: "Flexoki Light",
        dark: false,
        bg: "#FFFCF0",
        fg: "#100F0F",
        surface: "#F2F0E5",
        sidebar: "#F2F0E5",
        border: "#E6E4D9",
        muted: "#E6E4D9",
        muted_fg: "#6F6E69",
        primary: "#205EA6",
        primary_fg: "#FFFCF0",
        accent: "#DAD8CE",
        accent_fg: "#100F0F",
        list_active: "#205EA620",
        list_active_border: "#205EA6",
        danger: "#AF3029",
        success: "#66800B",
        warning: "#AD8301",
        info: "#24837B",
    },
    PaletteSpec {
        name: "Gruvbox Light",
        dark: false,
        bg: "#FBF1C7",
        fg: "#3C3836",
        surface: "#F2E5BC",
        sidebar: "#EBDBB2",
        border: "#D5C4A1",
        muted: "#EBDBB2",
        muted_fg: "#7C6F64",
        primary: "#D65D0E",
        primary_fg: "#FBF1C7",
        accent: "#E2D3A8",
        accent_fg: "#3C3836",
        list_active: "#D65D0E22",
        list_active_border: "#D65D0E",
        danger: "#CC241D",
        success: "#98971A",
        warning: "#D79921",
        info: "#458588",
    },
    PaletteSpec {
        name: "Hybrid Light",
        dark: false,
        bg: "#F7F8FA",
        fg: "#2E3440",
        surface: "#EEF1F5",
        sidebar: "#E8ECF2",
        border: "#D5DBE3",
        muted: "#E4E8EE",
        muted_fg: "#6B7280",
        primary: "#3B82F6",
        primary_fg: "#FFFFFF",
        accent: "#DBEAFE",
        accent_fg: "#1E3A8A",
        list_active: "#3B82F620",
        list_active_border: "#3B82F6",
        danger: "#D14343",
        success: "#2F9E44",
        warning: "#D97706",
        info: "#0284C7",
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
        list_active: "#007AFF1E",
        list_active_border: "#007AFF",
        danger: "#FF3B30",
        success: "#34C759",
        warning: "#FF9500",
        info: "#0A84FF",
    },
    PaletteSpec {
        name: "Mellifluous Light",
        dark: false,
        bg: "#F8F6F2",
        fg: "#33302D",
        surface: "#F0EDE7",
        sidebar: "#ECE8E1",
        border: "#DCD6CC",
        muted: "#E8E3DB",
        muted_fg: "#7A736A",
        primary: "#8A5A44",
        primary_fg: "#FAF8F5",
        accent: "#E4DDD3",
        accent_fg: "#33302D",
        list_active: "#8A5A4422",
        list_active_border: "#8A5A44",
        danger: "#C24B4B",
        success: "#5E8B5A",
        warning: "#B8862D",
        info: "#4E7EA3",
    },
    PaletteSpec {
        name: "Molokai Light",
        dark: false,
        bg: "#FAFAFA",
        fg: "#272822",
        surface: "#F1F1EE",
        sidebar: "#ECECE8",
        border: "#DCDCD6",
        muted: "#E6E6E0",
        muted_fg: "#75715E",
        primary: "#E61F6E",
        primary_fg: "#FFFFFF",
        accent: "#EAEAE2",
        accent_fg: "#272822",
        list_active: "#E61F6E1E",
        list_active_border: "#E61F6E",
        danger: "#D92662",
        success: "#6E9E00",
        warning: "#D47A00",
        info: "#0089B3",
    },
    PaletteSpec {
        name: "Solarized Light",
        dark: false,
        bg: "#FDF6E3",
        fg: "#657B83",
        surface: "#EEE8D5",
        sidebar: "#EEE8D5",
        border: "#DDD6C1",
        muted: "#E6DFCB",
        muted_fg: "#93A1A1",
        primary: "#268BD2",
        primary_fg: "#FDF6E3",
        accent: "#E2DAC4",
        accent_fg: "#586E75",
        list_active: "#268BD222",
        list_active_border: "#268BD2",
        danger: "#DC322F",
        success: "#859900",
        warning: "#B58900",
        info: "#2AA198",
    },
    // ── Dark Themes ───────────────────────────────────────────────────────
    PaletteSpec {
        name: "Adventure",
        dark: true,
        bg: "#161412",
        fg: "#EAE3D7",
        surface: "#201D1A",
        sidebar: "#1B1815",
        border: "#342F29",
        muted: "#292521",
        muted_fg: "#A89F91",
        primary: "#E58E35",
        primary_fg: "#161412",
        accent: "#322C26",
        accent_fg: "#EAE3D7",
        list_active: "#E58E352B",
        list_active_border: "#E58E35",
        danger: "#E05D5D",
        success: "#6BBF59",
        warning: "#E5B535",
        info: "#59A5D8",
    },
    PaletteSpec {
        name: "Adventure Time",
        dark: true,
        bg: "#1F1D45",
        fg: "#F8DCC0",
        surface: "#272456",
        sidebar: "#19173A",
        border: "#3B3775",
        muted: "#2E2B63",
        muted_fg: "#B5A8C9",
        primary: "#E7741E",
        primary_fg: "#1F1D45",
        accent: "#363270",
        accent_fg: "#F8DCC0",
        list_active: "#E7741E2E",
        list_active_border: "#E7741E",
        danger: "#FC5F5A",
        success: "#4AB118",
        warning: "#EFC11A",
        info: "#1997C6",
    },
    PaletteSpec {
        name: "Alduin",
        dark: true,
        bg: "#1C1C1C",
        fg: "#DFDFDF",
        surface: "#262626",
        sidebar: "#161616",
        border: "#3A3A3A",
        muted: "#303030",
        muted_fg: "#878787",
        primary: "#AF875F",
        primary_fg: "#1C1C1C",
        accent: "#333333",
        accent_fg: "#DFDFDF",
        list_active: "#AF875F2E",
        list_active_border: "#AF875F",
        danger: "#AF5F5F",
        success: "#87875F",
        warning: "#DFDF87",
        info: "#87AFD7",
    },
    PaletteSpec {
        name: "Asciinema",
        dark: true,
        bg: "#121314",
        fg: "#CCCCCC",
        surface: "#1B1D1F",
        sidebar: "#0E0F10",
        border: "#2E3134",
        muted: "#24272A",
        muted_fg: "#8C9196",
        primary: "#4EB4FA",
        primary_fg: "#121314",
        accent: "#292C30",
        accent_fg: "#CCCCCC",
        list_active: "#4EB4FA2B",
        list_active_border: "#4EB4FA",
        danger: "#DD3C69",
        success: "#4E9A06",
        warning: "#D9B76E",
        info: "#4EB4FA",
    },
    PaletteSpec {
        name: "Ayu Dark",
        dark: true,
        bg: "#0B0E14",
        fg: "#BFBDB6",
        surface: "#131721",
        sidebar: "#0F131A",
        border: "#232A38",
        muted: "#1A202D",
        muted_fg: "#6C7380",
        primary: "#FFB454",
        primary_fg: "#0B0E14",
        accent: "#222938",
        accent_fg: "#BFBDB6",
        list_active: "#FFB4542B",
        list_active_border: "#FFB454",
        danger: "#F07178",
        success: "#AAD94C",
        warning: "#E6B450",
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
        muted: "#414559",
        muted_fg: "#A5ADCE",
        primary: "#8CAAEE",
        primary_fg: "#232634",
        accent: "#51576D",
        accent_fg: "#C6D0F5",
        list_active: "#8CAAEE2E",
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
        muted: "#363A4F",
        muted_fg: "#A5ADCB",
        primary: "#8AADF4",
        primary_fg: "#181926",
        accent: "#494D64",
        accent_fg: "#CAD3F5",
        list_active: "#8AADF42E",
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
        muted: "#313244",
        muted_fg: "#A6ADC8",
        primary: "#89B4FA",
        primary_fg: "#11111B",
        accent: "#45475A",
        accent_fg: "#CDD6F4",
        list_active: "#89B4FA2E",
        list_active_border: "#89B4FA",
        danger: "#F38BA8",
        success: "#A6E3A1",
        warning: "#F9E2AF",
        info: "#74C7EC",
    },
    PaletteSpec {
        name: "Everforest Dark",
        dark: true,
        bg: "#2D353B",
        fg: "#D3C6AA",
        surface: "#232A2E",
        sidebar: "#1E2326",
        border: "#475258",
        muted: "#343F44",
        muted_fg: "#859289",
        primary: "#A7C080",
        primary_fg: "#232A2E",
        accent: "#3D484D",
        accent_fg: "#D3C6AA",
        list_active: "#A7C0802E",
        list_active_border: "#A7C080",
        danger: "#E67E80",
        success: "#A7C080",
        warning: "#DBBC7F",
        info: "#7FBBB3",
    },
    PaletteSpec {
        name: "Fahrenheit",
        dark: true,
        bg: "#1D1A18",
        fg: "#F0E0D0",
        surface: "#26211E",
        sidebar: "#171412",
        border: "#3E342E",
        muted: "#302824",
        muted_fg: "#A69080",
        primary: "#E06C43",
        primary_fg: "#1D1A18",
        accent: "#3B302A",
        accent_fg: "#F0E0D0",
        list_active: "#E06C432E",
        list_active_border: "#E06C43",
        danger: "#E05252",
        success: "#98B86A",
        warning: "#E5B567",
        info: "#7BA5B8",
    },
    PaletteSpec {
        name: "Flexoki Dark",
        dark: true,
        bg: "#100F0F",
        fg: "#CECDC3",
        surface: "#1C1B1A",
        sidebar: "#100F0F",
        border: "#282726",
        muted: "#282726",
        muted_fg: "#878580",
        primary: "#4385BE",
        primary_fg: "#100F0F",
        accent: "#343331",
        accent_fg: "#CECDC3",
        list_active: "#4385BE2E",
        list_active_border: "#4385BE",
        danger: "#D14D41",
        success: "#879A39",
        warning: "#D0A215",
        info: "#3AA99F",
    },
    PaletteSpec {
        name: "Gruvbox Dark",
        dark: true,
        bg: "#282828",
        fg: "#EBDBB2",
        surface: "#1D2021",
        sidebar: "#1D2021",
        border: "#504945",
        muted: "#3C3836",
        muted_fg: "#A89984",
        primary: "#FE8019",
        primary_fg: "#1D2021",
        accent: "#504945",
        accent_fg: "#EBDBB2",
        list_active: "#FE80192E",
        list_active_border: "#FE8019",
        danger: "#FB4934",
        success: "#B8BB26",
        warning: "#FABD2F",
        info: "#83A598",
    },
    PaletteSpec {
        name: "Harper",
        dark: true,
        bg: "#181B20",
        fg: "#E2E6ED",
        surface: "#20242B",
        sidebar: "#13161B",
        border: "#303641",
        muted: "#262B34",
        muted_fg: "#8F99A8",
        primary: "#8A82F2",
        primary_fg: "#FFFFFF",
        accent: "#2E3440",
        accent_fg: "#E2E6ED",
        list_active: "#8A82F22E",
        list_active_border: "#8A82F2",
        danger: "#F06277",
        success: "#53C68C",
        warning: "#F0B84B",
        info: "#58B5F0",
    },
    PaletteSpec {
        name: "Hybrid Dark",
        dark: true,
        bg: "#1D1F21",
        fg: "#C5C8C6",
        surface: "#25282C",
        sidebar: "#17191B",
        border: "#373B41",
        muted: "#2D3136",
        muted_fg: "#969896",
        primary: "#81A2BE",
        primary_fg: "#1D1F21",
        accent: "#373B41",
        accent_fg: "#C5C8C6",
        list_active: "#81A2BE2E",
        list_active_border: "#81A2BE",
        danger: "#CC6666",
        success: "#B5BD68",
        warning: "#F0C674",
        info: "#8ABEB7",
    },
    PaletteSpec {
        name: "Jellybeans",
        dark: true,
        bg: "#151515",
        fg: "#E8E8D3",
        surface: "#1F1F1F",
        sidebar: "#101010",
        border: "#353535",
        muted: "#282828",
        muted_fg: "#888888",
        primary: "#8FBFDC",
        primary_fg: "#151515",
        accent: "#303030",
        accent_fg: "#E8E8D3",
        list_active: "#8FBFDC2E",
        list_active_border: "#8FBFDC",
        danger: "#CF6A4C",
        success: "#99AD6A",
        warning: "#FAD07A",
        info: "#8FBFDC",
    },
    PaletteSpec {
        name: "Kibble",
        dark: true,
        bg: "#0E100A",
        fg: "#F7F7F7",
        surface: "#171A12",
        sidebar: "#0A0C07",
        border: "#2D3324",
        muted: "#21261A",
        muted_fg: "#9AA38C",
        primary: "#3449D1",
        primary_fg: "#FFFFFF",
        accent: "#282E20",
        accent_fg: "#F7F7F7",
        list_active: "#3449D133",
        list_active_border: "#5E72EB",
        danger: "#C70031",
        success: "#29CF13",
        warning: "#D8E30E",
        info: "#0798AB",
    },
    PaletteSpec {
        name: "macOS Classic Dark",
        dark: true,
        bg: "#1E1E1E",
        fg: "#F5F5F7",
        surface: "#28282A",
        sidebar: "#232325",
        border: "#3A3A3C",
        muted: "#323234",
        muted_fg: "#98989D",
        primary: "#0A84FF",
        primary_fg: "#FFFFFF",
        accent: "#3A3A3C",
        accent_fg: "#F5F5F7",
        list_active: "#0A84FF2E",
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
        fg: "#DAD5CE",
        surface: "#232220",
        sidebar: "#151413",
        border: "#363330",
        muted: "#2B2927",
        muted_fg: "#999187",
        primary: "#C09A7B",
        primary_fg: "#1A1A1A",
        accent: "#322F2C",
        accent_fg: "#DAD5CE",
        list_active: "#C09A7B2E",
        list_active_border: "#C09A7B",
        danger: "#C97A7A",
        success: "#8DB580",
        warning: "#D4B36A",
        info: "#7EA6C4",
    },
    PaletteSpec {
        name: "Molokai Dark",
        dark: true,
        bg: "#1B1D1E",
        fg: "#F8F8F2",
        surface: "#232526",
        sidebar: "#161819",
        border: "#3B3E40",
        muted: "#2D3032",
        muted_fg: "#7E8E91",
        primary: "#F92672",
        primary_fg: "#FFFFFF",
        accent: "#343739",
        accent_fg: "#F8F8F2",
        list_active: "#F926722E",
        list_active_border: "#F92672",
        danger: "#F92672",
        success: "#A6E22E",
        warning: "#FD971F",
        info: "#66D9EF",
    },
    PaletteSpec {
        name: "Solarized Dark",
        dark: true,
        bg: "#002B36",
        fg: "#839496",
        surface: "#073642",
        sidebar: "#00212B",
        border: "#154A57",
        muted: "#0B3F4C",
        muted_fg: "#657B83",
        primary: "#268BD2",
        primary_fg: "#FDF6E3",
        accent: "#0E4856",
        accent_fg: "#93A1A1",
        list_active: "#268BD22E",
        list_active_border: "#268BD2",
        danger: "#DC322F",
        success: "#859900",
        warning: "#B58900",
        info: "#2AA198",
    },
    PaletteSpec {
        name: "Spaceduck",
        dark: true,
        bg: "#0F111B",
        fg: "#ECF0C1",
        surface: "#16172D",
        sidebar: "#0B0C14",
        border: "#30365F",
        muted: "#1B1C36",
        muted_fg: "#686F9A",
        primary: "#7A5CCC",
        primary_fg: "#FFFFFF",
        accent: "#26284A",
        accent_fg: "#ECF0C1",
        list_active: "#7A5CCC33",
        list_active_border: "#B3A1E6",
        danger: "#E33400",
        success: "#5CCC96",
        warning: "#F2CE00",
        info: "#00A3CC",
    },
    PaletteSpec {
        name: "Tokyo Moon",
        dark: true,
        bg: "#222436",
        fg: "#C8D3F5",
        surface: "#1E2030",
        sidebar: "#191B29",
        border: "#3B4261",
        muted: "#2F334D",
        muted_fg: "#828BB8",
        primary: "#82AAFF",
        primary_fg: "#191B29",
        accent: "#383E5C",
        accent_fg: "#C8D3F5",
        list_active: "#82AAFF2E",
        list_active_border: "#82AAFF",
        danger: "#FF757F",
        success: "#C3E88D",
        warning: "#FFC777",
        info: "#86E1FC",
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
        muted_fg: "#787C99",
        primary: "#7AA2F7",
        primary_fg: "#15161E",
        accent: "#2F3549",
        accent_fg: "#C0CAF5",
        list_active: "#7AA2F72E",
        list_active_border: "#7AA2F7",
        danger: "#F7768E",
        success: "#9ECE6A",
        warning: "#E0AF68",
        info: "#7DCFFF",
    },
    PaletteSpec {
        name: "Tokyo Storm",
        dark: true,
        bg: "#24283B",
        fg: "#C0CAF5",
        surface: "#1F2335",
        sidebar: "#1B1E2E",
        border: "#3B4261",
        muted: "#292E42",
        muted_fg: "#7AA2F7",
        primary: "#7AA2F7",
        primary_fg: "#1B1E2E",
        accent: "#333A52",
        accent_fg: "#C0CAF5",
        list_active: "#7AA2F72E",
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
        sidebar: "#101010",
        border: "#2E2E2E",
        muted: "#242424",
        muted_fg: "#8F8F8F",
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
    apply_appearance(
        theme_mode, light_theme_name, dark_theme_name, ui_font, &Default::default(), cx,
    );
}

pub fn apply_appearance(
    theme_mode: &str,
    light_theme_name: &str,
    dark_theme_name: &str,
    ui_font: &str,
    appearance: &storage::config::AppearanceOverrides,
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

    // Kit reloads its palette on every mode change, even when the mode is unchanged.
    Theme::update(cx, |theme| tokens::apply(theme, appearance, ui_font));
    cx.set_global(tokens::Density(appearance.density));
}

#[cfg(test)]
mod tests {
    use super::*;
    use storage::config::AppearanceOverrides;
    use gpui_kit::component::theme::ThemeSet;
    use std::collections::HashSet;

    #[test]
    fn radius_scale_tracks_base() {
        for base in [0., 6., 8., 12.] {
            let r = tokens::radius_scale(base);
            assert_eq!([r.xs, r.sm, r.control, r.lg, r.xl],
                [base * 0.5, base * 0.75, base, base * 1.5, base * 2.]);
        }
    }

    #[test]
    fn theme_switch_preserves_overrides() {
        let set: ThemeSet =
            serde_json::from_str(&build_builtin_theme_set_json()).unwrap();
        assert!(!set.themes.is_empty());
        let mut theme = Theme::default();
        for cfg in set.themes {
            theme.apply_config(&Rc::new(cfg));
            let preset = theme.colors;
            for accent in [None, Some("#FFFFFF"), Some("#000000"), Some("#8040FF")] {
                theme.colors = preset;
                tokens::apply(&mut theme, &AppearanceOverrides {
                    radius: Some(6), accent: accent.map(str::to_owned), ..Default::default()
                }, "Segoe UI");
                assert_eq!(theme.radius, gpui_kit::gpui::px(6.));
                assert_eq!(theme.radius_lg, gpui_kit::gpui::px(9.));
                assert_eq!(theme.font_family.as_ref(), "Segoe UI");
                assert_ne!(theme.primary, theme.primary_hover);
                assert_ne!(theme.primary_hover, theme.primary_active);
                assert_ne!(theme.link, theme.link_hover);
                assert_eq!(theme.danger, preset.danger);
                let series = [theme.chart_1, theme.chart_2, theme.chart_3, theme.chart_4, theme.chart_5];
                for (i, color) in series.iter().enumerate() {
                    assert!(!series[..i].contains(color));
                }
            }
        }
    }

    #[test]
    fn builtin_theme_set_json_parses_cleanly_and_covers_all_catalog_entries() {
        let json = build_builtin_theme_set_json();
        let parsed: ThemeSet =
            serde_json::from_str(&json).expect("built-in gpui-kit ThemeSet JSON must parse");
        let parsed_names: HashSet<String> =
            parsed.themes.iter().map(|t| t.name.to_string()).collect();

        assert_eq!(LIGHT_THEME_CATALOG[0].name, "Default Light");
        assert_eq!(DARK_THEME_CATALOG[0].name, "Default Dark");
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

        // Legacy/removed/empty/cross-mode names fall back to gpui-kit Default Light / Default Dark
        assert_eq!(resolve_light_theme_name(""), DEFAULT_LIGHT_THEME);
        assert_eq!(resolve_light_theme_name("Default"), DEFAULT_LIGHT_THEME);
        assert_eq!(resolve_light_theme_name("GitHub Light"), DEFAULT_LIGHT_THEME);
        assert_eq!(resolve_light_theme_name("Tokyo Night"), DEFAULT_LIGHT_THEME);
        assert_eq!(resolve_light_theme_name("catppuccin latte"), "Catppuccin Latte");

        assert_eq!(resolve_dark_theme_name(""), DEFAULT_DARK_THEME);
        assert_eq!(resolve_dark_theme_name("Default"), DEFAULT_DARK_THEME);
        assert_eq!(resolve_dark_theme_name("GitHub Dark"), DEFAULT_DARK_THEME);
        assert_eq!(resolve_dark_theme_name("Ayu Light"), DEFAULT_DARK_THEME);
        assert_eq!(resolve_dark_theme_name("tokyo night"), "Tokyo Night");
    }

    #[test]
    fn mode_and_system_mapping_selects_matching_group_theme() {
        assert_eq!(
            resolve_active_theme_for_mode("light", true, "Aurora Light", "Tokyo Night"),
            (ThemeMode::Light, "Aurora Light")
        );
        assert_eq!(
            resolve_active_theme_for_mode("dark", false, "Aurora Light", "Tokyo Night"),
            (ThemeMode::Dark, "Tokyo Night")
        );
        assert_eq!(
            resolve_active_theme_for_mode("system", false, "Aurora Light", "Tokyo Night"),
            (ThemeMode::Light, "Aurora Light")
        );
        assert_eq!(
            resolve_active_theme_for_mode("system", true, "Aurora Light", "Tokyo Night"),
            (ThemeMode::Dark, "Tokyo Night")
        );
    }
}
