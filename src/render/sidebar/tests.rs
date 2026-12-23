use super::*;
use crate::theme::ASCII;

/// Session index of the attached group in [`sixteen_groups`].
const ATTACHED: usize = 9;

fn pv(pid: usize, status: Status, name: &str, message: Option<&str>, focused: bool) -> PaneView {
    PaneView {
        pid,
        status,
        visual: status.into(),
        identity: None,
        name: name.into(),
        spans: Vec::new(),
        state_label: None,
        message: message.map(String::from),
        focused,
    }
}

fn styled_pane() -> PaneView {
    let mut pane = pv(1, Status::Idle, "L · R", None, true);
    pane.spans = vec![
        DisplaySpan {
            text: "L".into(),
            fg: Some("#3af".into()),
            bold: Some(false),
            dim: Some(true),
        },
        DisplaySpan {
            text: " · ".into(),
            fg: None,
            bold: None,
            dim: None,
        },
        DisplaySpan {
            text: "R".into(),
            fg: Some("#123456".into()),
            bold: Some(true),
            dim: Some(false),
        },
    ];
    pane
}

#[test]
fn aurora_sidebar_uses_visual_state_and_identity() {
    let mut pane = pv(1, Status::Done, "codex", None, false);
    pane.visual = Status::Idle.into();
    pane.state_label = Some("idle".into());
    pane.identity = Some("codex".into());
    let mut theme = Theme::terminal();
    theme.aurora = true;
    let lane = Lane {
        t: &theme,
        custom_colors: true,
        tx: 0,
        tw: 25,
        prefix: "C-b".into(),
        lang: Lang::En,
    };
    let mut grid = blank(25, 1);
    draw_pane(&mut grid, &lane, 0, &pane);
    assert_eq!(cell(&grid, 2, 0).s, pane.visual.glyph(theme.ascii));
    assert_eq!(
        cell(&grid, 2, 0).fg,
        theme.state_color(pane.visual.color_role)
    );
    assert_eq!(cell(&grid, 4, 0).fg, theme.agent_accent("codex"));
    assert!(row_text(&grid, 0).ends_with("idle"));
}

#[test]
fn styled_label_only_overrides_its_occurrence_and_preserves_focus_and_state() {
    let pane = styled_pane();
    let t = Theme::terminal();
    let lane = Lane {
        t: &t,
        custom_colors: true,
        tx: 0,
        tw: 25,
        prefix: "C-b".into(),
        lang: Lang::En,
    };
    let mut styled = blank(25, 1);
    draw_pane(&mut styled, &lane, 0, &pane);
    let mut plain_pane = pane.clone();
    plain_pane.spans.clear();
    let mut plain = blank(25, 1);
    draw_pane(&mut plain, &lane, 0, &plain_pane);
    assert_eq!(row_text(&styled, 0), row_text(&plain, 0));
    assert_eq!(cell(&styled, 0, 0).attrs, BOLD | super::super::INVERSE);
    assert_eq!(cell(&styled, 4, 0).attrs, DIM);
    assert_eq!(
        cell(&styled, 4, 0).fg,
        Color::Rgb {
            r: 51,
            g: 170,
            b: 255
        }
    );
    for x in 5..8 {
        assert_eq!(cell(&styled, x, 0).attrs, BOLD);
        assert_eq!(cell(&styled, x, 0).fg, Color::Reset);
    }
    assert_eq!(cell(&styled, 8, 0).attrs, BOLD);
    assert_eq!(
        cell(&styled, 8, 0).fg,
        Color::Rgb {
            r: 18,
            g: 52,
            b: 86
        }
    );
    for x in (0..4).chain(9..25) {
        assert_eq!(
            cell(&styled, x, 0).fg,
            cell(&plain, x, 0).fg,
            "outside label at {x}"
        );
        assert_eq!(
            cell(&styled, x, 0).attrs,
            cell(&plain, x, 0).attrs,
            "outside label at {x}"
        );
    }
}

#[test]
fn styled_label_clips_the_complete_unicode_line_once_without_style_leak() {
    let mut pane = styled_pane();
    pane.spans[0].text = "甲乙".into();
    pane.spans[2].text = "丙丁Z".into();
    pane.name = pane.spans.iter().map(|s| s.text.as_str()).collect();
    let t = Theme::terminal();
    let lane = Lane {
        t: &t,
        custom_colors: true,
        tx: 0,
        tw: 25,
        prefix: "C-b".into(),
        lang: Lang::En,
    };
    for room in 0..=14 {
        let mut grid = blank(25, 1);
        draw_pane_name(&mut grid, &lane, 0, room, &pane, BOLD);
        assert_eq!(
            row_text(&grid, 0).trim_start(),
            cut(&pane.name, room as usize, t.g.ellipsis),
            "budget {room}"
        );
        for x in PANE_PREFIX + room..25 {
            assert_eq!(cell(&grid, x, 0).s, " ");
            assert_eq!(cell(&grid, x, 0).fg, Color::Reset);
            assert_eq!(cell(&grid, x, 0).attrs, 0);
        }
        if pane.name.width() > room as usize && room > 0 {
            let ell = grid.cells.iter().find(|c| c.s == t.g.ellipsis).unwrap();
            assert_eq!(ell.fg, Color::Reset);
            assert_eq!(ell.attrs, BOLD);
        }
    }
}

#[test]
fn styled_foregrounds_respect_each_clients_no_color_even_with_explicit_presets() {
    use crate::theme::{ClientEnv, ThemeCfg};
    let pane = styled_pane();
    for preset in ["terminal", "dark", "light", "mono"] {
        let cfg = ThemeCfg {
            preset: preset.into(),
            ..ThemeCfg::default()
        };
        for env in [
            ClientEnv::default(),
            ClientEnv {
                no_color: true,
                ..ClientEnv::default()
            },
            ClientEnv {
                dumb: true,
                ..ClientEnv::default()
            },
        ] {
            let theme = Theme::resolve(&cfg, &env);
            let lane = Lane {
                t: &theme,
                custom_colors: custom_foregrounds(&theme, &env),
                tx: 0,
                tw: 25,
                prefix: "C-b".into(),
                lang: Lang::En,
            };
            let mut grid = blank(25, 1);
            draw_pane(&mut grid, &lane, 0, &pane);
            let expected = if preset == "mono" || env.no_color || env.dumb {
                Color::Reset
            } else {
                Color::Rgb {
                    r: 51,
                    g: 170,
                    b: 255,
                }
            };
            assert_eq!(cell(&grid, 4, 0).fg, expected, "{preset} / {env:?}");
            assert_eq!(cell(&grid, 4, 0).attrs, DIM);
            assert_eq!(cell(&grid, 0, 0).attrs, BOLD | super::super::INVERSE);
        }
    }
}

#[test]
fn studio_sidebar_paints_background_and_mono_leaves_it_uncolored() {
    let st = crate::server::test_state();
    let mut s = crate::server::test_session("studio", 80, 10, 7);
    s.sidebar = true;
    for env in [
        crate::theme::ClientEnv::default(),
        crate::theme::ClientEnv {
            no_color: true,
            ..Default::default()
        },
    ] {
        let mut c = crate::server::test_client("studio");
        c.env = env;
        let theme = Theme::resolve(&st.cfg.theme, &env);
        let cx = Ctx {
            st: &st,
            s: &s,
            c: &c,
            w: 80,
            h: 10,
            rects: vec![],
            area: st.pane_area(&s),
            theme: theme.clone(),
            lang: Lang::En,
        };
        let mut g = blank(80, 10);
        draw_sidebar(&mut g, &cx);
        let sx = 80 - st.sidebar_width(&s);
        for y in 0..9 {
            for x in sx..80 {
                assert_eq!(cell(&g, x, y).bg, theme.c(theme.sidebar_bg), "{x}, {y}");
            }
        }
        assert_eq!(cell(&g, sx, 0).fg, theme.c(theme.border));
    }
}

fn group(si: usize, name: &str, open: bool, panes: Vec<PaneView>) -> GroupView {
    GroupView {
        si,
        name: name.into(),
        open,
        panes,
    }
}

fn blank(w: u16, h: u16) -> Grid {
    Grid {
        w,
        h,
        cells: vec![Cell::default(); w as usize * h as usize],
    }
}

fn cell(g: &Grid, x: u16, y: u16) -> &Cell {
    &g.cells[y as usize * g.w as usize + x as usize]
}

fn row_text(g: &Grid, y: u16) -> String {
    (0..g.w)
        .map(|x| cell(g, x, y))
        .filter(|c| !c.skip)
        .map(|c| c.s.as_str())
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Lay out and draw the groups into a `width` x `height` grid, as `draw_sidebar` does.
fn draw_with(
    t: &Theme,
    groups: &[GroupView],
    any: bool,
    hints: bool,
    width: u16,
    height: u16,
) -> Grid {
    let rows = layout_rows(groups, any, hints, width, height, Lang::En);
    let lane = Lane {
        t,
        custom_colors: !t.mono,
        tx: 0,
        tw: width,
        prefix: "C-b".into(),
        lang: Lang::En,
    };
    let mut g = blank(width, height);
    for r in &rows {
        draw_row(&mut g, &lane, r, groups);
    }
    g
}

fn draw(groups: &[GroupView], any: bool, hints: bool, width: u16, height: u16) -> Grid {
    draw_with(&Theme::terminal(), groups, any, hints, width, height)
}

fn y_of(rows: &[SidebarRow], kind: SidebarKind) -> Option<u16> {
    rows.iter().find(|r| r.kind == kind).map(|r| r.y)
}

fn more_count(rows: &[SidebarRow]) -> Option<usize> {
    rows.iter().find_map(|r| match r.kind {
        SidebarKind::More(n) => Some(n),
        _ => None,
    })
}

fn closed_sessions(rows: &[SidebarRow]) -> Vec<usize> {
    rows.iter()
        .filter(|r| r.kind == SidebarKind::SessionClosed)
        .filter_map(|r| r.session)
        .collect()
}

/// Sixteen sessions; the attached one has two panes and its second pane is focused.
fn sixteen_groups() -> Vec<GroupView> {
    (0..16)
        .map(|si| {
            if si == ATTACHED {
                group(
                    si,
                    "s9",
                    true,
                    vec![
                        pv(91, Status::Idle, "a", None, false),
                        pv(92, Status::Working, "b", None, true),
                    ],
                )
            } else {
                group(
                    si,
                    &format!("s{si}"),
                    false,
                    vec![pv(100 + si, Status::Working, "x", None, false)],
                )
            }
        })
        .collect()
}

/// One attached session with `n` idle panes (pids 1..=n); `focus` is the focused pid.
fn many_panes(n: usize, focus: usize) -> Vec<GroupView> {
    let panes = (1..=n)
        .map(|i| pv(i, Status::Idle, &format!("a{i}"), None, i == focus))
        .collect();
    vec![group(0, "demo", true, panes)]
}

#[test]
fn focused_row_has_pointer_and_bold() {
    let groups = vec![group(
        0,
        "demo",
        true,
        vec![
            pv(1, Status::Idle, "pi", None, false),
            pv(2, Status::Blocked, "claude", Some("need approval"), true),
        ],
    )];
    let rows = layout_rows(&groups, true, true, 25, 12, Lang::En);
    let g = draw(&groups, true, true, 25, 12);
    let focused = rows
        .iter()
        .find(|r| r.kind == SidebarKind::Pane && r.pane == Some(2))
        .unwrap();
    let plain = rows
        .iter()
        .find(|r| r.kind == SidebarKind::Pane && r.pane == Some(1))
        .unwrap();
    assert!(
        row_text(&g, focused.y).starts_with("› ▲ claude"),
        "{:?}",
        row_text(&g, focused.y)
    );
    assert!(
        row_text(&g, plain.y).starts_with("  ○ pi"),
        "{:?}",
        row_text(&g, plain.y)
    );
    let pointer = cell(&g, 0, focused.y);
    assert_eq!(pointer.attrs & BOLD, BOLD, "focused pointer is bold");
}

#[test]
fn blocked_message_sits_on_indented_detail_line() {
    let groups = vec![group(
        0,
        "demo",
        true,
        vec![pv(
            2,
            Status::Blocked,
            "claude",
            Some("need approval"),
            false,
        )],
    )];
    let rows = layout_rows(&groups, true, true, 25, 12, Lang::En);
    let pane_y = y_of(&rows, SidebarKind::Pane).unwrap();
    let g = draw(&groups, true, true, 25, 12);
    assert_eq!(y_of(&rows, SidebarKind::Detail), Some(pane_y + 1));
    assert_eq!(row_text(&g, pane_y + 1), "    need approval");
}

#[test]
fn legend_fits_a_25_column_slot() {
    let t = Theme::terminal();
    let mut a = Theme::terminal();
    a.g = ASCII;
    assert_eq!(legend_text(&t, false, Lang::En), "●work ▲block ◆done ○idle");
    assert_eq!(
        legend_text(&t, true, Lang::En),
        "● work ▲ block ◆ done ○ idle"
    );
    assert!(legend_text(&t, false, Lang::En).width() <= 25);
    assert!(legend_text(&a, false, Lang::En).width() <= 25);
    assert!(legend_text(&t, true, Lang::En).width() <= 28);
}

#[test]
fn overflow_ends_with_more_marker_and_keeps_footer() {
    let panes: Vec<PaneView> = (1..=40)
        .map(|i| pv(i, Status::Idle, &format!("a{i}"), None, false))
        .collect();
    let rows = layout_rows(
        &[group(0, "demo", true, panes)],
        true,
        true,
        25,
        30,
        Lang::En,
    );
    let more = rows
        .iter()
        .find(|r| matches!(r.kind, SidebarKind::More(_)))
        .unwrap();
    assert_eq!(more.kind, SidebarKind::More(18));
    assert_eq!(more.y, 25);
    assert_eq!(y_of(&rows, SidebarKind::Legend), Some(27));
    assert_eq!(y_of(&rows, SidebarKind::Hint), Some(28));
    assert!(
        rows.iter().all(|r| r.y <= 25 || r.y >= 27),
        "no row under the footer"
    );
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Closed sessions give up their space before the attached group and its
    /// focused pane; the overflow chip counts the dropped rows (e3a15a0).
    #[test]
    fn prop_sidebar_overflow_keeps_attached_group_and_counts_hidden_rows(
        count in 12usize..40,
        index in 0usize..40,
        height in 10u16..16,
    ) {
        let attached = index % count;
        let groups: Vec<_> = (0..count).map(|i| {
            group(i, &format!("s{i}"), i == attached, vec![pv(i + 1, Status::Idle, "agent", None, i == attached)])
        }).collect();
        let rows = layout_rows(&groups, true, true, 25, height, Lang::En);
        let visible_groups = rows.iter().filter(|row| matches!(row.kind, SidebarKind::SessionOpen | SidebarKind::SessionClosed)).count();
        prop_assert!(y_of(&rows, SidebarKind::Pane).is_some());
        prop_assert_eq!(more_count(&rows), Some(count - visible_groups));
    }
}

#[test]
fn sixteen_sessions_at_height_ten_keep_attached_group_and_focus() {
    let groups = sixteen_groups();
    let rows = layout_rows(&groups, true, true, 25, 10, Lang::En);
    assert_eq!(more_count(&rows), Some(15), "all 15 closed groups hidden");
    assert!(y_of(&rows, SidebarKind::SessionOpen).is_some());
    assert!(closed_sessions(&rows).is_empty());
    let focused_y = rows
        .iter()
        .find(|r| r.pane == Some(92))
        .expect("focused pane row")
        .y;
    let g = draw(&groups, true, true, 25, 10);
    assert!(row_text(&g, y_of(&rows, SidebarKind::SessionOpen).unwrap()).starts_with("▾ s9"));
    assert!(
        row_text(&g, focused_y).starts_with("› ● b"),
        "{:?}",
        row_text(&g, focused_y)
    );
}

#[test]
fn closed_groups_nearest_the_attached_one_are_kept_first() {
    let groups = sixteen_groups();
    let rows = layout_rows(&groups, true, true, 25, 14, Lang::En);
    assert_eq!(closed_sessions(&rows), vec![8, 10]);
    assert_eq!(more_count(&rows), Some(13));
    let open_y = y_of(&rows, SidebarKind::SessionOpen).unwrap();
    let closed_y: Vec<u16> = rows
        .iter()
        .filter(|r| r.kind == SidebarKind::SessionClosed)
        .map(|r| r.y)
        .collect();
    assert!(
        closed_y[0] < open_y && open_y < closed_y[1],
        "{closed_y:?} {open_y}"
    );
}

#[test]
fn many_panes_in_open_group_keep_header_focus_and_marker_count() {
    let groups = many_panes(40, 25);
    let rows = layout_rows(&groups, true, true, 25, 12, Lang::En);
    assert_eq!(more_count(&rows), Some(36), "41 rows, 5 kept");
    let pane_ids: Vec<usize> = rows
        .iter()
        .filter(|r| r.kind == SidebarKind::Pane)
        .filter_map(|r| r.pane)
        .collect();
    assert_eq!(
        pane_ids,
        vec![23, 24, 25, 26],
        "window centred on the focus"
    );
    assert!(y_of(&rows, SidebarKind::SessionOpen).is_some());
    let g = draw(&groups, true, true, 25, 12);
    let focus_y = rows.iter().find(|r| r.pane == Some(25)).unwrap().y;
    assert!(
        row_text(&g, focus_y).starts_with("› ○ a25"),
        "{:?}",
        row_text(&g, focus_y)
    );
}

#[test]
fn focus_on_the_last_pane_moves_the_window_to_the_end() {
    let groups = many_panes(40, 40);
    let rows = layout_rows(&groups, true, true, 25, 12, Lang::En);
    let pane_ids: Vec<usize> = rows
        .iter()
        .filter(|r| r.kind == SidebarKind::Pane)
        .filter_map(|r| r.pane)
        .collect();
    assert_eq!(pane_ids, vec![37, 38, 39, 40]);
    assert_eq!(more_count(&rows), Some(36));
}

#[test]
fn blocked_detail_moves_with_its_pane_when_trimmed() {
    let mut panes: Vec<PaneView> = (1..=6)
        .map(|i| pv(i, Status::Idle, &format!("a{i}"), None, false))
        .collect();
    panes[2] = pv(3, Status::Blocked, "claude", Some("need approval"), true);
    let groups = vec![group(0, "demo", true, panes)];
    let rows = layout_rows(&groups, true, true, 25, 9, Lang::En);
    let pane_y = rows
        .iter()
        .find(|r| r.pane == Some(3) && r.kind == SidebarKind::Pane)
        .unwrap()
        .y;
    assert_eq!(y_of(&rows, SidebarKind::Detail), Some(pane_y + 1));
    assert_eq!(more_count(&rows), Some(5));
    let g = draw(&groups, true, true, 25, 9);
    assert_eq!(row_text(&g, pane_y + 1), "    need approval");
}

#[test]
fn collapsed_session_shows_counts_and_hides_zeros() {
    let groups = vec![
        group(0, "demo", true, vec![pv(1, Status::Idle, "pi", None, true)]),
        group(
            1,
            "build",
            false,
            vec![
                pv(2, Status::Working, "w1", None, false),
                pv(3, Status::Working, "w2", None, false),
                pv(4, Status::Blocked, "b1", Some("x"), false),
            ],
        ),
        group(
            2,
            "idle-only",
            false,
            vec![
                pv(5, Status::Idle, "i", None, false),
                pv(6, Status::Idle, "j", None, false),
            ],
        ),
    ];
    assert_eq!(
        counts(&groups[1].panes),
        vec![(Status::Blocked, 1), (Status::Working, 2)]
    );
    assert_eq!(counts(&groups[2].panes), vec![(Status::Idle, 2)]);
    let rows = layout_rows(&groups, true, true, 25, 14, Lang::En);
    let closed: Vec<u16> = rows
        .iter()
        .filter(|r| r.kind == SidebarKind::SessionClosed)
        .map(|r| r.y)
        .collect();
    let g = draw(&groups, true, true, 25, 14);
    let build = row_text(&g, closed[0]);
    assert!(build.starts_with("▸ build"), "{build:?}");
    assert!(build.ends_with("▲1 ●2"), "{build:?}");
    assert_eq!(build.width(), 25);
    assert!(row_text(&g, closed[1]).ends_with("○2"));
}

#[test]
fn state_word_drops_when_name_budget_is_small() {
    let groups = vec![group(
        0,
        "demo",
        true,
        vec![pv(2, Status::Blocked, "claude-long-name", None, false)],
    )];
    let rows = layout_rows(&groups, true, false, 9, 6, Lang::En);
    let g = draw(&groups, true, false, 9, 6);
    let y = y_of(&rows, SidebarKind::Pane).unwrap();
    let text = row_text(&g, y);
    assert!(!text.contains("blocked"), "{text:?}");
    assert!(text.starts_with("  ▲ "), "{text:?}");
    assert!(
        text.ends_with('…'),
        "name is cut with an ellipsis: {text:?}"
    );
    assert!(text.width() <= 9);
}

#[test]
fn empty_state_shows_only_without_agents_and_with_hints() {
    let groups = vec![group(
        0,
        "demo",
        true,
        vec![pv(1, Status::Idle, "sh", None, false)],
    )];
    assert_eq!(
        empty_lines(25, "—", Lang::En),
        vec![
            "no agent reports — see:",
            "crew pane report-agent",
            "--help"
        ]
    );
    let count = |rows: &[SidebarRow]| {
        rows.iter()
            .filter(|r| matches!(r.kind, SidebarKind::Empty(_)))
            .count()
    };
    assert_eq!(
        count(&layout_rows(&groups, false, true, 25, 20, Lang::En)),
        3
    );
    assert_eq!(
        count(&layout_rows(&groups, false, false, 25, 20, Lang::En)),
        0
    );
    assert_eq!(
        count(&layout_rows(&groups, true, true, 25, 20, Lang::En)),
        0
    );
}

#[test]
fn empty_hint_wraps_to_the_same_height_in_both_glyph_sets() {
    for w in [9u16, 12, 16, 25, 40] {
        assert_eq!(
            empty_lines(w, "—", Lang::En).len(),
            empty_lines(w, ASCII.dash, Lang::En).len(),
            "width {w}"
        );
    }
}

#[test]
fn footer_is_dropped_before_the_list_is_squeezed() {
    assert_eq!(footer_plan(true, 29), (true, true));
    assert_eq!(footer_plan(true, 4), (true, false));
    assert_eq!(footer_plan(true, 2), (false, false));
    assert_eq!(footer_plan(false, 29), (true, false));
}

#[test]
fn wrap_splits_long_words_and_respects_width() {
    assert_eq!(wrap("abcdefghij kl", 4), vec!["abcd", "efgh", "ij", "kl"]);
    assert!(wrap("x", 0).is_empty());
}

#[test]
fn clean_replaces_control_characters() {
    assert_eq!(clean("a\tb\nc"), "a b c");
}

/// Mono keeps muted chrome faint (DIM); colour mode must not gain any DIM.
#[test]
fn mono_muted_chrome_is_dim_and_colour_mode_is_not() {
    let groups = vec![
        group(
            0,
            "demo",
            true,
            vec![pv(
                2,
                Status::Blocked,
                "claude",
                Some("need approval"),
                true,
            )],
        ),
        group(
            1,
            "build",
            false,
            vec![
                pv(3, Status::Working, "w", None, false),
                pv(4, Status::Working, "w2", None, false),
            ],
        ),
    ];
    let rows = layout_rows(&groups, true, true, 25, 12, Lang::En);
    let row_y = |kind| y_of(&rows, kind).unwrap();
    let mut mono = Theme::terminal();
    mono.mono = true;
    let g = draw_with(&mono, &groups, true, true, 25, 12);
    let all_dim = |y: u16| {
        (0..25).all(|x| {
            let c = cell(&g, x, y);
            c.s == " " || c.attrs & DIM != 0
        })
    };
    assert!(all_dim(row_y(SidebarKind::Legend)), "legend");
    assert!(all_dim(row_y(SidebarKind::Hint)), "hint");
    assert!(all_dim(row_y(SidebarKind::Detail)), "blocked detail");
    let pane_y = row_y(SidebarKind::Pane);
    assert!(cell(&g, 24, pane_y).attrs & DIM != 0, "state word");
    let closed_y = row_y(SidebarKind::SessionClosed);
    assert!(cell(&g, 24, closed_y).attrs & DIM != 0, "collapsed count");

    let colour = draw(&groups, true, true, 25, 12);
    assert!(colour.cells.iter().all(|c| c.attrs & DIM == 0));
}

#[test]
fn mono_empty_state_and_more_marker_are_dim() {
    let groups = sixteen_groups();
    let mut mono = Theme::terminal();
    mono.mono = true;
    let g = draw_with(&mono, &groups, true, true, 25, 10);
    let more_y = layout_rows(&groups, true, true, 25, 10, Lang::En)
        .iter()
        .find(|r| matches!(r.kind, SidebarKind::More(_)))
        .unwrap()
        .y;
    assert!(cell(&g, 0, more_y).attrs & DIM != 0, "more marker");
    let empty = draw_with(
        &mono,
        &[group(0, "demo", true, vec![])],
        false,
        true,
        25,
        12,
    );
    let hint_y = layout_rows(
        &[group(0, "demo", true, vec![])],
        false,
        true,
        25,
        12,
        Lang::En,
    )
    .iter()
    .find(|r| matches!(r.kind, SidebarKind::Empty(0)))
    .unwrap()
    .y;
    assert!(cell(&empty, 0, hint_y).attrs & DIM != 0, "empty state");
}

/// ASCII mode: every sidebar line is ASCII, including the overflow marker and the empty hint.
#[test]
fn ascii_sidebar_rows_are_ascii() {
    let mut t = Theme::terminal();
    t.g = ASCII;
    t.ascii = true;
    let mixed = vec![
        group(
            0,
            "demo",
            true,
            vec![pv(
                2,
                Status::Blocked,
                "claude",
                Some("need approval"),
                true,
            )],
        ),
        group(
            1,
            "build",
            false,
            vec![pv(3, Status::Done, "d", None, false)],
        ),
    ];
    let cases: [(Vec<GroupView>, bool, u16); 3] = [
        (sixteen_groups(), true, 10),
        (mixed.clone(), true, 12),
        (mixed, false, 12),
    ];
    for (groups, any, h) in &cases {
        let g = draw_with(&t, groups, *any, true, 25, *h);
        for y in 0..*h {
            let text = row_text(&g, y);
            assert!(text.is_ascii(), "row {y}: {text:?}");
        }
    }
    let overflow = draw_with(&t, &sixteen_groups(), true, true, 25, 10);
    assert!(
        row_text(&overflow, 5).contains("~ +15 more"),
        "{:?}",
        row_text(&overflow, 5)
    );
    // Tall enough that the hint is not shed, so its dash is visible.
    let empty = draw_with(&t, &cases[2].0, false, true, 25, 20);
    assert!(
        (0..20).any(|y| row_text(&empty, y).contains("reports - see:")),
        "dash comes from the ASCII table"
    );
}

/// Draw like `draw_sidebar` but in `lang`, for the zh-TW checks below.
fn draw_in(
    t: &Theme,
    groups: &[GroupView],
    any: bool,
    width: u16,
    height: u16,
    lang: Lang,
) -> Grid {
    let rows = layout_rows(groups, any, true, width, height, lang);
    let lane = Lane {
        t,
        custom_colors: !t.mono,
        tx: 0,
        tw: width,
        prefix: "C-b".into(),
        lang,
    };
    let mut g = blank(width, height);
    for r in &rows {
        draw_row(&mut g, &lane, r, groups);
    }
    g
}

#[test]
fn zh_tw_legend_fits_the_default_sidebar_text_width() {
    let t = Theme::terminal();
    let text = legend_text(&t, false, Lang::ZhTw);
    assert_eq!(text, "●執行 ▲待回應 ◆完成 ○閒置");
    assert!(text.width() <= 25, "{text:?}");
}

#[test]
fn zh_tw_title_hint_empty_state_and_state_words() {
    let t = Theme::terminal();
    let groups = vec![group(
        0,
        "demo",
        true,
        vec![pv(1, Status::Blocked, "claude", None, true)],
    )];
    let g = draw_in(&t, &groups, true, 25, 12, Lang::ZhTw);
    let title = row_text(&g, 0);
    assert!(title.starts_with("代理"), "{title:?}");
    let pane_y = y_of(
        &layout_rows(&groups, true, true, 25, 12, Lang::ZhTw),
        SidebarKind::Pane,
    )
    .unwrap();
    assert!(
        row_text(&g, pane_y).ends_with("待回應"),
        "{:?}",
        row_text(&g, pane_y)
    );
    let hint = row_text(&g, 10);
    assert_eq!(hint, "C-b a 隱藏  C-b s 切換", "{hint:?}");
    assert!(legend_text(&t, false, Lang::ZhTw).contains("待回應"));

    let empty = vec![group(0, "demo", true, vec![])];
    let e = draw_in(&t, &empty, false, 25, 12, Lang::ZhTw);
    let first = row_text(&e, 2);
    assert!(first.starts_with("尚無代理回報"), "{first:?}");
    let lines = empty_lines(25, "—", Lang::ZhTw);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines.iter().all(|l| l.width() <= 25), "{lines:?}");
}

#[test]
fn zh_tw_overflow_marker_counts_hidden_rows() {
    let t = Theme::terminal();
    let panes: Vec<PaneView> = (0..40)
        .map(|i| pv(i, Status::Working, &format!("p{i}"), None, i == 20))
        .collect();
    let groups = vec![group(0, "demo", true, panes)];
    let rows = layout_rows(&groups, true, true, 25, 12, Lang::ZhTw);
    let g = draw_in(&t, &groups, true, 25, 12, Lang::ZhTw);
    let more_y = rows
        .iter()
        .find(|r| matches!(r.kind, SidebarKind::More(_)))
        .unwrap()
        .y;
    let text = row_text(&g, more_y);
    assert!(text.ends_with("更多") && text.contains('+'), "{text:?}");
}
