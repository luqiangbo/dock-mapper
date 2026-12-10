//! Shared native `gpui-component` wrappers and reusable UI widgets.

pub mod detail_sheets;
pub mod glossary_sheet;
pub mod shortcut_select;

use gpui_kit::component::select::{SearchableVec, SelectItem, SelectState};
use gpui_kit::component::IndexPath;
use gpui_kit::*;

/// Generic option item for `gpui_kit::component::select::Select`.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectOption<T = String> {
    pub label: SharedString,
    pub value: T,
    pub search_hint: Option<SharedString>,
}

impl<T: Clone + PartialEq> SelectOption<T> {
    pub fn new(label: impl Into<SharedString>, value: T) -> Self {
        Self {
            label: label.into(),
            value,
            search_hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.search_hint = Some(hint.into());
        self
    }
}

impl<T: Clone + PartialEq> SelectItem for SelectOption<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }

    fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        if self.label.to_lowercase().contains(&q) {
            return true;
        }
        self.search_hint
            .as_ref()
            .is_some_and(|h| h.to_lowercase().contains(&q))
    }
}

/// Create a `SelectState` pre-selected to `current` (if found in `options`).
pub fn make_select_state<T: Clone + PartialEq + 'static>(
    options: Vec<SelectOption<T>>,
    current: &T,
    searchable: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SelectState<SearchableVec<SelectOption<T>>>> {
    let selected = options
        .iter()
        .position(|opt| opt.value == *current)
        .map(|row| IndexPath::default().row(row));
    cx.new(|cx| SelectState::new(SearchableVec::new(options), selected, window, cx).searchable(searchable))
}

/// Convert `Hsla` to `#RRGGBB` hex string.
pub fn hsla_to_hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(rgba.r), ch(rgba.g), ch(rgba.b))
}

/// Parse `#RRGGBB` hex string to `Hsla`.
pub fn hex_to_hsla(hex: &str) -> Option<Hsla> {
    let raw = hex.trim().trim_start_matches('#');
    if raw.len() != 6 {
        return None;
    }
    let val = u32::from_str_radix(raw, 16).ok()?;
    Some(rgb(val).into())
}
