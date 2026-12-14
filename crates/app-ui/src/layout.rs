//! Shared logical-pixel breakpoints, independent of monitor DPI.
use gpui_kit::gpui::Window;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breakpoint {
    Compact,
    Medium,
    Expanded,
}
impl Breakpoint {
    pub fn is_compact(self) -> bool {
        self == Self::Compact
    }

    pub fn from_width(width: f32) -> Self {
        if width < 840.0 {
            Self::Compact
        } else if width < 1200.0 {
            Self::Medium
        } else {
            Self::Expanded
        }
    }
    pub fn from_window(window: &Window) -> Self {
        Self::from_width(window.viewport_size().width.into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() {
        for (w, expected) in [
            (0.0, Breakpoint::Compact),
            (839.9, Breakpoint::Compact),
            (840.0, Breakpoint::Medium),
            (1199.9, Breakpoint::Medium),
            (1200.0, Breakpoint::Expanded),
        ] {
            assert_eq!(Breakpoint::from_width(w), expected);
        }
    }
}
