//! Text and shape painting onto an AcmeUI [`Scene`]. Shaping is cached per string and
//! style; glyph rasterization is cached by the AcmeUI glyph atlas.
use acme_core::{
    AtlasUpload, Color, DrawCommand, GlyphDraw, GlyphFormat, Point, QuadPrimitive, Rect, Scene,
    TextPrimitive,
};
use acme_text::{
    AtlasFormat, FontSystem, GlyphAtlas, TextConstraints, TextLayout, TextStyle, TextWrap,
};
use std::collections::HashMap;

/// Shaped strings kept across frames. Terminal rows repeat, so a few thousand is plenty.
const SHAPE_CACHE_LIMIT: usize = 4096;
const ATLAS_EDGE: u32 = 2048;

/// Font role; the concrete family names are chosen per platform in [`Fonts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Ui,
    Mono,
    Symbol,
    /// Windows caption glyphs (Segoe Fluent Icons or Segoe MDL2 Assets); see [`Fonts::icon`].
    Icon,
}

/// A text style request in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSpec {
    pub face: Face,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

impl TextSpec {
    pub const fn ui(size: f32) -> Self {
        Self {
            face: Face::Ui,
            size,
            bold: false,
            italic: false,
        }
    }
    pub const fn mono(size: f32) -> Self {
        Self {
            face: Face::Mono,
            size,
            bold: false,
            italic: false,
        }
    }
    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
}

/// Platform family names. CJK falls back through the system font list.
#[derive(Clone, Debug)]
pub struct Fonts {
    pub ui: String,
    pub mono: String,
    pub symbol: String,
    /// Caption-glyph family; `None` when no Windows icon font is installed, so callers draw
    /// fallback shapes instead.
    pub icon: Option<String>,
}

impl Fonts {
    pub fn platform(zh: bool) -> Self {
        let (ui, mono, symbol) = if cfg!(windows) {
            (
                if zh {
                    "Microsoft JhengHei UI"
                } else {
                    "Segoe UI"
                },
                "Consolas",
                "Segoe UI Symbol",
            )
        } else if cfg!(target_os = "macos") {
            ("Helvetica Neue", "Menlo", "Apple Symbols")
        } else {
            ("sans-serif", "monospace", "Symbola")
        };
        Self {
            ui: ui.into(),
            mono: mono.into(),
            symbol: symbol.into(),
            icon: detect_icon_font(),
        }
    }

    fn family(&self, face: Face) -> &str {
        match face {
            Face::Ui => &self.ui,
            Face::Mono => &self.mono,
            Face::Symbol => &self.symbol,
            Face::Icon => self.icon.as_deref().unwrap_or(&self.symbol),
        }
    }
}

/// Windows caption-glyph family by file presence: Segoe Fluent Icons (Win11) first, then
/// Segoe MDL2 Assets (Win10). Other platforms have none.
fn detect_icon_font() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let dir = std::env::var_os("WINDIR")
        .map_or_else(
            || std::path::PathBuf::from("C:/Windows"),
            std::path::PathBuf::from,
        )
        .join("Fonts");
    if dir.join("SegoeIcons.ttf").is_file() {
        Some("Segoe Fluent Icons".into())
    } else if dir.join("segmdl2.ttf").is_file() {
        Some("Segoe MDL2 Assets".into())
    } else {
        None
    }
}

/// Characters that `Consolas`, `Segoe UI`, and `cosmic-text`'s Windows `script_fallback`
/// table cannot resolve without an explicit CJK UI family (notably Bopomofo `ㄅㄆㄇㄈ` and
/// Zhuyin spacing tone marks `ˇˊˋ˙`, plus CJK ideographs and fullwidth forms).
fn needs_cjk_fallback(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0x02C7
                | 0x02CA
                | 0x02CB
                | 0x02D9
                | 0x3000..=0x30FF
                | 0x3100..=0x31BF
                | 0x3400..=0x9FFF
                | 0xF900..=0xFAFF
                | 0xFF00..=0xFFEF
        )
    })
}

/// Size of a shaped string.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub width: f32,
    pub height: f32,
    /// Distance from the layout top to the first baseline.
    pub baseline: f32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    face: Face,
    size: u32,
    bold: bool,
    italic: bool,
    scale: u32,
}

pub struct Painter {
    fonts: FontSystem,
    atlas: GlyphAtlas,
    families: Fonts,
    shapes: HashMap<ShapeKey, TextLayout>,
    /// Device scale of the frame being painted.
    pub scale: f32,
    /// Terminal (monospace) font size in logical points; the user zooms it.
    pub mono_size: f32,
}

impl Painter {
    pub fn new(families: Fonts) -> Self {
        Self {
            mono_size: super::canvas::MONO_SIZE,
            fonts: FontSystem::new(),
            atlas: GlyphAtlas::new(ATLAS_EDGE, ATLAS_EDGE),
            families,
            shapes: HashMap::new(),
            scale: 1.0,
        }
    }

    pub fn set_families(&mut self, families: Fonts) {
        self.families = families;
        self.shapes.clear();
    }

    /// True when `Face::Icon` glyphs can be drawn (a Windows icon font was found).
    pub fn has_icon_font(&self) -> bool {
        self.families.icon.is_some()
    }

    /// Start a frame at `scale`. Stale atlas pages may be recycled between frames.
    pub fn begin_frame(&mut self, scale: f32) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if (scale - self.scale).abs() > f32::EPSILON {
            self.shapes.clear();
        }
        self.scale = scale;
        if self.shapes.len() > SHAPE_CACHE_LIMIT {
            self.shapes.clear();
        }
        self.atlas.begin_frame();
    }

    /// The renderer lost its GPU atlas; re-upload every glyph on the next frame.
    pub fn reset_atlas(&mut self) {
        self.atlas.clear();
    }

    fn layout(&mut self, text: &str, spec: TextSpec) -> &TextLayout {
        let key = ShapeKey {
            text: text.to_owned(),
            face: spec.face,
            size: spec.size.to_bits(),
            bold: spec.bold,
            italic: spec.italic,
            scale: self.scale.to_bits(),
        };
        if !self.shapes.contains_key(&key) {
            let cjk = cfg!(windows) && needs_cjk_fallback(text);
            let family = if cjk && spec.face != Face::Symbol {
                "Microsoft JhengHei UI".to_owned()
            } else {
                self.families.family(spec.face).to_owned()
            };
            // On Windows, `Segoe UI Symbol` only ships a regular (400) upright face, and CJK
            // system fonts have no Italic face; `cosmic-text` rejects fallback faces whose
            // style/weight do not match `TextStyle`, which would drop glyphs to tofu.
            let bold = spec.bold && !(cfg!(windows) && spec.face == Face::Symbol);
            let italic =
                (text.is_ascii() || !cfg!(windows)) && spec.face != Face::Symbol && spec.italic;
            let style = TextStyle {
                font_size: spec.size,
                line_height: (spec.size * 1.3).ceil(),
                family,
                bold,
                italic,
            };
            let constraints = TextConstraints {
                max_width: None,
                wrap: TextWrap::None,
            };
            let mut layout = self.fonts.shape(text, &style, constraints, self.scale);
            if (style.bold || style.italic)
                && text.chars().any(|c| !c.is_whitespace())
                && layout.glyphs.is_empty()
            {
                let fallback_style = TextStyle {
                    bold: false,
                    italic: false,
                    ..style
                };
                layout = self
                    .fonts
                    .shape(text, &fallback_style, constraints, self.scale);
            }
            self.shapes.insert(key.clone(), layout);
        }
        &self.shapes[&key]
    }

    pub fn measure(&mut self, text: &str, spec: TextSpec) -> Metrics {
        let layout = self.layout(text, spec);
        Metrics {
            width: layout.width,
            height: layout.height,
            baseline: layout.baseline,
        }
    }

    /// Byte index where `text` must be cut so it fits `max_width`, or `None` if it fits.
    pub fn fit_index(&mut self, text: &str, spec: TextSpec, max_width: f32) -> Option<usize> {
        let layout = self.layout(text, spec);
        if layout.width <= max_width {
            return None;
        }
        let cut = layout
            .glyphs
            .iter()
            .find(|g| g.x + g.advance > max_width)
            .map_or(text.len(), |g| g.byte_range.start);
        Some(cut)
    }

    /// Draw `text` with its layout top-left at `(x, y)`. Returns the drawn width.
    pub fn text(
        &mut self,
        scene: &mut Scene,
        text: &str,
        spec: TextSpec,
        (x, y): (f32, f32),
        color: Color,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let layout = self.layout(text, spec).clone();
        let prepared = self.fonts.prepare(&layout, &mut self.atlas);
        let format = |f: AtlasFormat| match f {
            AtlasFormat::Alpha8 => GlyphFormat::Alpha8,
            AtlasFormat::Rgba8 => GlyphFormat::Rgba8,
        };
        let uploads = prepared
            .uploads
            .iter()
            .map(|u| AtlasUpload {
                page: u.page,
                origin: [u.x, u.y],
                size: [u.width, u.height],
                format: format(u.format),
                pixels: u.pixels.clone(),
            })
            .collect();
        // Glyph offsets and sizes are physical pixels (as both AcmeUI renderers expect);
        // only the origin is logical.
        let glyphs = prepared
            .glyphs
            .iter()
            .map(|g| GlyphDraw {
                x: g.x as f32,
                y: g.y as f32,
                width: g.width as f32,
                height: g.height as f32,
                atlas_x: g.atlas_x,
                atlas_y: g.atlas_y,
                atlas_page: g.atlas_page,
                format: format(g.format),
            })
            .collect();
        scene.push(DrawCommand::Text(TextPrimitive {
            origin: Point::new(x, y + layout.baseline),
            color,
            glyphs,
            uploads,
        }));
        layout.width
    }

    /// Draw `text` cut with an ellipsis so it fits `max_width`.
    pub fn text_elided(
        &mut self,
        scene: &mut Scene,
        text: &str,
        spec: TextSpec,
        origin: (f32, f32),
        max_width: f32,
        color: Color,
    ) -> f32 {
        match self.fit_index(text, spec, max_width) {
            None => self.text(scene, text, spec, origin, color),
            Some(_) => {
                let ellipsis = self.measure("…", spec).width;
                let cut = self
                    .fit_index(text, spec, (max_width - ellipsis).max(0.0))
                    .unwrap_or(text.len());
                let shown = format!("{}…", &text[..cut]);
                self.text(scene, &shown, spec, origin, color)
            }
        }
    }
}

pub fn rect([x, y, w, h]: [f32; 4]) -> Rect<acme_core::Logical> {
    Rect::new(x, y, w.max(0.0), h.max(0.0))
}

/// Filled, optionally rounded and bordered rectangle.
pub fn quad(scene: &mut Scene, r: [f32; 4], color: Color, radius: f32) {
    scene.push(DrawCommand::Quad(QuadPrimitive {
        rect: rect(r),
        color,
        radius,
        border_width: 0.0,
        border_color: color,
    }));
}

pub fn framed(scene: &mut Scene, r: [f32; 4], color: Color, radius: f32, border: (f32, Color)) {
    scene.push(DrawCommand::Quad(QuadPrimitive {
        rect: rect(r),
        color,
        radius,
        border_width: border.0,
        border_color: border.1,
    }));
}

pub fn push_clip(scene: &mut Scene, r: [f32; 4]) {
    scene.push(DrawCommand::PushClip(rect(r)));
}

pub fn pop_clip(scene: &mut Scene) {
    scene.push(DrawCommand::PopClip);
}

/// Paint an RGBA8 image fitted inside `r` with aspect ratio preserved.
pub fn image(scene: &mut Scene, r: [f32; 4], img: acme_core::Rgba8Image) {
    scene.push(DrawCommand::Image(acme_core::ImagePrimitive::contain(
        img,
        rect(r),
    )));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_and_draws_cached_text() {
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        let m = painter.measure("CrewDesk", TextSpec::ui(13.0));
        assert!(m.width > 20.0 && m.height > 10.0 && m.baseline > 0.0);
        let mut scene = Scene::new();
        let w = painter.text(
            &mut scene,
            "CrewDesk",
            TextSpec::ui(13.0),
            (4.0, 4.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        );
        assert_eq!(w, m.width);
        assert_eq!(scene.commands().len(), 1);
        assert!(scene.validate().is_ok());
        assert_eq!(
            painter.shapes.len(),
            1,
            "the second request reuses the shaped layout"
        );
    }

    #[test]
    fn elides_long_text_to_the_width() {
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        let spec = TextSpec::ui(13.0);
        let full = painter
            .measure("a long window title that does not fit", spec)
            .width;
        let mut scene = Scene::new();
        let drawn = painter.text_elided(
            &mut scene,
            "a long window title that does not fit",
            spec,
            (0.0, 0.0),
            full / 2.0,
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        );
        assert!(drawn <= full / 2.0 + 1.0, "{drawn} > {}", full / 2.0);
        assert!(painter.fit_index("ok", spec, 500.0).is_none());
    }

    #[test]
    fn mono_cells_have_one_advance() {
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        let one = painter.measure("M", TextSpec::mono(14.0)).width;
        let ten = painter.measure("MMMMMMMMMM", TextSpec::mono(14.0)).width;
        assert!((ten - one * 10.0).abs() < 1.0, "{one} * 10 != {ten}");
    }

    #[test]
    fn shapes_and_rasterizes_bopomofo_italic_cjk_and_bold_italic_symbols() {
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        for (sample, spec) in [
            ("ㄅㄆㄇㄈㄓㄨˋㄧㄣ", TextSpec::mono(14.0)),
            (
                "測試繁體中文",
                TextSpec {
                    face: Face::Mono,
                    size: 14.0,
                    bold: true,
                    italic: true,
                },
            ),
            (
                "⏺",
                TextSpec {
                    face: Face::Symbol,
                    size: 14.0,
                    bold: true,
                    italic: true,
                },
            ),
        ] {
            let mut scene = Scene::new();
            let width = painter.text(
                &mut scene,
                sample,
                spec,
                (0.0, 0.0),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            );
            assert!(width > 0.0, "expected positive width for {sample:?}");
            let Some(DrawCommand::Text(primitive)) = scene.commands().first() else {
                panic!("expected text command for {sample:?}");
            };
            assert!(
                !primitive.glyphs.is_empty(),
                "expected rasterized glyphs for {sample:?}"
            );
        }
    }
}
