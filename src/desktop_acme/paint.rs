//! Text and shape painting onto an AcmeUI [`Scene`]. Shaping is cached per string and
//! style; glyph rasterization is cached by the AcmeUI glyph atlas.
use acme_core::{
    AtlasUpload, Color, DrawCommand, GlyphDraw, GlyphFormat, Point, QuadPrimitive, Rect, Scene,
    TextPrimitive,
};
use acme_text::{
    AtlasFormat, FontSystem, GlyphAtlas, GlyphAtlasConfig, PreparedGlyph, TextConstraints,
    TextLayout, TextStyle, TextWrap,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Shaped strings in one generation of the shape cache (which keeps two). Terminal rows
/// repeat, so a few thousand is plenty.
const SHAPE_CACHE_LIMIT: usize = 4096;
const ATLAS_EDGE: u32 = 2048;
/// Atlas pages (2048² each). One page thrashes with many CJK glyphs, zoom levels or a
/// high DPI scale: it fills mid-frame, drops glyphs and is then evicted whole.
const ATLAS_PAGES: u32 = 4;
/// Frames in a row that may ask for a repaint after dropping glyphs.
const REPAINT_RETRIES: u32 = 3;
/// Font role; the concrete family names are chosen per platform in [`Fonts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Ui,
    Mono,
    Symbol,
    /// Windows caption glyphs (Segoe Fluent Icons or Segoe MDL2 Assets); see [`Fonts::icon`].
    Icon,
    /// A double-width terminal cell: a CJK-capable family chosen by script (see
    /// [`script_family`]); the mono family where no explicit CJK family is configured.
    Cjk,
    /// Emoji ([`EMOJI_FAMILY`]); colour emoji are not a goal, the family's own glyphs are.
    Emoji,
}

/// Emoji family per platform.
const EMOJI_FAMILY: &str = if cfg!(windows) {
    "Segoe UI Emoji"
} else if cfg!(target_os = "macos") {
    "Apple Color Emoji"
} else {
    "Noto Color Emoji"
};
/// Windows CJK families by script. JhengHei covers Han, Bopomofo, kana and fullwidth
/// forms; it has no Hangul and no supplementary-plane ideographs.
const CJK_FAMILY: &str = "Microsoft JhengHei UI";
const HANGUL_FAMILY: &str = "Malgun Gothic";
const EXT_B_FAMILY: &str = "MingLiU-ExtB";
const EXT_G_FAMILY: &str = "SimSun-ExtG";
/// Windows families with only a regular upright face; `cosmic-text` rejects a fallback face
/// whose weight does not match, which would drop glyphs to tofu.
const REGULAR_ONLY: [&str; 4] = [
    "Segoe UI Emoji",
    "Segoe UI Symbol",
    EXT_B_FAMILY,
    EXT_G_FAMILY,
];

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
            Face::Cjk if cfg!(windows) => CJK_FAMILY,
            Face::Cjk => &self.mono,
            Face::Emoji => EMOJI_FAMILY,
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
/// Zhuyin spacing tone marks `ˇˊˋ˙`, plus CJK punctuation, kana, ideographs and fullwidth
/// forms).
fn needs_cjk_fallback(c: char) -> bool {
    matches!(
        c as u32,
        0x02C7
            | 0x02CA
            | 0x02CB
            | 0x02D9
            | 0x2E80..=0x2FDF
            | 0x3000..=0x30FF
            | 0x3100..=0x31BF
            | 0x31F0..=0x31FF
            | 0x3400..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
    )
}

fn is_hangul(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF | 0xD7B0..=0xD7FF
    )
}

/// The explicit family the first script-specific character of `text` needs on Windows, if
/// any: emoji, Hangul, supplementary ideographs (extension B and later) or other CJK.
/// `Face::Symbol` keeps its own family for CJK and emoji (chrome icons stay monochrome);
/// `Face::Icon` is never re-routed. Elsewhere the system fallback list is used.
fn script_family(text: &str, face: Face) -> Option<&'static str> {
    if !cfg!(windows) || matches!(face, Face::Icon | Face::Emoji) {
        return None;
    }
    let symbol = face == Face::Symbol;
    text.chars().find_map(|c| match c as u32 {
        0x1F000..=0x1FAFF | 0xFE0F if !symbol => Some(EMOJI_FAMILY),
        _ if is_hangul(c) => Some(HANGUL_FAMILY),
        0x20000..=0x2FFFF => Some(EXT_B_FAMILY),
        0x30000..=0x3FFFF => Some(EXT_G_FAMILY),
        _ if needs_cjk_fallback(c) && !symbol => Some(CJK_FAMILY),
        _ => None,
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

/// Everything a shaped layout depends on except its text.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StyleKey {
    face: Face,
    size: u32,
    bold: bool,
    italic: bool,
    scale: u32,
}

/// Shaped layouts by style, then by text: a lookup borrows the text (no allocation on a
/// hit) and a hit hands out a shared layout instead of a deep copy of its glyphs.
///
/// Two generations bound it without ever emptying it at once: new and reused layouts live
/// in `recent`; once that holds [`SHAPE_CACHE_LIMIT`] strings the next frame starts a new
/// one and keeps the previous as `older`. A string drawn again moves back, so nothing on
/// screen is shaped twice; the rest goes away one generation later.
#[derive(Default)]
struct ShapeCache {
    recent: Generation,
    older: Generation,
}

#[derive(Default)]
struct Generation {
    by_style: HashMap<StyleKey, HashMap<String, Arc<TextLayout>>>,
    len: usize,
}

impl Generation {
    fn insert(&mut self, style: StyleKey, text: String, layout: Arc<TextLayout>) {
        if self
            .by_style
            .entry(style)
            .or_default()
            .insert(text, layout)
            .is_none()
        {
            self.len += 1;
        }
    }
}

impl ShapeCache {
    #[cfg(test)]
    fn len(&self) -> usize {
        self.recent.len + self.older.len
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    /// Start a new generation when the current one is full. Call between frames only.
    fn age(&mut self) {
        if self.recent.len >= SHAPE_CACHE_LIMIT {
            self.older = std::mem::take(&mut self.recent);
        }
    }

    fn get(&mut self, style: StyleKey, text: &str) -> Option<Arc<TextLayout>> {
        if let Some(layout) = self.recent.by_style.get(&style).and_then(|m| m.get(text)) {
            return Some(Arc::clone(layout));
        }
        let (text, layout) = self.older.by_style.get_mut(&style)?.remove_entry(text)?;
        self.older.len -= 1;
        self.recent.insert(style, text, Arc::clone(&layout));
        Some(layout)
    }

    fn insert(&mut self, style: StyleKey, text: &str, layout: Arc<TextLayout>) {
        self.recent.insert(style, text.to_owned(), layout);
    }
}

pub struct Painter {
    fonts: FontSystem,
    atlas: GlyphAtlas,
    families: Fonts,
    shapes: ShapeCache,
    /// The atlas refused glyphs this frame (it was full); see [`Painter::needs_repaint`].
    dropped_glyphs: bool,
    /// Consecutive earlier frames that dropped glyphs.
    dropped_streak: u32,
    /// `mono_size` the caches were last filled at; a zoom clears them.
    frame_mono_size: f32,
    /// Device scale of the frame being painted.
    pub scale: f32,
    /// Terminal (monospace) font size in logical points; the user zooms it.
    pub mono_size: f32,
}

impl Painter {
    pub fn new(families: Fonts) -> Self {
        Self::with_atlas(
            families,
            GlyphAtlasConfig {
                page_width: ATLAS_EDGE,
                page_height: ATLAS_EDGE,
                max_pages: ATLAS_PAGES,
            },
        )
    }

    fn with_atlas(families: Fonts, atlas: GlyphAtlasConfig) -> Self {
        Self {
            mono_size: super::canvas::MONO_SIZE,
            frame_mono_size: super::canvas::MONO_SIZE,
            fonts: FontSystem::new(),
            atlas: GlyphAtlas::with_config(atlas),
            families,
            shapes: ShapeCache::default(),
            dropped_glyphs: false,
            dropped_streak: 0,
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
        let zoomed = self.mono_size.to_bits() != self.frame_mono_size.to_bits();
        if (scale - self.scale).abs() > f32::EPSILON || zoomed {
            self.shapes.clear();
            // Glyphs rasterized at the old scale or terminal size are rarely used again;
            // free their space instead of letting them crowd the atlas into evictions.
            self.atlas.clear();
        }
        self.scale = scale;
        self.frame_mono_size = self.mono_size;
        self.shapes.age();
        self.dropped_streak = if self.dropped_glyphs {
            self.dropped_streak.saturating_add(1)
        } else {
            0
        };
        self.dropped_glyphs = false;
        self.atlas.begin_frame();
    }

    /// True when the frame just painted lost glyphs because the atlas was full. The atlas
    /// makes room at the next [`begin_frame`](Self::begin_frame), so the host should paint
    /// another frame right away instead of leaving holes until the next unrelated repaint.
    /// Only a few frames in a row ask, so a working set larger than the whole atlas cannot
    /// keep the window repainting forever.
    pub fn needs_repaint(&self) -> bool {
        self.dropped_glyphs && self.dropped_streak < REPAINT_RETRIES
    }

    /// Round a logical coordinate to the nearest physical pixel at the frame's scale.
    /// Both AcmeUI renderers sample glyph bitmaps with linear filtering and anti-alias
    /// quad edges by area coverage, so a fractional physical position blurs text and lets
    /// the background bleed through the shared edge of two adjacent quads (a visible seam).
    pub fn snap(&self, v: f32) -> f32 {
        snap(v, self.scale)
    }

    /// `[x, y, w, h]` with every edge rounded to a physical pixel. Two rects that share an
    /// edge in logical space still share it exactly after snapping, so cell backgrounds
    /// tile without gaps or overlaps.
    pub fn snap_rect(&self, r: [f32; 4]) -> [f32; 4] {
        snap_rect(r, self.scale)
    }

    /// The renderer lost its GPU atlas; re-upload every glyph on the next frame.
    pub fn reset_atlas(&mut self) {
        self.atlas.clear();
    }

    fn layout(&mut self, text: &str, spec: TextSpec) -> Arc<TextLayout> {
        let key = StyleKey {
            face: spec.face,
            size: spec.size.to_bits(),
            bold: spec.bold,
            italic: spec.italic,
            scale: self.scale.to_bits(),
        };
        if let Some(layout) = self.shapes.get(key, text) {
            return layout;
        }
        let family = script_family(text, spec.face)
            .unwrap_or_else(|| self.families.family(spec.face))
            .to_owned();
        // On Windows, `Segoe UI Symbol`, `Segoe UI Emoji` and the CJK extension fonts only
        // ship a regular (400) upright face, and CJK system fonts have no Italic face;
        // `cosmic-text` rejects fallback faces whose style/weight do not match
        // `TextStyle`, which would drop glyphs to tofu.
        let regular_only = cfg!(windows) && REGULAR_ONLY.contains(&family.as_str());
        let bold = spec.bold && !regular_only && !(cfg!(windows) && spec.face == Face::Symbol);
        let italic = (text.is_ascii() || !cfg!(windows))
            && !matches!(spec.face, Face::Symbol | Face::Emoji)
            && !regular_only
            && spec.italic;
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
        let layout = Arc::new(layout);
        self.shapes.insert(key, text, Arc::clone(&layout));
        layout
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
        let layout = self.layout(text, spec);
        self.push_layout(scene, &layout, (x, y + layout.baseline), color, None);
        layout.width
    }

    /// Draw `text` with its first baseline at `(x, baseline)`. Text in one terminal row
    /// shares one baseline whatever font each run fell back to (CJK, symbols), so mixed
    /// runs line up instead of each being centred by its own font's line height.
    /// Returns the drawn width.
    pub fn text_on_baseline(
        &mut self,
        scene: &mut Scene,
        text: &str,
        spec: TextSpec,
        (x, baseline): (f32, f32),
        color: Color,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let layout = self.layout(text, spec);
        self.push_layout(scene, &layout, (x, baseline), color, None);
        layout.width
    }

    /// Paint terminal ink at a shared baseline, bounded by the run's column edges.
    /// Standalone cells use the advance of the entire shaped cluster for centering.
    pub(super) fn text_in_cells(
        &mut self,
        scene: &mut Scene,
        text: &str,
        spec: TextSpec,
        (left, right, baseline): (f32, f32, f32),
        centered: bool,
        color: Color,
    ) {
        // Offsets in the rasterized run are physical pixels relative to its snapped origin.
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (first, end) = (px(left), px(right));
        let span = (end - first) as f32 / scale;
        let mut layout = self.layout(text, spec);
        if centered
            && matches!(spec.face, Face::Symbol | Face::Emoji)
            && span > 0.0
            && layout.width - span >= 1.0 / scale
        {
            // A variation selector can make a font draw a full emoji in a single terminal
            // column. Fit that glyph before clipping so both halves of its shape survive.
            let size = (spec.size * span / layout.width).max(1.0);
            layout = self.layout(text, TextSpec { size, ..spec });
        }
        let x = if centered {
            left + ((right - left - layout.width) / 2.0).max(0.0)
        } else {
            left
        };
        let origin = px(x);
        let bounds = (first - origin, end - origin);
        self.push_layout(scene, &layout, (x, baseline), color, Some(bounds));
    }

    /// Rasterize `layout` and push it with its baseline origin snapped to a physical pixel
    /// (glyph offsets are already whole physical pixels).
    ///
    /// A glyph's pixels travel once, in the scene that first draws it. Every frame the host
    /// builds reaches the renderer's atlas: AcmeUI asks for one only while the window has
    /// an area, applies its uploads before anything that can skip presenting it, calls
    /// [`reset_atlas`](Self::reset_atlas) (through the host) after losing a device, and ends
    /// the app if rendering fails. Sending them again would force the CPU renderer to
    /// repaint the whole window.
    fn push_layout(
        &mut self,
        scene: &mut Scene,
        layout: &TextLayout,
        (x, baseline): (f32, f32),
        color: Color,
        column_bounds: Option<(i32, i32)>,
    ) {
        let prepared = self.fonts.prepare(layout, &mut self.atlas);
        if self.fonts.diagnostics().atlas_full_glyphs > 0 {
            self.dropped_glyphs = true;
        }
        let format = |f: AtlasFormat| match f {
            AtlasFormat::Alpha8 => GlyphFormat::Alpha8,
            AtlasFormat::Rgba8 => GlyphFormat::Rgba8,
        };
        let uploads = prepared
            .uploads
            .into_iter()
            .map(|u| AtlasUpload {
                page: u.page,
                origin: [u.x, u.y],
                size: [u.width, u.height],
                format: format(u.format),
                pixels: u.pixels,
            })
            .collect::<Vec<_>>();
        // Glyph offsets and sizes are physical pixels (as both AcmeUI renderers expect);
        // only the origin is logical.
        let mut glyphs = Vec::with_capacity(prepared.glyphs.len());
        glyphs.extend(
            prepared
                .glyphs
                .into_iter()
                .filter_map(|g| match column_bounds {
                    Some((left, right)) => clip_glyph_to_columns(g, left, right),
                    None => Some(g),
                })
                .map(|g| GlyphDraw {
                    x: g.x as f32,
                    y: g.y as f32,
                    width: g.width as f32,
                    height: g.height as f32,
                    atlas_x: g.atlas_x,
                    atlas_y: g.atlas_y,
                    atlas_page: g.atlas_page,
                    format: format(g.format),
                }),
        );
        scene.push(DrawCommand::Text(TextPrimitive {
            origin: Point::new(self.snap(x), self.snap(baseline)),
            color,
            glyphs,
            uploads,
        }));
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

/// Add quads that paint nothing until the commands since `start` are a whole number of
/// `step`s (at least one). The CPU renderer compares frames command by command: while the
/// count holds, only the commands that differ are repainted; when it changes, everything
/// from the first difference to the last is.
pub fn pad(scene: &mut Scene, start: usize, step: usize) {
    let used = scene.commands().len() - start;
    for _ in used..used.max(1).next_multiple_of(step) {
        quad(scene, [0.0; 4], Color::rgba(0.0, 0.0, 0.0, 0.0), 0.0);
    }
}

/// Clip the rendered rectangle and sample the matching texels in the existing atlas.
fn clip_glyph_to_columns(mut glyph: PreparedGlyph, left: i32, right: i32) -> Option<PreparedGlyph> {
    let first = glyph.x.max(left);
    let end = (glyph.x + glyph.width as i32).min(right);
    if first >= end {
        return None;
    }
    glyph.atlas_x += (first - glyph.x) as u32;
    glyph.x = first;
    glyph.width = (end - first) as u32;
    Some(glyph)
}

/// `v` rounded to the nearest physical pixel at `scale` (non-positive scales act as 1).
pub fn snap(v: f32, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (v * scale).round() / scale
}

/// `[x, y, w, h]` with its left, top, right and bottom edges snapped independently.
pub fn snap_rect([x, y, w, h]: [f32; 4], scale: f32) -> [f32; 4] {
    let (left, top) = (snap(x, scale), snap(y, scale));
    let (right, bottom) = (snap(x + w, scale), snap(y + h, scale));
    [left, top, (right - left).max(0.0), (bottom - top).max(0.0)]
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
#[path = "paint_tests.rs"]
mod tests;
