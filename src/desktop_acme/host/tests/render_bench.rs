//! Desktop frame benchmark and partial-repaint check.
//!
//! Drives the real host frame path (`Application::frame`) and AcmeUI's CPU renderer
//! offscreen with four panes, then makes the full-frame copy the window presenter makes.
//! The window blit itself is not included: it needs a window.
//!
//! ```text
//! cargo test --release --locked -p crew --lib render_bench -- --ignored --nocapture
//! ```
use super::*;
use crate::desktop_protocol::{
    GridAttrs, GridCell, GridColor, GridFrame, GridRow, PaneGrid, PaneRect,
};
use acme_core::DrawCommand;
use acme_platform::FrameContext;
use acme_render_cpu::CpuRenderer;
use std::hint::black_box;

/// Frames measured per case, after the warm-up frames.
const FRAMES: usize = 120;
/// Frames run first so that glyphs, shapes and buffers are warm.
const WARM_UP: usize = 8;

const DIM: GridColor = GridColor::Indexed(8);
const RED: GridColor = GridColor::Indexed(1);
const GREEN: GridColor = GridColor::Indexed(2);
const YELLOW: GridColor = GridColor::Indexed(3);
const CYAN: GridColor = GridColor::Indexed(6);
const PLAIN: GridColor = GridColor::Default;

fn cell(text: String, width: u8, fg: GridColor, bg: GridColor, bold: bool) -> GridCell {
    GridCell {
        text,
        width,
        fg,
        bg,
        attrs: GridAttrs {
            bold,
            ..GridAttrs::default()
        },
    }
}

/// A full terminal row of `cols` cells holding `spans` (text, colour, background, bold).
fn cells(spans: &[(&str, GridColor, GridColor, bool)], cols: u16) -> Vec<GridCell> {
    let cols = usize::from(cols);
    let mut out = Vec::with_capacity(cols);
    'spans: for &(text, fg, bg, bold) in spans {
        for ch in text.chars() {
            let width = unicode_width::UnicodeWidthChar::width(ch)
                .unwrap_or(1)
                .max(1);
            if out.len() + width > cols {
                break 'spans;
            }
            out.push(cell(ch.to_string(), width as u8, fg, bg, bold));
            if width == 2 {
                out.push(cell(String::new(), 0, PLAIN, PLAIN, false));
            }
        }
    }
    out.resize_with(cols, || cell(String::new(), 1, PLAIN, PLAIN, false));
    out
}

/// Line `k` of a synthetic agent transcript: tool calls, results, Chinese prose, box
/// drawing, diff rows with backgrounds, log lines and blanks.
fn line(k: usize, cols: u16) -> Vec<GridCell> {
    let inner = usize::from(cols.saturating_sub(2));
    let number = format!("{}", k % 997);
    let clock = format!("2026-12-23T10:{:02}:{:02}Z  ", k / 60 % 60, k % 60);
    let rule = "─".repeat(inner);
    let diff_bg = GridColor::Rgb(60, 24, 28);
    match k % 9 {
        0 => cells(
            &[
                ("⏺ ", CYAN, PLAIN, false),
                ("Bash", PLAIN, PLAIN, true),
                ("(cargo test -p crew --lib case_", PLAIN, PLAIN, false),
                (&number, CYAN, PLAIN, false),
                (")", PLAIN, PLAIN, false),
            ],
            cols,
        ),
        1 => cells(
            &[
                ("  ⎿  ", DIM, PLAIN, false),
                ("test result: ", PLAIN, PLAIN, false),
                ("ok", GREEN, PLAIN, true),
                (". ", PLAIN, PLAIN, false),
                (&number, PLAIN, PLAIN, false),
                (" passed; 0 failed", PLAIN, PLAIN, false),
            ],
            cols,
        ),
        2 => cells(
            &[
                (
                    "正在分析重繪路徑，比較前後兩個畫面的命令（第 ",
                    PLAIN,
                    PLAIN,
                    false,
                ),
                (&number, YELLOW, PLAIN, false),
                (" 步）", PLAIN, PLAIN, false),
            ],
            cols,
        ),
        3 => cells(
            &[
                ("╭", DIM, PLAIN, false),
                (&rule, DIM, PLAIN, false),
                ("╮", DIM, PLAIN, false),
            ],
            cols,
        ),
        4 => cells(
            &[
                ("│ ", DIM, PLAIN, false),
                (
                    "> summarise the damage tracking changes ",
                    PLAIN,
                    PLAIN,
                    false,
                ),
                (&number, PLAIN, PLAIN, false),
            ],
            cols,
        ),
        5 => cells(
            &[
                ("╰", DIM, PLAIN, false),
                (&rule, DIM, PLAIN, false),
                ("╯", DIM, PLAIN, false),
            ],
            cols,
        ),
        6 => cells(
            &[
                ("- ", RED, diff_bg, false),
                (
                    "let frame = repaint_everything(&scene, width, height);",
                    PLAIN,
                    diff_bg,
                    false,
                ),
            ],
            cols,
        ),
        7 => cells(
            &[
                (&clock, DIM, PLAIN, false),
                ("INFO ", GREEN, PLAIN, false),
                ("hub: published frame ", PLAIN, PLAIN, false),
                (&number, PLAIN, PLAIN, false),
                (" (4 panes, 665 KB/s)", DIM, PLAIN, false),
            ],
            cols,
        ),
        _ => cells(&[], cols),
    }
}

#[derive(Clone, Copy)]
struct Size {
    width: u32,
    height: u32,
    cols: u16,
    rows: u16,
}

/// Where each pane's transcript starts.
type Starts = [usize; 4];
const STARTS: Starts = [1000, 2003, 3005, 4007];

fn pane(id: u64, size: Size, start: usize) -> PaneGrid {
    let mut grid = super::super::super::snapshot::sample_frame().panes[0].clone();
    grid.pane_id = id;
    grid.cols = size.cols;
    grid.rows = size.rows;
    grid.cursor.row = size.rows - 1;
    grid.cursor.col = 2;
    grid.row_data = (0..size.rows)
        .map(|row| GridRow {
            row,
            wrapped: false,
            cells: line(start + usize::from(row), size.cols),
        })
        .collect();
    grid
}

/// The 2x2 layout of the four panes.
fn frame_of(size: Size, starts: Starts) -> GridFrame {
    let mut frame = super::super::super::snapshot::sample_frame();
    let meta = frame.pane_metadata[0].clone();
    frame.viewport.cols = size.cols * 2;
    frame.viewport.rows = size.rows * 2;
    frame.layouts = (0..4_u16)
        .map(|i| PaneRect {
            pane_id: u64::from(i) + 1,
            tab_id: 1,
            row: (i / 2) * size.rows,
            col: (i % 2) * size.cols,
            rows: size.rows,
            cols: size.cols,
        })
        .collect();
    frame.pane_metadata = [
        ("builder", "codex", PaneState::Working),
        ("reviewer", "claude", PaneState::Working),
        ("tester", "agy", PaneState::Idle),
        ("docs", "sigma", PaneState::Done),
    ]
    .iter()
    .zip(1..)
    .map(|((title, agent, state), pane_id)| {
        let mut meta = meta.clone();
        meta.pane_id = pane_id;
        meta.title = (*title).into();
        meta.agent = Some((*agent).into());
        meta.state = *state;
        meta
    })
    .collect();
    frame.panes = (0..4)
        .map(|i| pane(i as u64 + 1, size, starts[i]))
        .collect();
    frame
}

/// Replace one row of one pane (0-based indices).
fn set_row(frame: &mut GridFrame, pane: usize, row: usize, spans: &[(&str, GridColor)]) {
    let cols = frame.panes[pane].cols;
    let spans: Vec<_> = spans
        .iter()
        .map(|&(text, fg)| (text, fg, PLAIN, false))
        .collect();
    frame.panes[pane].row_data[row].cells = cells(&spans, cols);
}

struct Bench {
    host: Host,
    size: Size,
}

impl Bench {
    fn new(width: u32, height: u32) -> Self {
        let (mut host, _) = super::host();
        host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
        host.app.state.agents = [
            (1, "Review changes", PaneState::Working),
            (2, "修正重繪效能", PaneState::Working),
            (3, "Run the verification plan", PaneState::Idle),
            (4, "Write release notes", PaneState::Done),
        ]
        .iter()
        .map(|&(pane_id, title, state)| AgentRow {
            pane_id,
            tab_id: 1,
            title: title.into(),
            state,
        })
        .collect();
        host.app.state.recent = (0..6)
            .map(|i| crate::desktop_model::RecentRow {
                id: format!("{i:064}"),
                title: format!("修復左側工作階段 {i}"),
                agent: "Codex".into(),
                project: "CrewDesk".into(),
                activity: String::new(),
                activity_at: None,
                activity_source: crate::desktop_sessions::ActivitySource::Unknown,
                message_count: None,
                resume_unavailable: None,
                stale: false,
                generic_title: false,
            })
            .collect();
        let mut size = Size {
            width,
            height,
            cols: 40,
            rows: 10,
        };
        host.app.state.frame = Some(Arc::new(frame_of(size, STARTS)));
        // One frame measures the cell and the pane area; the grid then fills the panes.
        // Its glyphs never reach a renderer, so `renderer` starts the atlas over.
        black_box(host.paint(width as f32, height as f32));
        let cell = host.app.cell.expect("measured cell");
        let area = host.app.area.expect("laid out pane area");
        let (cols, rows) = view::viewport(&frame_of(size, STARTS), area, cell, host.app.snap);
        size.cols = cols / 2;
        size.rows = rows / 2;
        let mut bench = Self { host, size };
        bench.show(frame_of(size, STARTS));
        bench
    }

    fn show(&mut self, frame: GridFrame) {
        self.host.app.state.frame = Some(Arc::new(frame));
    }

    fn scene(&mut self) -> Scene {
        self.host.frame(FrameContext {
            window: WindowId(1),
            logical_width: self.size.width as f32,
            logical_height: self.size.height as f32,
            scale_factor: 1.0,
        })
    }

    /// A new renderer has an empty glyph atlas, so the painter must send everything again.
    fn renderer(&mut self) -> CpuRenderer {
        self.host.painter.reset_atlas();
        CpuRenderer::new(self.size.width, self.size.height, 1.0).expect("renderer")
    }
}

/// Changes the host's state for frame `i` of a case. Runs outside the timed section.
type Step = fn(&mut Bench, usize);

fn one_line(bench: &mut Bench, i: usize) {
    let mut frame = frame_of(bench.size, STARTS);
    // A progress line whose colouring changes, as streaming output does.
    if i.is_multiple_of(2) {
        set_row(
            &mut frame,
            0,
            1,
            &[("test collab::lease ... ", PLAIN), ("ok", GREEN)],
        );
    } else {
        set_row(
            &mut frame,
            0,
            1,
            &[
                ("test collab::lock ... ", PLAIN),
                ("FAILED", RED),
                (" (0.21s)", DIM),
            ],
        );
    }
    bench.show(frame);
}

fn two_panes(bench: &mut Bench, i: usize) {
    one_line(bench, i);
    let mut frame = (**bench.host.app.state.frame.as_ref().expect("frame")).clone();
    let row = usize::from(bench.size.rows) - 3;
    if i.is_multiple_of(2) {
        set_row(&mut frame, 3, row, &[("✻ Brewing… ", CYAN), ("(12s)", DIM)]);
    } else {
        set_row(&mut frame, 3, row, &[("✻ Brewing… (13s)", CYAN)]);
    }
    bench.show(frame);
}

fn caret_blink(bench: &mut Bench, i: usize) {
    if i.is_multiple_of(2) {
        bench.host.app.wake_caret();
    } else {
        bench.host.app.caret_tick();
    }
}

/// The working glyph turns and every agent's elapsed time grows by a second.
fn status_tick(bench: &mut Bench, i: usize) {
    theme::PINNED_PHASE.with(|phase| phase.set(Some(i)));
    let age = Duration::from_secs(10 + (i % 40) as u64);
    let now = Instant::now();
    for (_, since) in bench.host.agent_observations.1.values_mut() {
        *since = now.checked_sub(age).unwrap_or(now);
    }
}

fn scrolling(bench: &mut Bench, i: usize) {
    let mut starts = STARTS;
    starts[0] += i + 1;
    bench.show(frame_of(bench.size, starts));
}

fn full_window(bench: &mut Bench, i: usize) {
    let shift = if i.is_multiple_of(2) { 3 } else { 0 };
    bench.show(frame_of(bench.size, STARTS.map(|start| start + shift)));
}

const CASES: [(&str, Step); 6] = [
    ("one changed line", one_line),
    ("caret blink", caret_blink),
    ("1 s status tick", status_tick),
    ("scrolling pane", scrolling),
    ("full-window change", full_window),
    ("two panes at once", two_panes),
];

/// Commands that differ the way the renderer compares scenes: pairwise when the counts
/// match, else everything between the common prefix and suffix.
fn changed_commands(old: &Scene, new: &Scene) -> usize {
    let (old, new) = (old.commands(), new.commands());
    if old.len() == new.len() {
        return old.iter().zip(new).filter(|(a, b)| a != b).count();
    }
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(old.len().min(new.len()) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    old.len().max(new.len()) - prefix - suffix
}

/// Whether the scene sends glyph pixels, which makes the CPU renderer repaint everything.
fn uploads(scene: &Scene) -> bool {
    scene
        .commands()
        .iter()
        .any(|command| matches!(command, DrawCommand::Text(text) if !text.uploads.is_empty()))
}

/// Stop what follows the clock: the spinner, and every agent's elapsed time (shown in
/// minutes at this age, so it holds still for half a minute).
fn hold_clock(bench: &mut Bench) {
    theme::PINNED_PHASE.with(|phase| phase.set(Some(0)));
    let now = Instant::now();
    for (_, since) in bench.host.agent_observations.1.values_mut() {
        *since = now.checked_sub(Duration::from_secs(90)).unwrap_or(now);
    }
}

fn median<T: Copy + PartialOrd>(values: &mut [T]) -> T {
    values.sort_by(|a, b| a.partial_cmp(b).expect("ordered"));
    values[values.len() / 2]
}

#[test]
#[ignore = "benchmark: run in release with --ignored --nocapture"]
fn render_bench() {
    let mut bench = Bench::new(1920, 1080);
    let size = bench.size;
    println!(
        "{}x{}, 4 panes of {}x{} cells, {FRAMES} frames per case",
        size.width, size.height, size.cols, size.rows
    );
    println!(
        "| case | median ms | build | raster | copy | changed px | commands | changed | uploading |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let pixels = (size.width * size.height) as usize;
    for (name, step) in CASES {
        bench.show(frame_of(size, STARTS));
        hold_clock(&mut bench);
        let mut renderer = bench.renderer();
        let mut presented = vec![0_u32; pixels];
        let mut previous = vec![0_u32; pixels];
        let (mut total, mut build, mut raster, mut copy) = (vec![], vec![], vec![], vec![]);
        let (mut changed_px, mut changed_cmds) = (vec![], vec![]);
        let (mut commands, mut uploading) = (0, 0);
        let mut last = bench.scene();
        renderer.render_scene(&last).expect("render");
        presented.copy_from_slice(renderer.pixels());
        for i in 0..WARM_UP + FRAMES {
            step(&mut bench, i);
            previous.copy_from_slice(&presented);
            let start = Instant::now();
            let scene = bench.scene();
            let built = Instant::now();
            renderer.render_scene(&scene).expect("render");
            let rastered = Instant::now();
            presented.copy_from_slice(renderer.pixels());
            black_box(&presented);
            let copied = Instant::now();
            if i >= WARM_UP {
                let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1000.0;
                total.push(ms(start, copied));
                build.push(ms(start, built));
                raster.push(ms(built, rastered));
                copy.push(ms(rastered, copied));
                changed_px.push(
                    previous
                        .iter()
                        .zip(&presented)
                        .filter(|(a, b)| a != b)
                        .count(),
                );
                changed_cmds.push(changed_commands(&last, &scene));
                commands = scene.commands().len();
                uploading += usize::from(uploads(&scene));
            }
            last = scene;
        }
        theme::PINNED_PHASE.with(|phase| phase.set(None));
        assert!(
            median(&mut changed_px) > 0,
            "{name} changed nothing on screen"
        );
        println!(
            "| {name} | {:.2} | {:.2} | {:.2} | {:.2} | {} | {commands} | {} | {uploading}/{FRAMES} |",
            median(&mut total),
            median(&mut build),
            median(&mut raster),
            median(&mut copy),
            median(&mut changed_px),
            median(&mut changed_cmds),
        );
    }
}

/// Drive a renderer that repaints only what changed next to one that repaints every frame
/// in full (`resize` forgets the previous frame but keeps the glyph atlas), and require
/// the same pixels after every step.
struct Mirror {
    partial: CpuRenderer,
    full: CpuRenderer,
    steps: usize,
}

impl Mirror {
    fn check(&mut self, bench: &mut Bench, what: &str) {
        let scene = bench.scene();
        let (width, height) = (bench.size.width, bench.size.height);
        self.partial.render_scene(&scene).expect("partial render");
        self.full.resize(width, height, 1.0).expect("resize");
        self.full.render_scene(&scene).expect("full render");
        let differs = self
            .partial
            .pixels()
            .iter()
            .zip(self.full.pixels())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(at, _)| (at % width as usize, at / width as usize))
            .collect::<Vec<_>>();
        assert!(
            differs.is_empty(),
            "step {} ({what}): {} pixels differ, first at {:?}",
            self.steps,
            differs.len(),
            differs[0]
        );
        self.steps += 1;
    }
}

#[test]
fn output_in_two_panes_leaves_every_other_command_in_place() {
    let mut bench = Bench::new(1100, 640);
    hold_clock(&mut bench);
    bench.scene(); // The first frame carries every glyph; compare warm ones.
    let before = bench.scene();
    // A line of Chinese becomes a short ASCII one in the first pane, and a tool call a
    // status line in the last: the run counts of both rows change.
    two_panes(&mut bench, 0);
    let after = bench.scene();
    assert_eq!(after.commands().len(), before.commands().len());
    let changed = changed_commands(&before, &after);
    assert!(
        changed <= 2 * usize::from(bench.size.cols),
        "{changed} commands differ: more than the two rows"
    );
}

#[test]
fn hiding_the_cursor_keeps_the_command_count() {
    let mut bench = Bench::new(1100, 640);
    hold_clock(&mut bench);
    bench.scene();
    let shown = bench.scene();
    let mut frame = frame_of(bench.size, STARTS);
    frame.panes[0].cursor.visible = false;
    bench.show(frame);
    let hidden = bench.scene();
    assert_eq!(hidden.commands().len(), shown.commands().len());
    assert_eq!(changed_commands(&shown, &hidden), 1);
}

#[test]
fn partial_repaint_matches_a_full_repaint_across_a_sequence_of_changes() {
    let mut bench = Bench::new(1100, 640);
    let mut mirror = Mirror {
        partial: bench.renderer(),
        full: bench.renderer(),
        steps: 0,
    };
    mirror.check(&mut bench, "first frame");
    mirror.check(&mut bench, "nothing changed");
    for (name, step) in CASES {
        bench.show(frame_of(bench.size, STARTS));
        for i in 0..3 {
            step(&mut bench, i);
            mirror.check(&mut bench, name);
        }
    }
    // Keep the spinner still, so later steps differ only in what they change.
    theme::PINNED_PHASE.with(|phase| phase.set(Some(0)));
    // Characters the atlas has not seen yet, then the same ones again elsewhere.
    let mut frame = frame_of(bench.size, STARTS);
    set_row(&mut frame, 1, 2, &[("龘靐齉 Ω≈ç√ 한글 ✅", YELLOW)]);
    bench.show(frame.clone());
    mirror.check(&mut bench, "new glyphs");
    set_row(&mut frame, 2, 4, &[("龘靐齉 Ω≈ç√ 한글 ✅", GREEN)]);
    bench.show(frame.clone());
    mirror.check(&mut bench, "cached glyphs elsewhere");
    // Shell overlays and pane decorations come and go.
    bench.host.pointer.pos = Some((40.0, 100.0));
    mirror.check(&mut bench, "hover");
    bench.host.pointer.pos = None;
    bench.host.set_dialog(Dialog::About);
    mirror.check(&mut bench, "dialog opens");
    bench.host.set_dialog(Dialog::None);
    mirror.check(&mut bench, "dialog closes");
    bench.host.preedit = "ㄋㄧˇ".into();
    bench.host.preedit_cursor = Some((0, "ㄋ".len()));
    mirror.check(&mut bench, "composition");
    bench.host.preedit.clear();
    bench.host.preedit_cursor = None;
    mirror.check(&mut bench, "composition ends");
    bench.host.app.local_notice = Some("clipboard: busy".into());
    mirror.check(&mut bench, "status bar notice");
    bench.host.app.local_notice = None;
    mirror.check(&mut bench, "notice clears");
    bench.host.sidebar_mode = SidebarMode::Hidden;
    mirror.check(&mut bench, "sidebar hidden");
    bench.host.painter.mono_size += 2.0;
    mirror.check(&mut bench, "font zoom");
    mirror.check(&mut bench, "after zoom");
    bench.host.painter.reset_atlas();
    mirror.check(&mut bench, "atlas reset");
    mirror.check(&mut bench, "after atlas reset");
    // Every glyph reached the long-lived renderer exactly once, when first drawn. A new
    // renderer given all of them at once must show the same picture (with the sidebar
    // hidden and the spinner pinned, nothing here follows the clock).
    let mut fresh = bench.renderer();
    fresh.render_scene(&bench.scene()).expect("fresh render");
    assert!(
        mirror.partial.pixels() == fresh.pixels(),
        "a glyph is missing or stale after {} steps",
        mirror.steps
    );
    theme::PINNED_PHASE.with(|phase| phase.set(None));
}
