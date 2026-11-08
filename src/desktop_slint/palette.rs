//! Shared xterm palette plus the Slint colour conversion.
pub use crate::desktop_view::palette::*;
use slint::Color;

pub fn color((r, g, b): (u8, u8, u8)) -> Color {
    Color::from_rgb_u8(r, g, b)
}
