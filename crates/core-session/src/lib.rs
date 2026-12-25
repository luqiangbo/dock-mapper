//! FigCraft 文档与历史的唯一所有者；UI 仅消费快照并派发命令。
pub mod capture_doc;
pub mod protocol;
pub mod session;
pub mod spotlight_watermark;
pub use figcraft_doc::color::{Color as DocumentColor, ColorProfile};
pub use protocol::*;
pub use session::{CoreSession, ensure_system_fonts_scanned, studio_frame_presets};
pub use spotlight_watermark::{SpotlightHole, SpotlightMeta, SpotlightShape};
