//! Text and shape painting onto an AcmeUI [`Scene`]. Shaping is cached per string and
//! style; glyph rasterization is cached by the AcmeUI glyph atlas.
use acme_core::{
    AtlasUpload, Color, DrawCommand, GlyphDraw, GlyphFormat, Point, QuadPrimitive, Rect, Scene,
    TextPrimitive,
};
use acme_text::{
    AtlasFormat, FontSystem, GlyphAtlas, GlyphAtlasConfig, TextConstraints, TextLayout, TextStyle,
    TextWrap,
};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Shaped strings kept across frames. Terminal rows repeat, so a few thousand is plenty.
const SHAPE_CACHE_LIMIT: usize = 4096;
const ATLAS_EDGE: u32 = 2048;
/// Atlas pages (2048² each). One page thrashes with many CJK glyphs, zoom levels or a
/// high DPI scale: it fills mid-frame, drops glyphs and is then evicted whole.
const ATLAS_PAGES: u32 = 4;
/// Frames in a row that may ask for a repaint after dropping glyphs.
const REPAINT_RETRIES: u32 = 3;
/// Frames a glyph upload is sent again after it first appears.
///
/// The renderer drops a frame without rendering when the swapchain is outdated or lost
/// (typically right after a resize, DPI change or font zoom, exactly when many glyphs are
/// rasterized at once). The atlas has already recorded those glyphs as resident, so later
/// frames never upload them again and their slots show stale pixels: garbled text that
/// persists. Repeating each upload for a few frames heals any skipped frame. While the
/// atlas generation and eviction count are unchanged, a slot holds only one glyph, so the
/// repeat writes identical pixels.
const UPLOAD_REPEAT_FRAMES: usize = 4;
/// Upper bound on repeated upload bytes kept (oldest frames are dropped first).
const UPLOAD_REPEAT_BYTES: usize = 32 << 20;
/// Minimum time a glyph upload keeps being repeated, whatever the frame count.
const UPLOAD_REPEAT_MIN_AGE: Duration = Duration::from_secs(2);

/// Glyph uploads first sent in one frame, repeated for the next few frames.
struct RecentUploads {
    born: Instant,
    /// Frames this entry has been re-sent in.
    repeats: usize,
    uploads: Vec<AtlasUpload>,
}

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
#[derive(Default)]
struct ShapeCache {
    by_style: HashMap<StyleKey, HashMap<String, Arc<TextLayout>>>,
    len: usize,
}

impl ShapeCache {
    fn len(&self) -> usize {
        self.len
    }

    fn clear(&mut self) {
        self.by_style.clear();
        self.len = 0;
    }

    fn get(&self, style: StyleKey, text: &str) -> Option<Arc<TextLayout>> {
        self.by_style.get(&style)?.get(text).cloned()
    }

    fn insert(&mut self, style: StyleKey, text: &str, layout: Arc<TextLayout>) {
        if self
            .by_style
            .entry(style)
            .or_default()
            .insert(text.to_owned(), layout)
            .is_none()
        {
            self.len += 1;
        }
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
    /// Glyph uploads of the frame being painted.
    frame_uploads: Vec<AtlasUpload>,
    /// Uploads of the last few frames, re-sent in case a frame was never rendered.
    recent_uploads: VecDeque<RecentUploads>,
    /// See [`UPLOAD_REPEAT_MIN_AGE`]; tests shorten it.
    repeat_min_age: Duration,
    /// Atlas (generation, page evictions) the recent uploads belong to.
    upload_epoch: (u64, u64),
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
            frame_uploads: Vec::new(),
            recent_uploads: VecDeque::new(),
            repeat_min_age: UPLOAD_REPEAT_MIN_AGE,
            upload_epoch: (0, 0),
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
            self.clear_atlas();
        }
        self.scale = scale;
        self.frame_mono_size = self.mono_size;
        if self.shapes.len() > SHAPE_CACHE_LIMIT {
            self.shapes.clear();
        }
        self.dropped_streak = if self.dropped_glyphs {
            self.dropped_streak.saturating_add(1)
        } else {
            0
        };
        self.dropped_glyphs = false;
        self.atlas.begin_frame();
        self.settle_atlas_epoch();
        self.frame_uploads.clear();
    }

    /// True when the frame just painted lost glyphs because the atlas was full. The atlas
    /// makes room at the next [`begin_frame`](Self::begin_frame), so the host should paint
    /// another frame right away instead of leaving holes until the next unrelated repaint.
    /// Only a few frames in a row ask, so a working set larger than the whole atlas cannot
    /// keep the window repainting forever.
    pub fn needs_repaint(&self) -> bool {
        self.dropped_glyphs && self.dropped_streak < REPAINT_RETRIES
    }

    /// Drop every atlas entry and the uploads waiting to be repeated for them.
    fn clear_atlas(&mut self) {
        self.atlas.clear();
        self.recent_uploads.clear();
        self.upload_epoch = self.atlas_epoch();
    }

    fn atlas_epoch(&self) -> (u64, u64) {
        (self.atlas.generation(), self.atlas.page_evictions())
    }

    /// React to the atlas recycling slots (a page eviction) since the last check. The
    /// repeated uploads cannot simply be dropped: one that never reached the renderer
    /// (a skipped frame) belongs to a glyph the atlas still lists as resident, maybe on a
    /// page that was not evicted, and that slot would show stale pixels (garbled or black
    /// cells) until the glyph is evicted. Nor can they be re-sent, since slots on the
    /// evicted page now belong to other glyphs. While a recent upload may still be unseen
    /// (fewer than [`UPLOAD_REPEAT_FRAMES`] repeats), every glyph is uploaded afresh.
    fn settle_atlas_epoch(&mut self) {
        if self.atlas_epoch() == self.upload_epoch {
            return;
        }
        let unseen = self
            .recent_uploads
            .iter()
            .any(|entry| entry.repeats < UPLOAD_REPEAT_FRAMES);
        if unseen {
            self.atlas.clear();
        }
        self.recent_uploads.clear();
        self.upload_epoch = self.atlas_epoch();
    }

    /// End the frame: append the uploads of the previous few frames to `scene` (in an
    /// empty text primitive), so a frame the renderer skipped cannot leave atlas slots
    /// without their pixels. Call once on the finished scene of every frame.
    pub fn finish_frame(&mut self, scene: &mut Scene) {
        if self.atlas_epoch() != self.upload_epoch {
            // A page was evicted while painting: slots may have been reassigned, so old
            // pixels must not be written again (see `settle_atlas_epoch`).
            let before = self.atlas_epoch();
            self.settle_atlas_epoch();
            if self.atlas_epoch() != before {
                // The atlas was cleared: this frame's uploads name slots that will be
                // reassigned, so they must not be repeated either.
                self.frame_uploads.clear();
            }
        }
        let repeat: Vec<AtlasUpload> = self
            .recent_uploads
            .iter()
            .flat_map(|entry| entry.uploads.iter().cloned())
            .collect();
        if !repeat.is_empty() {
            scene.push(DrawCommand::Text(TextPrimitive {
                origin: Point::new(0.0, 0.0),
                color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                glyphs: Vec::new(),
                uploads: repeat,
            }));
        }
        for entry in &mut self.recent_uploads {
            entry.repeats += 1;
        }
        let current = std::mem::take(&mut self.frame_uploads);
        if !current.is_empty() {
            self.recent_uploads.push_back(RecentUploads {
                born: Instant::now(),
                repeats: 0,
                uploads: current,
            });
        }
        // Frames are counted per paint, not per presented frame (the platform does not
        // say which frames the renderer skipped), so an entry also lives for a minimum
        // time: a burst of skipped frames (occluded window, screen lock) cannot age it out.
        let min_age = self.repeat_min_age;
        self.recent_uploads
            .retain(|entry| entry.repeats < UPLOAD_REPEAT_FRAMES || entry.born.elapsed() < min_age);
        let mut bytes: usize = self
            .recent_uploads
            .iter()
            .flat_map(|entry| entry.uploads.iter())
            .map(|u| u.pixels.len())
            .sum();
        while bytes > UPLOAD_REPEAT_BYTES && self.recent_uploads.len() > 1 {
            if let Some(old) = self.recent_uploads.pop_front() {
                bytes -= old.uploads.iter().map(|u| u.pixels.len()).sum::<usize>();
            }
        }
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
        self.clear_atlas();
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
        self.push_layout(scene, &layout, (x, y + layout.baseline), color);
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
        self.push_layout(scene, &layout, (x, baseline), color);
        layout.width
    }

    /// Rasterize `layout` and push it with its baseline origin snapped to a physical pixel
    /// (glyph offsets are already whole physical pixels).
    fn push_layout(
        &mut self,
        scene: &mut Scene,
        layout: &TextLayout,
        (x, baseline): (f32, f32),
        color: Color,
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
        self.frame_uploads.extend(uploads.iter().cloned());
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
    fn snapped_rects_tile_without_seams_at_fractional_scales() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            let cell = 7.69_f32;
            for col in 0..200_u16 {
                let a = snap_rect([f32::from(col) * cell, 0.0, cell, 17.3], scale);
                let b = snap_rect([f32::from(col + 1) * cell, 0.0, cell, 17.3], scale);
                assert!((a[0] + a[2] - b[0]).abs() < 1e-4, "gap at {col} x{scale}");
                for edge in [a[0], a[0] + a[2]] {
                    let px = edge * scale;
                    assert!((px - px.round()).abs() < 1e-3, "{px} not on a pixel");
                }
            }
        }
    }

    fn uploads_in(scene: &Scene) -> usize {
        scene
            .commands()
            .iter()
            .map(|c| match c {
                DrawCommand::Text(t) => t.uploads.len(),
                _ => 0,
            })
            .sum()
    }

    #[test]
    fn glyph_uploads_are_repeated_for_frames_the_renderer_may_have_skipped() {
        let mut painter = Painter::new(Fonts::platform(false));
        painter.repeat_min_age = Duration::ZERO;
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        painter.begin_frame(1.0);
        let mut first = Scene::new();
        painter.text(
            &mut first,
            "garble",
            TextSpec::mono(14.0),
            (0.0, 0.0),
            white,
        );
        let fresh = uploads_in(&first);
        assert!(fresh > 0, "first draw rasterizes glyphs");
        painter.finish_frame(&mut first);
        assert_eq!(uploads_in(&first), fresh, "nothing to repeat yet");

        // The same text again: the atlas has it, so only the repeat carries pixels.
        painter.begin_frame(1.0);
        let mut second = Scene::new();
        painter.text(
            &mut second,
            "garble",
            TextSpec::mono(14.0),
            (0.0, 0.0),
            white,
        );
        assert_eq!(uploads_in(&second), 0);
        painter.finish_frame(&mut second);
        assert_eq!(
            uploads_in(&second),
            fresh,
            "skipped-frame uploads are re-sent"
        );
        assert!(second.validate().is_ok());

        for _ in 0..UPLOAD_REPEAT_FRAMES {
            painter.begin_frame(1.0);
            let mut quiet = Scene::new();
            painter.finish_frame(&mut quiet);
        }
        painter.begin_frame(1.0);
        let mut later = Scene::new();
        painter.finish_frame(&mut later);
        assert_eq!(uploads_in(&later), 0, "repeats stop after a few frames");

        painter.begin_frame(1.0);
        let mut again = Scene::new();
        painter.text(&mut again, "zz", TextSpec::mono(14.0), (0.0, 0.0), white);
        painter.reset_atlas();
        painter.begin_frame(1.0);
        let mut after_reset = Scene::new();
        painter.finish_frame(&mut after_reset);
        assert_eq!(
            uploads_in(&after_reset),
            0,
            "a cleared atlas drops stale repeats"
        );
    }

    #[test]
    fn glyph_uploads_outlive_a_burst_of_frames_within_the_minimum_age() {
        let mut painter = Painter::new(Fonts::platform(false));
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        painter.begin_frame(1.0);
        let mut first = Scene::new();
        painter.text(&mut first, "zz", TextSpec::mono(14.0), (0.0, 0.0), white);
        let fresh = uploads_in(&first);
        painter.finish_frame(&mut first);
        for _ in 0..(UPLOAD_REPEAT_FRAMES * 5) {
            painter.begin_frame(1.0);
            let mut skipped = Scene::new();
            painter.finish_frame(&mut skipped);
            assert_eq!(uploads_in(&skipped), fresh, "still repeated within the age");
        }
    }

    /// Painter with one tiny atlas page, so a frame of large glyphs overflows it.
    fn tiny_atlas_painter() -> Painter {
        Painter::with_atlas(
            Fonts::platform(false),
            GlyphAtlasConfig {
                page_width: 64,
                page_height: 64,
                max_pages: 1,
            },
        )
    }

    const MANY: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

    #[test]
    fn a_frame_that_drops_glyphs_asks_for_another_and_the_next_one_recovers() {
        let mut painter = tiny_atlas_painter();
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        painter.begin_frame(1.0);
        assert!(!painter.needs_repaint());
        let mut scene = Scene::new();
        painter.text(&mut scene, MANY, TextSpec::mono(40.0), (0.0, 0.0), white);
        painter.finish_frame(&mut scene);
        assert!(painter.needs_repaint(), "a full atlas dropped glyphs");

        // The next frame makes room before painting; a frame that fits drops nothing.
        painter.begin_frame(1.0);
        assert!(!painter.needs_repaint());
        let mut next = Scene::new();
        painter.text(&mut next, "AB", TextSpec::mono(14.0), (0.0, 0.0), white);
        painter.finish_frame(&mut next);
        assert!(!painter.needs_repaint());
        assert!(uploads_in(&next) > 0);

        // A frame that never fits asks only a few times in a row.
        let asked = (0..10)
            .filter(|_| {
                painter.begin_frame(1.0);
                let mut scene = Scene::new();
                painter.text(&mut scene, MANY, TextSpec::mono(40.0), (0.0, 0.0), white);
                painter.finish_frame(&mut scene);
                painter.needs_repaint()
            })
            .count();
        assert_eq!(asked, REPAINT_RETRIES as usize);
    }

    #[test]
    fn an_eviction_while_uploads_may_be_unseen_uploads_every_glyph_afresh() {
        let mut painter = tiny_atlas_painter();
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        painter.begin_frame(1.0);
        let mut scene = Scene::new();
        painter.text(&mut scene, MANY, TextSpec::mono(40.0), (0.0, 0.0), white);
        painter.finish_frame(&mut scene);
        assert!(
            !painter.recent_uploads.is_empty(),
            "uploads wait to be repeated"
        );
        let before = painter.atlas_epoch();

        // The overflow evicts a page at the next frame boundary. Repeats for glyphs on
        // that page would now overwrite other glyphs; dropping them could leave a glyph
        // that never reached the renderer resident with a stale slot. Start over instead.
        painter.begin_frame(1.0);
        assert_ne!(painter.atlas_epoch(), before);
        assert!(painter.atlas.is_empty(), "every glyph is uploaded afresh");
        assert!(painter.recent_uploads.is_empty());
        let mut next = Scene::new();
        painter.finish_frame(&mut next);
        assert_eq!(uploads_in(&next), 0, "no stale repeats");
    }

    #[test]
    fn a_terminal_zoom_clears_the_shape_and_glyph_caches() {
        let mut painter = Painter::new(Fonts::platform(false));
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        painter.begin_frame(1.0);
        let mut scene = Scene::new();
        painter.text(&mut scene, "zoom", TextSpec::mono(16.0), (0.0, 0.0), white);
        painter.finish_frame(&mut scene);
        painter.begin_frame(1.0);
        assert_eq!(painter.shapes.len(), 1, "same size keeps the caches");
        assert!(!painter.atlas.is_empty());
        painter.mono_size += 1.0;
        painter.begin_frame(1.0);
        assert_eq!(painter.shapes.len(), 0);
        assert!(painter.atlas.is_empty());
        assert!(painter.recent_uploads.is_empty());
    }

    #[test]
    fn script_fallback_families() {
        if !cfg!(windows) {
            assert_eq!(script_family("한글", Face::Mono), None);
            return;
        }
        for (text, face, want) in [
            ("한글", Face::Mono, Some(HANGUL_FAMILY)),
            ("ㅎ", Face::Cjk, Some(HANGUL_FAMILY)),
            ("\u{20000}", Face::Mono, Some(EXT_B_FAMILY)),
            ("\u{30000}", Face::Mono, Some(EXT_G_FAMILY)),
            ("你好", Face::Mono, Some(CJK_FAMILY)),
            ("かな", Face::Ui, Some(CJK_FAMILY)),
            ("，", Face::Mono, Some(CJK_FAMILY)),
            ("Ａ", Face::Mono, Some(CJK_FAMILY)),
            ("你", Face::Symbol, None),
            ("😀", Face::Mono, Some(EMOJI_FAMILY)),
            ("😀", Face::Symbol, None),
            ("😀", Face::Emoji, None),
            ("abc", Face::Mono, None),
            ("x", Face::Icon, None),
        ] {
            assert_eq!(script_family(text, face), want, "{text:?} {face:?}");
        }
        let fonts = Fonts::platform(false);
        assert_eq!(fonts.family(Face::Emoji), EMOJI_FAMILY);
        assert_eq!(fonts.family(Face::Cjk), CJK_FAMILY);
    }

    #[test]
    fn shapes_and_rasterizes_hangul_supplementary_ideographs_and_emoji() {
        if !cfg!(windows) {
            return;
        }
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        for (sample, face, bold) in [
            ("한글", Face::Cjk, true),
            ("\u{20000}", Face::Cjk, true),
            ("😀", Face::Emoji, true),
            ("✅", Face::Emoji, false),
            ("🤖", Face::Mono, false),
        ] {
            let spec = TextSpec {
                face,
                size: 16.0,
                bold,
                italic: false,
            };
            let mut scene = Scene::new();
            let width = painter.text(
                &mut scene,
                sample,
                spec,
                (0.0, 0.0),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            );
            assert!(width > 0.0, "{sample:?}");
            let Some(DrawCommand::Text(primitive)) = scene.commands().first() else {
                panic!("expected text command for {sample:?}");
            };
            assert!(!primitive.glyphs.is_empty(), "{sample:?} rasterized");
            assert_eq!(painter.fonts.diagnostics().missing_glyphs, 0, "{sample:?}");
        }
    }

    #[test]
    fn text_origin_lands_on_a_physical_pixel() {
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.25);
        let mut scene = Scene::new();
        painter.text_on_baseline(
            &mut scene,
            "ab",
            TextSpec::mono(14.0),
            (3.3, 11.1),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        );
        let Some(DrawCommand::Text(text)) = scene.commands().first() else {
            panic!("expected a text command");
        };
        for v in [text.origin.x.get(), text.origin.y.get()] {
            let px = v * 1.25;
            assert!((px - px.round()).abs() < 1e-3, "{px} not on a pixel");
        }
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
