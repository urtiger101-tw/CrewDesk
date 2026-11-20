//! Read-only floating cards for subagents, painted over their parent pane. Painting is the
//! only effect: moving/scrolling a card never sends input to its parent pane.
use super::canvas::{ButtonKind, Canvas, SMALL_SIZE, TINY_SIZE, UiAction};
use super::paint::{self, Face, TextSpec};
use super::theme::agent_color;
use crate::desktop_model::{ConnectionState, GuiState};
use crate::subagent::{ChildState, ChildView, STALE_MESSAGE_PREFIX};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const CARD_W: f32 = 360.0;
/// Identity row under the title; the paging controls share it.
const IDENT_H: f32 = 20.0;
const NAV_W: f32 = 20.0;
/// Longest source or child id shown in full on the identity row.
const IDENT_CHARS: usize = 14;
/// Group id for orphans whose parent pane is gone; pane ids never reach this value.
const LOST_GROUP: u64 = u64::MAX;
const CARD_H: f32 = 112.0;
const CARD_HEADER: f32 = 26.0;
const GAP: f32 = 6.0;
const INSET: f32 = 8.0;
/// Below the pane's own header, so the header's buttons stay reachable.
const TOP: f32 = 34.0;
const MIN_W: f32 = 180.0;
/// Header, identity row and one line of content.
const MIN_H: f32 = 66.0;
const PILL_W: f32 = 168.0;
const PILL_H: f32 = 22.0;
const LINE_H: f32 = 15.0;
const CLOSE_W: f32 = 22.0;
const BADGE_W: f32 = 24.0;
const SCROLL_W: f32 = 12.0;
/// Stale cards kept after daemon restarts; live children are bounded by the daemon.
const MAX_ORPHANS: usize = 32;
/// A card whose stop was reported (or whose parent ended) folds itself away after this long,
/// as if × had been pressed: long enough to read its last lines, short enough that finished
/// subagents do not pile up. Later activity from the child brings the card back.
pub const AUTO_HIDE_AFTER: Duration = Duration::from_secs(8);

/// Identity of one card within a hub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloatKey {
    pub pane_id: u64,
    pub source: String,
    pub child: String,
}

#[derive(Clone, Debug, PartialEq)]
struct FloatView {
    hub: String,
    epoch: String,
    child: ChildView,
    /// Its daemon restarted before a terminal event: the outcome can no longer be known.
    orphaned: bool,
    /// Lines scrolled back from the newest; zero follows new output.
    scroll: usize,
    /// Fold a stop report without declaring terminal completion; activity shows it again.
    hidden: bool,
    /// User placement in the pane area, retained across activity updates.
    position: Option<(f32, f32)>,
    /// When this card was first seen with its stop reported; drives the automatic fold.
    stopped_at: Option<Instant>,
}

impl FloatView {
    /// No terminal event can be expected, so only the operator can put this card away.
    fn dismissible(&self) -> bool {
        self.orphaned || self.child.stop_reported
    }

    fn matches(&self, child: &ChildView) -> bool {
        self.child.pane_id == child.pane_id
            && self.child.source == child.source
            && self.child.child == child.child
    }

    fn key(&self) -> FloatKey {
        FloatKey {
            pane_id: self.child.pane_id,
            source: self.child.source.clone(),
            child: self.child.child.clone(),
        }
    }
}

/// Cards per hub. Within one daemon epoch the snapshot is authoritative, so a child that
/// left it was explicitly closed. A different epoch proves nothing about old children.
#[derive(Debug, Default)]
pub struct Floats {
    views: Vec<FloatView>,
    seen: Option<(String, String, u64)>,
    /// First card shown, per hub and group, when a group has more children than fit.
    pages: BTreeMap<(String, u64), usize>,
    /// The group currently using the whole pane area.
    expanded: Option<(String, u64)>,
    /// Programs this window launched, which it can end from their cards.
    cancellable: Vec<FloatKey>,
    raised: Option<(String, FloatKey)>,
}

impl Floats {
    pub fn sync(&mut self, state: &GuiState) {
        let Some(snapshot) = state.subagents.as_deref() else {
            return;
        };
        let seen = (
            state.active_hub.clone(),
            snapshot.daemon_epoch.clone(),
            snapshot.revision,
        );
        if self.seen.as_ref() == Some(&seen) {
            return;
        }
        self.seen = Some(seen);
        let hub = &state.active_hub;
        let mut next: Vec<FloatView> = Vec::with_capacity(snapshot.children.len());
        let old = std::mem::take(&mut self.views);
        for view in &old {
            if view.hub != *hub {
                next.push(view.clone());
            } else if (view.orphaned || view.epoch != snapshot.daemon_epoch)
                && !snapshot.children.iter().any(|child| view.matches(child))
            {
                next.push(FloatView {
                    orphaned: true,
                    ..view.clone()
                });
            }
        }
        let orphans = next.iter().filter(|view| view.orphaned).count();
        let mut excess = orphans.saturating_sub(MAX_ORPHANS);
        next.retain(|view| {
            let drop = view.orphaned && excess > 0;
            excess -= usize::from(drop);
            !drop
        });
        for child in snapshot
            .children
            .iter()
            .filter(|child| !child.stop_reported && child.state == ChildState::Running)
        {
            if !old.iter().any(|view| {
                view.hub == *hub && !view.orphaned && view.child.pane_id == child.pane_id
            }) {
                continue;
            }
            if !old.iter().any(|view| {
                view.hub == *hub
                    && !view.orphaned
                    && view.matches(child)
                    && !view.child.stop_reported
                    && view.child.state == ChildState::Running
            }) {
                let start = snapshot
                    .children
                    .iter()
                    .filter(|candidate| {
                        candidate.pane_id == child.pane_id
                            && !candidate.stop_reported
                            && candidate.state == ChildState::Running
                    })
                    .position(|candidate| {
                        candidate.source == child.source && candidate.child == child.child
                    })
                    .expect("the running child is in the snapshot");
                self.pages.insert((hub.clone(), child.pane_id), start);
            }
        }
        next.extend(snapshot.children.iter().map(|child| {
            let prior = old
                .iter()
                .find(|view| view.hub == *hub && !view.orphaned && view.matches(child));
            FloatView {
                hub: hub.clone(),
                epoch: snapshot.daemon_epoch.clone(),
                child: child.clone(),
                orphaned: false,
                scroll: prior.map_or(0, |view| view.scroll),
                hidden: child.stop_reported && prior.is_some_and(|view| view.hidden),
                position: prior.and_then(|view| view.position),
                stopped_at: child.stop_reported.then(|| {
                    prior
                        .filter(|view| view.child.stop_reported)
                        .and_then(|view| view.stopped_at)
                        .unwrap_or_else(Instant::now)
                }),
            }
        }));
        self.views = next;
        let live = |group: u64| self.views.iter().any(|v| v.child.pane_id == group);
        self.pages
            .retain(|(_, group), _| *group == LOST_GROUP || live(*group));
        if self
            .expanded
            .as_ref()
            .is_some_and(|(_, group)| *group != LOST_GROUP && !live(*group))
        {
            self.expanded = None;
        }
    }

    /// Orphans are removed. An unconfirmed stop is only put away: the daemon still holds
    /// it, and any later change to it brings the card back. Live children cannot be closed
    /// here.
    pub fn dismiss(&mut self, hub: &str, key: &FloatKey) {
        let target = |view: &FloatView| view.hub == hub && view.key() == *key;
        self.views.retain(|view| !(view.orphaned && target(view)));
        for view in &mut self.views {
            if target(view) && view.child.stop_reported {
                view.hidden = true;
            }
        }
    }

    /// Fold away every stop-reported card shown for at least [`AUTO_HIDE_AFTER`] (the same
    /// fold as ×; activity brings it back). Orphans and live children are untouched. True
    /// if any card was folded.
    pub fn auto_hide(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for view in &mut self.views {
            let due = view
                .stopped_at
                .is_some_and(|at| now.saturating_duration_since(at) >= AUTO_HIDE_AFTER);
            if due && !view.hidden && !view.orphaned && view.child.stop_reported {
                view.hidden = true;
                changed = true;
            }
        }
        changed
    }

    /// A shown card is waiting to fold itself away, so the window must keep ticking.
    pub fn auto_hide_pending(&self) -> bool {
        self.views
            .iter()
            .any(|view| view.stopped_at.is_some() && !view.hidden && !view.orphaned)
    }

    pub fn set_cancellable(&mut self, keys: Vec<FloatKey>) {
        self.cancellable = keys;
    }

    pub fn move_card(&mut self, hub: &str, key: &FloatKey, position: (f32, f32)) -> bool {
        let Some(view) = self
            .views
            .iter_mut()
            .find(|v| v.hub == hub && v.key() == *key)
        else {
            return false;
        };
        view.position = Some(position);
        self.raised = Some((hub.to_owned(), key.clone()));
        true
    }

    pub fn scroll_to(&mut self, hub: &str, key: &FloatKey, offset: usize) -> bool {
        let Some(view) = self
            .views
            .iter_mut()
            .find(|v| v.hub == hub && v.key() == *key)
        else {
            return false;
        };
        let changed = view.scroll != offset;
        view.scroll = offset;
        changed
    }

    fn page(&self, hub: &str, group: u64) -> usize {
        self.pages
            .get(&(hub.to_owned(), group))
            .copied()
            .unwrap_or(0)
    }

    pub fn set_page(&mut self, hub: &str, group: u64, start: usize) {
        self.pages.insert((hub.to_owned(), group), start);
    }

    fn expanded_group(&self, hub: &str) -> Option<u64> {
        self.expanded
            .as_ref()
            .filter(|(owner, _)| owner == hub)
            .map(|(_, group)| *group)
    }

    /// Give a group the whole pane area, or return it to its pane.
    pub fn toggle_expanded(&mut self, hub: &str, group: u64) {
        self.expanded = (self.expanded_group(hub) != Some(group)).then(|| (hub.to_owned(), group));
    }

    /// Move a card's text by `delta` lines (positive shows older text). `rows` is how many
    /// lines the card shows. Returns whether anything moved.
    pub fn scroll_content(
        &mut self,
        hub: &str,
        key: &FloatKey,
        rows: usize,
        columns: usize,
        delta: i32,
    ) -> bool {
        let Some(view) = self
            .views
            .iter_mut()
            .find(|view| view.hub == hub && view.key() == *key)
        else {
            return false;
        };
        let max = content_lines(&view.child.content, columns)
            .len()
            .saturating_sub(rows);
        let next = view
            .scroll
            .min(max)
            .saturating_add_signed(delta as isize)
            .min(max);
        let moved = next != view.scroll;
        view.scroll = next;
        moved
    }
}

/// Wrap by display cells so paths, tool descriptions and CJK text remain readable.
fn content_lines(content: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(2);
    let mut result = Vec::new();
    for line in content.lines() {
        let mut row = String::new();
        let mut width = 0;
        for ch in line.chars() {
            let cells = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if width + cells > columns && !row.is_empty() {
                result.push(std::mem::take(&mut row));
                width = 0;
            }
            row.push(ch);
            width += cells;
        }
        result.push(row);
    }
    result
}

/// Keep the newest activity visible even while the operator reads older output.
fn card_title(child: &ChildView) -> &str {
    child
        .content
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_else(|| {
            if child.label == child.child {
                "Subagent"
            } else {
                &child.label
            }
        })
}

#[derive(Debug, Default, PartialEq)]
struct Stack {
    cards: Vec<[f32; 4]>,
    /// Too small for cards: one summary pill instead.
    pill: Option<[f32; 4]>,
    /// Children without a card of their own.
    hidden: usize,
}

/// Cards from the top right of `anchor`. Pure geometry.
fn stack([x, y, w, h]: [f32; 4], count: usize) -> Stack {
    if count == 0 {
        return Stack::default();
    }
    let width = CARD_W.min(w - 2.0 * INSET);
    let room = h - TOP - INSET;
    if width < MIN_W || room < MIN_H {
        return Stack {
            cards: Vec::new(),
            pill: Some([
                x + (w - PILL_W - INSET).max(0.0),
                y + TOP.min((h - PILL_H).max(0.0)),
                PILL_W.min(w),
                PILL_H,
            ]),
            hidden: count,
        };
    }
    let height = CARD_H.min(room);
    let slots = (((room + GAP) / (height + GAP)).floor() as usize).max(1);
    let shown = count.min(slots);
    let left = x + w - INSET - width;
    Stack {
        cards: (0..shown)
            .map(|i| [left, y + TOP + i as f32 * (height + GAP), width, height])
            .collect(),
        pill: None,
        hidden: count - shown,
    }
}

/// Which status a card shows. Connection loss outranks the last reported state, which may
/// be out of date.
fn status(view: &FloatView, connected: bool) -> (&'static str, &'static str, Tone) {
    if view.orphaned {
        return ("outcome unknown", "結果不明", Tone::Warning);
    }
    if !connected {
        return ("connection lost", "連線中斷", Tone::Warning);
    }
    if view.child.stop_reported
        && view
            .child
            .message
            .as_deref()
            .is_some_and(|m| m.starts_with(STALE_MESSAGE_PREFIX))
    {
        return ("stale", "閒置", Tone::Warning);
    }
    if view.child.stop_reported {
        return ("stop unconfirmed", "停止未確認", Tone::Warning);
    }
    match view.child.state {
        ChildState::Running => ("running", "執行中", Tone::Active),
        ChildState::Unknown => ("unknown", "狀態不明", Tone::Warning),
        ChildState::Error => ("error", "錯誤", Tone::Danger),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Active,
    Warning,
    Danger,
}

/// Paging controls for a group whose children do not all fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Nav {
    group: u64,
    start: usize,
    shown: usize,
    total: usize,
}

fn step(canvas: &mut Canvas<'_>, rect: [f32; 4], glyph: &str, action: Option<UiAction>) {
    match action {
        Some(action) => canvas.button(rect, glyph, ButtonKind::Icon, action),
        None => {
            let muted = canvas.theme.colors.muted_foreground.with_alpha(0.4);
            let spec = TextSpec {
                face: Face::Symbol,
                ..TextSpec::ui(TINY_SIZE)
            };
            canvas.label_centered(rect, glyph, spec, muted);
        }
    }
}

/// Draws ▲ ▼ and a position, right-aligned at `right`; returns the space left of them.
fn nav_controls(canvas: &mut Canvas<'_>, right: f32, y: f32, nav: Nav) -> f32 {
    let top = y + 1.0;
    let high = IDENT_H - 2.0;
    let last = right - NAV_W;
    let first = last - NAV_W - 2.0;
    let page = |start| UiAction::SubagentPage {
        group: nav.group,
        start,
    };
    step(
        canvas,
        [first, top, NAV_W, high],
        "▲",
        (nav.start > 0).then(|| page(nav.start - 1)),
    );
    step(
        canvas,
        [last, top, NAV_W, high],
        "▼",
        (nav.start + nav.shown < nav.total).then(|| page(nav.start + 1)),
    );
    let text = format!("{}/{}", nav.start + nav.shown, nav.total);
    let spec = TextSpec::ui(TINY_SIZE);
    let width = canvas.painter.measure(&text, spec).width + 6.0;
    let left = first - width - 2.0;
    let muted = canvas.theme.colors.muted_foreground;
    canvas.label([left, y, width, IDENT_H], &text, spec, muted);
    left
}

/// A long identifier keeps both ends, where two similar ids differ.
fn middle(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= IDENT_CHARS {
        return value.to_owned();
    }
    let tail = IDENT_CHARS / 2;
    let head = IDENT_CHARS - tail - 1;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}…{end}")
}

/// Everything that separates this child from a sibling with the same label and agent.
fn identity_line(child: &ChildView) -> String {
    format!(
        "p{} · {} · {}",
        child.pane_id,
        middle(&child.source),
        middle(&child.child)
    )
}

fn placed_rect(view: &FloatView, mut rect: [f32; 4], area: [f32; 4]) -> [f32; 4] {
    if let Some((x, y)) = view.position {
        rect[2] = rect[2].min(area[2]);
        rect[3] = rect[3].min(area[3]);
        rect[0] = x.clamp(area[0], area[0] + (area[2] - rect[2]).max(0.0));
        rect[1] = y.clamp(area[1], area[1] + (area[3] - rect[3]).max(0.0));
    }
    rect
}

fn card(
    canvas: &mut Canvas<'_>,
    rect: [f32; 4],
    view: &FloatView,
    connected: bool,
    nav: Option<Nav>,
    collapse: Option<u64>,
    cancellable: bool,
) {
    let c = canvas.theme.colors;
    let (en, zh, tone) = status(view, connected);
    let color = match tone {
        Tone::Active => c.primary,
        Tone::Warning => c.warning,
        Tone::Danger => c.danger,
    };
    let [x, y, w, h] = rect;
    let child = &view.child;
    let rows = ((h - CARD_HEADER - IDENT_H - 4.0) / LINE_H)
        .floor()
        .max(0.0) as usize;
    let body_rows = rows.saturating_sub(usize::from(child.message.is_some()));
    let body_spec = TextSpec::mono(TINY_SIZE + 1.0);
    let cell_width = canvas.painter.measure("M", body_spec).width.max(1.0);
    let columns = ((w - 24.0 - SCROLL_W) / cell_width).floor().max(2.0) as usize;
    canvas.panel(
        rect,
        c.surface_overlay,
        color.with_alpha(0.55),
        canvas.theme.radii.md,
    );
    // Covers the card so clicks and the wheel never reach the terminal under it.
    canvas.hit(
        rect,
        UiAction::SubagentCard {
            key: view.key(),
            rows: body_rows,
            columns,
        },
    );
    canvas.hit([x, y, w, CARD_HEADER], UiAction::SubagentDrag(view.key()));
    paint::push_clip(canvas.scene, rect);
    let word = canvas.t(en, zh).to_owned();
    let chip_w = canvas.chip_width(&word);
    let mut right = x + w - 6.0;
    if view.dismissible() {
        right -= CLOSE_W;
        canvas.button(
            [right, y + 2.0, CLOSE_W, CLOSE_W],
            "×",
            ButtonKind::Ghost,
            UiAction::DismissSubagent(view.key()),
        );
        right -= 4.0;
    }
    if cancellable {
        right -= CLOSE_W;
        canvas.button(
            [right, y + 2.0, CLOSE_W, CLOSE_W],
            "■",
            ButtonKind::Ghost,
            UiAction::CancelSubagent(view.key()),
        );
        right -= 4.0;
    }
    if let Some(group) = collapse {
        right -= CLOSE_W;
        canvas.button(
            [right, y + 2.0, CLOSE_W, CLOSE_W],
            "−",
            ButtonKind::Ghost,
            UiAction::SubagentExpand(group),
        );
        right -= 4.0;
    }
    right -= chip_w;
    canvas.chip([right, y + 5.0, chip_w, 16.0], color, &word);
    let badge = kind_badge(child.agent.as_deref());
    let badge_color = agent_color(canvas.theme, child.agent.as_deref());
    canvas.fill(
        [x + 8.0, y + 4.0, BADGE_W, 18.0],
        badge_color.with_alpha(0.14),
        canvas.theme.radii.sm,
    );
    canvas.label_centered(
        [x + 8.0, y + 4.0, BADGE_W, 18.0],
        badge,
        TextSpec::ui(TINY_SIZE).bold(),
        badge_color,
    );
    let title_x = x + 8.0 + BADGE_W + 6.0;
    canvas.label(
        [title_x, y, (right - title_x - 4.0).max(0.0), CARD_HEADER],
        card_title(child),
        TextSpec::ui(SMALL_SIZE).bold(),
        c.foreground,
    );
    let ident_y = y + CARD_HEADER;
    let ident_right = match nav {
        Some(nav) => nav_controls(canvas, x + w - 6.0, ident_y, nav),
        None => x + w - 6.0,
    };
    let name = if child.label == child.child {
        child
            .agent
            .as_deref()
            .unwrap_or_else(|| child.source.split(':').next().unwrap_or("Subagent"))
    } else {
        &child.label
    };
    canvas.label(
        [x + 8.0, ident_y, (ident_right - x - 12.0).max(0.0), IDENT_H],
        &format!("{name} · {}", identity_line(child)),
        TextSpec::mono(TINY_SIZE),
        c.muted_foreground,
    );
    let mut lines: Vec<(&str, _)> = Vec::with_capacity(rows);
    if let Some(message) = child.message.as_deref() {
        lines.push((message, color));
    }
    let all = content_lines(&child.content, columns);
    let end = all.len() - view.scroll.min(all.len().saturating_sub(body_rows));
    let start = end.saturating_sub(body_rows);
    let empty = canvas.t("Waiting for output…", "等待輸出…").to_owned();
    if all.is_empty() && lines.is_empty() {
        lines.push((empty.as_str(), c.muted_foreground));
    }
    lines.extend(
        all[start..end]
            .iter()
            .map(|line| (line.as_str(), c.muted_foreground)),
    );
    let body_y = ident_y + IDENT_H;
    for (row, (line, tone)) in lines.iter().take(rows).enumerate() {
        canvas.label(
            [
                x + 8.0,
                body_y + row as f32 * LINE_H,
                w - 24.0 - SCROLL_W,
                LINE_H,
            ],
            line,
            body_spec,
            *tone,
        );
    }
    if body_rows > 0 {
        let max = all.len().saturating_sub(body_rows);
        let offset = view.scroll.min(max);
        let track = [
            x + w - SCROLL_W - 4.0,
            body_y + (rows - body_rows) as f32 * LINE_H,
            SCROLL_W,
            body_rows as f32 * LINE_H,
        ];
        let bar =
            super::terminal::Scrollbar::new(track, body_rows as u16, max as u32, offset as u32);
        canvas.panel(
            track,
            c.muted_foreground.with_alpha(0.10),
            c.muted_foreground.with_alpha(0.0),
            4.0,
        );
        canvas.panel(
            bar.thumb,
            c.muted_foreground
                .with_alpha(if max > 0 { 0.6 } else { 0.2 }),
            c.muted_foreground.with_alpha(0.0),
            4.0,
        );
        canvas.hit(
            track,
            UiAction::SubagentScrollbar {
                key: view.key(),
                rows: body_rows,
                columns,
                max,
                offset,
            },
        );
    }
    paint::pop_clip(canvas.scene);
}

/// Short agent-kind tag for a card header; unknown or absent agents get a neutral mark.
pub(super) fn kind_badge(agent: Option<&str>) -> &'static str {
    match agent.map(str::to_ascii_lowercase).as_deref() {
        Some("claude") => "CL",
        Some("codex") => "CX",
        Some("agy" | "antigravity") => "AG",
        _ => "SA",
    }
}

fn pill(canvas: &mut Canvas<'_>, rect: [f32; 4], count: usize, running: usize, group: u64) {
    let c = canvas.theme.colors;
    canvas.hit(rect, UiAction::SubagentExpand(group));
    let mut text = if canvas.zh {
        format!("{count} 個子代理")
    } else {
        format!("{count} subagents")
    };
    if running > 0 {
        text.push_str(&if canvas.zh {
            format!(" · {running} 執行中")
        } else {
            format!(" · {running} running")
        });
    }
    canvas.chip(rect, c.primary, &text);
}

struct Group<'a> {
    id: u64,
    anchor: [f32; 4],
    views: Vec<&'a FloatView>,
    expanded: bool,
}

fn paint_group(
    canvas: &mut Canvas<'_>,
    floats: &Floats,
    hub: &str,
    group: &Group<'_>,
    on: bool,
    area: [f32; 4],
    raised_pass: bool,
) {
    // Children that need attention come first, so they are seen without paging.
    let mut ordered = group.views.clone();
    ordered.sort_by_key(|view| {
        view.orphaned || view.child.stop_reported || view.child.state != ChildState::Running
    });
    let layout = stack(group.anchor, ordered.len());
    if let Some(rect) = layout.pill.filter(|_| !raised_pass) {
        let running = group
            .views
            .iter()
            .filter(|view| !view.orphaned && !view.child.stop_reported)
            .filter(|view| view.child.state == ChildState::Running)
            .count();
        pill(canvas, rect, layout.hidden, running, group.id);
    }
    let start = floats.page(hub, group.id).min(layout.hidden);
    let nav = (layout.hidden > 0 && !layout.cards.is_empty()).then_some(Nav {
        group: group.id,
        start,
        shown: layout.cards.len(),
        total: ordered.len(),
    });
    for (index, (rect, view)) in layout.cards.iter().zip(&ordered[start..]).enumerate() {
        let raised = floats
            .raised
            .as_ref()
            .is_some_and(|(owner, key)| owner == hub && *key == view.key());
        if raised != raised_pass {
            continue;
        }
        let first = index == 0;
        card(
            canvas,
            placed_rect(view, *rect, area),
            view,
            on,
            nav.filter(|_| first),
            (first && group.expanded).then_some(group.id),
            floats.cancellable.contains(&view.key()),
        );
    }
}

/// Live cards sit over a visible parent. A card whose parent is not on this tab waits for
/// it; an orphan may have lost its parent for good, so it falls back to the pane area.
/// An expanded group uses the whole pane area and is painted last, on top.
pub fn paint(
    canvas: &mut Canvas<'_>,
    floats: &Floats,
    state: &GuiState,
    frames: &[(u64, [f32; 4])],
    area: [f32; 4],
) {
    let on = state.connection == ConnectionState::Connected;
    let hub = state.active_hub.as_str();
    let ours: Vec<&FloatView> = floats
        .views
        .iter()
        .filter(|view| view.hub == hub && !view.hidden)
        .collect();
    let expanded = floats.expanded_group(hub);
    let of_pane = |pane: u64| -> Vec<&FloatView> {
        ours.iter()
            .copied()
            .filter(|view| view.child.pane_id == pane)
            .collect()
    };
    let lost = || -> Vec<&FloatView> {
        ours.iter()
            .copied()
            .filter(|view| view.orphaned && !frames.iter().any(|(id, _)| *id == view.child.pane_id))
            .collect()
    };
    let mut groups: Vec<Group<'_>> = frames
        .iter()
        .map(|(pane, frame)| Group {
            id: *pane,
            anchor: *frame,
            views: of_pane(*pane),
            expanded: false,
        })
        .collect();
    groups.push(Group {
        id: LOST_GROUP,
        anchor: area,
        views: lost(),
        expanded: false,
    });
    // Sorting by the flag leaves the expanded group last, without disturbing the others.
    for group in &mut groups {
        if expanded == Some(group.id) {
            group.anchor = area;
            group.expanded = true;
        }
    }
    groups.sort_by_key(|group| group.expanded);
    for raised_pass in [false, true] {
        for group in &groups {
            paint_group(canvas, floats, hub, group, on, area, raised_pass);
        }
    }
}

#[cfg(test)]
#[path = "subagent_float_tests.rs"]
mod tests;
