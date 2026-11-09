//! Window caption buttons (`custom_caption` only: minimize, maximize or restore, close) and the
//! window frame border. Drawn after the titlebar; the hovered button's tooltip comes from `chrome`.
use super::canvas::{Canvas, UiAction};
use super::chrome::{TITLEBAR_H, titlebar_tooltip};
use super::model::ChromeModel;
use super::paint::{self, Face, TextSpec};
use super::theme::{rgb, to_color};
use acme_core::Color;

pub(super) const CAPTION_W: f32 = 46.0;
const CAPTION_H: f32 = 32.0;
const CAPTION_GLYPH_SIZE: f32 = 10.0;
pub(super) const CLOSE_HOVER: (u8, u8, u8) = (0xC4, 0x2B, 0x1C);
pub(super) const CLOSE_PRESSED: (u8, u8, u8) = (0xB0, 0x26, 0x19);

/// Window caption buttons (`custom_caption` only): minimize, maximize or restore, close, flush
/// with the right edge. Registered after the bar, so they win over `TitleDrag`. Their text
/// dims when the window is unfocused. The tooltip for a hovered button is drawn last.
pub fn caption_buttons(canvas: &mut Canvas<'_>, window_w: f32, model: &ChromeModel) {
    if !model.custom_caption {
        return;
    }
    let c = canvas.theme.colors;
    let from = canvas.hits.len();
    let specs = [
        (UiAction::WindowMinimize, CaptionGlyph::Minimize),
        (
            UiAction::WindowToggleMaximize,
            if model.maximized {
                CaptionGlyph::Restore
            } else {
                CaptionGlyph::Maximize
            },
        ),
        (UiAction::WindowClose, CaptionGlyph::Close),
    ];
    let count = specs.len();
    for (i, (action, glyph)) in specs.into_iter().enumerate() {
        let x = window_w - CAPTION_W * (count - i) as f32;
        let rect = [x, 0.0, CAPTION_W, CAPTION_H];
        let hover = canvas.hovered(rect);
        let pressed = hover && canvas.pointer.pressed;
        let is_close = glyph == CaptionGlyph::Close;
        let fill = if is_close && hover {
            Some(rgb(if pressed { CLOSE_PRESSED } else { CLOSE_HOVER }))
        } else if pressed {
            Some(to_color(c.ghost_pressed))
        } else if hover {
            Some(to_color(c.ghost_hover))
        } else {
            None
        };
        if let Some(color) = fill {
            paint::quad(canvas.scene, rect, color, 0.0);
        }
        let ink = if is_close && hover {
            rgb((255, 255, 255))
        } else if model.window_focused {
            to_color(c.foreground)
        } else {
            to_color(c.muted_foreground)
        };
        draw_caption_glyph(canvas, rect, glyph, ink);
        canvas.hit(rect, action);
    }
    titlebar_tooltip(canvas, [0.0, 0.0, window_w, TITLEBAR_H], from, model);
}

/// The four caption glyphs; `Restore` replaces `Maximize` while the window is maximized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptionGlyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Segoe Fluent / MDL2 code point for a caption glyph.
pub(super) fn caption_char(glyph: CaptionGlyph) -> char {
    match glyph {
        CaptionGlyph::Minimize => '\u{E921}',
        CaptionGlyph::Maximize => '\u{E922}',
        CaptionGlyph::Restore => '\u{E923}',
        CaptionGlyph::Close => '\u{E8BB}',
    }
}

/// Icon-font glyph when a Windows icon font exists, else drawn shapes (no slash glyph exists
/// in the UI face, so the close button falls back to the `×` character).
fn draw_caption_glyph(canvas: &mut Canvas<'_>, rect: [f32; 4], glyph: CaptionGlyph, ink: Color) {
    if canvas.painter.has_icon_font() {
        let spec = TextSpec {
            face: Face::Icon,
            ..TextSpec::ui(CAPTION_GLYPH_SIZE)
        };
        let text = caption_char(glyph).to_string();
        paint_centered(canvas, rect, &text, spec, ink);
        return;
    }
    if glyph == CaptionGlyph::Close {
        paint_centered(canvas, rect, "×", TextSpec::ui(18.0), ink);
        return;
    }
    let cx = rect[0] + rect[2] / 2.0;
    let cy = rect[1] + rect[3] / 2.0;
    let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
    if glyph == CaptionGlyph::Minimize {
        paint::quad(canvas.scene, [cx - 5.0, cy, 10.0, 1.0], ink, 0.0);
    } else if glyph == CaptionGlyph::Maximize {
        paint::framed(
            canvas.scene,
            [cx - 5.0, cy - 5.0, 10.0, 10.0],
            clear,
            0.0,
            (1.0, ink),
        );
    } else {
        // Restore: back frame shows only its top and right edges; the front frame sits over it.
        paint::quad(canvas.scene, [cx - 3.0, cy - 5.0, 8.0, 1.0], ink, 0.0);
        paint::quad(canvas.scene, [cx + 4.0, cy - 5.0, 1.0, 8.0], ink, 0.0);
        paint::framed(
            canvas.scene,
            [cx - 5.0, cy - 3.0, 8.0, 8.0],
            clear,
            0.0,
            (1.0, ink),
        );
    }
}

/// Text centred in `rect` with an explicit colour (the palette helpers take theme tokens).
fn paint_centered(canvas: &mut Canvas<'_>, rect: [f32; 4], text: &str, spec: TextSpec, ink: Color) {
    let m = canvas.painter.measure(text, spec);
    let x = rect[0] + (rect[2] - m.width) / 2.0;
    let y = rect[1] + (rect[3] - m.height) / 2.0;
    canvas.painter.text(canvas.scene, text, spec, (x, y), ink);
}

/// 1px window outline when not maximized, drawn last so it covers the DWM shadow's top
/// edge. Registers no hit.
pub fn window_frame(canvas: &mut Canvas<'_>, rect: [f32; 4], maximized: bool) {
    if maximized {
        return;
    }
    let border = to_color(canvas.theme.colors.border);
    let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
    paint::framed(canvas.scene, rect, clear, 0.0, (1.0, border));
}
