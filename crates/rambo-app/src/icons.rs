//! Embedded Lucide icons (ISC licence, lucide.dev), rendered as GPUI
//! SVG elements tinted via `text_color`. Bytes are compiled into the
//! binary, so the AppImage needs no icon assets on disk.

use gpui::prelude::*;
use gpui::{Svg, px, rgb, svg};

pub(crate) const ICON_CHAT: &[u8] = include_bytes!("../assets/icons/message-circle.svg");
pub(crate) const ICON_FOLDER: &[u8] = include_bytes!("../assets/icons/folder.svg");
pub(crate) const ICON_TERMINAL: &[u8] = include_bytes!("../assets/icons/terminal.svg");
pub(crate) const ICON_DIFF: &[u8] = include_bytes!("../assets/icons/file-diff.svg");
pub(crate) const ICON_ACTIVITY: &[u8] = include_bytes!("../assets/icons/activity.svg");
pub(crate) const ICON_WRENCH: &[u8] = include_bytes!("../assets/icons/wrench.svg");
pub(crate) const ICON_SETTINGS: &[u8] = include_bytes!("../assets/icons/settings.svg");
pub(crate) const ICON_CHECK: &[u8] = include_bytes!("../assets/icons/check.svg");
pub(crate) const ICON_X: &[u8] = include_bytes!("../assets/icons/x.svg");
pub(crate) const ICON_CHEVRON_RIGHT: &[u8] = include_bytes!("../assets/icons/chevron-right.svg");
pub(crate) const ICON_CHEVRON_DOWN: &[u8] = include_bytes!("../assets/icons/chevron-down.svg");
pub(crate) const ICON_LOADER: &[u8] = include_bytes!("../assets/icons/loader-circle.svg");
pub(crate) const ICON_BRAIN: &[u8] = include_bytes!("../assets/icons/brain.svg");

/// A tinted Lucide SVG at `size` px (square).
pub(crate) fn icon(data: &'static [u8], color: u32, size: f32) -> Svg {
    svg()
        .data(data)
        .text_color(rgb(color))
        .w(px(size))
        .h(px(size))
}
