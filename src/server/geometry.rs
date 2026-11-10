//! Pane and sidebar geometry of a session's active window; read-only queries on `State`.

use crate::server::*;

impl State {
    pub fn sidebar_width(&self, s: &Session) -> u16 {
        if s.sidebar && s.cols > self.cfg.sidebar_width + 20 {
            self.cfg.sidebar_width
        } else {
            0
        }
    }

    pub(crate) fn sidebar_x(&self, s: &Session) -> u16 {
        if self.cfg.sidebar_side.is_left() {
            self.tree_width(s)
        } else {
            s.cols - self.sidebar_width(s)
        }
    }

    pub(crate) fn files_x(&self, s: &Session) -> u16 {
        s.cols
            - self.files_width(s)
            - if self.cfg.sidebar_side.is_right() {
                self.sidebar_width(s)
            } else {
                0
            }
    }

    /// Whether the toolbar row is drawn for `s`: the option is on and the session has at least
    /// 5 rows (toolbar, separator, 2 pane rows, status bar).
    pub fn toolbar_shown(&self, s: &Session) -> bool {
        self.cfg.toolbar && s.rows >= 5
    }

    pub(crate) fn aurora(&self) -> bool {
        self.cfg.theme.preset == "aurora"
    }

    pub(crate) fn tab_row(&self, s: &Session) -> u16 {
        s.rows.saturating_sub(1)
    }

    pub(crate) fn tree_width(&self, s: &Session) -> u16 {
        if self.aurora()
            && self.cfg.workspace_tree
            && s.rows >= 4
            && s.cols > self.sidebar_width(s) + self.cfg.sidebar_width + 20
        {
            self.cfg.sidebar_width
        } else {
            0
        }
    }

    pub(crate) fn files_width(&self, s: &Session) -> u16 {
        let width = self.cfg.changed_files_width.clamp(16, 60);
        if self.aurora()
            && self.cfg.changed_files
            && s.cols >= self.sidebar_width(s) + self.tree_width(s) + width + 40
        {
            width
        } else {
            0
        }
    }

    /// Columns and rows the panes share: below the toolbar and divider (when shown), above the status
    /// row, excluding the configured sidebar and auxiliary rails.
    pub fn pane_area(&self, s: &Session) -> Rect {
        let top = 2 * u16::from(self.toolbar_shown(s));
        let sidebar = self.sidebar_width(s);
        Rect {
            x: self.tree_width(s)
                + if self.cfg.sidebar_side.is_left() {
                    sidebar
                } else {
                    0
                },
            y: top,
            w: s.cols - sidebar - self.tree_width(s) - self.files_width(s),
            h: s.rows.saturating_sub(1 + top).max(1),
        }
    }

    /// Pane rects from the layout tree, before title rows are reserved. Zoom gives the active
    /// pane the whole area.
    pub(super) fn layout_rects(&self, s: &Session, w: &Window) -> Vec<(usize, Rect)> {
        let area = self.desktop.native_viewport(s.id).map_or_else(
            || self.pane_area(s),
            |viewport| Rect {
                x: 0,
                y: 0,
                w: viewport.cols,
                h: viewport.rows,
            },
        );
        if w.zoomed {
            return vec![(w.active, area)];
        }
        let mut v = vec![];
        w.layout.layout(area, &mut v);
        v
    }

    pub(super) fn title_mode(&self) -> TitleMode {
        match self.cfg.pane_titles.as_str() {
            "off" => TitleMode::Off,
            "always" => TitleMode::Always,
            _ => TitleMode::Auto,
        }
    }

    pub(super) fn pane_has_info(&self, pid: usize) -> bool {
        self.panes.get(&pid).is_some_and(|p| {
            p.agent.is_some()
                || p.detected_agent.is_some()
                || p.label.as_deref().is_some_and(|l| !l.is_empty())
                || (!self.cfg.pane_template.is_empty()
                    && !self
                        .metadata
                        .values(crate::metadata::Key::Pane(pid), Instant::now())
                        .is_empty())
                || crate::metadata::display::pane(self, pid, crate::i18n::Lang::En).is_some_and(
                    |display| {
                        display.presentation.title.is_some()
                            || display.presentation.display_agent.is_some()
                    },
                )
        })
    }

    /// Panes whose layout rect starts with a title row.
    pub(super) fn titled_panes(&self, w: &Window, rects: &[(usize, Rect)]) -> Vec<usize> {
        let mode = self.title_mode();
        let split = w.panes().len() >= 2;
        rects
            .iter()
            .filter(|(pid, r)| wants_title(mode, split, w.zoomed, r.h, self.pane_has_info(*pid)))
            .map(|(pid, _)| *pid)
            .collect()
    }

    /// Content rects of the visible panes. A titled pane's first row is its title, so its
    /// rect starts one row lower (PTY size and mouse hit-tests use this rect).
    pub fn visible_rects(&self, s: &Session, w: &Window) -> Vec<(usize, Rect)> {
        let rects = self.layout_rects(s, w);
        if self.desktop.native_viewport(s.id).is_some() {
            return rects;
        }
        let titled = self.titled_panes(w, &rects);
        rects
            .into_iter()
            .map(|(pid, r)| {
                if titled.contains(&pid) {
                    (
                        pid,
                        Rect {
                            y: r.y + 1,
                            h: r.h - 1,
                            ..r
                        },
                    )
                } else {
                    (pid, r)
                }
            })
            .collect()
    }

    /// The title row of each titled pane (1 row, same columns as the pane).
    pub fn title_rows(&self, s: &Session, w: &Window) -> Vec<(usize, Rect)> {
        let rects = self.layout_rects(s, w);
        let titled = self.titled_panes(w, &rects);
        rects
            .into_iter()
            .filter(|(pid, _)| titled.contains(pid))
            .map(|(pid, r)| (pid, Rect { h: 1, ..r }))
            .collect()
    }
}
