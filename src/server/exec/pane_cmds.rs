//! `exec` arms for pane navigation, layout, copy and paste.

use crate::server::*;

impl State {
    pub(super) fn exec_pane_cmds(&mut self, si: usize, cmd: Cmd) -> Result<Option<Cmd>, String> {
        match cmd {
            Cmd::SelectPane(m) => {
                let s = &self.sessions[si];
                let w = &s.windows[s.active];
                let rects = self.visible_rects(s, w);
                if let Some(n) = neighbor(&rects, w.active, m) {
                    let s = &mut self.sessions[si];
                    let w = &mut s.windows[s.active];
                    w.active = n;
                    w.zoomed = false;
                    self.relayout(si);
                }
            }
            Cmd::NextPane => {
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                let panes = w.panes();
                let i = panes.iter().position(|p| *p == w.active).unwrap_or(0);
                w.active = panes[(i + 1) % panes.len()];
                if w.zoomed {
                    self.relayout(si);
                }
            }
            Cmd::SwapPane {
                source,
                target,
                backward,
            } => {
                let source = source.unwrap_or_else(|| self.active_pane(si));
                let target = match target {
                    Some(target) => target,
                    None => {
                        let (psi, wi) = self.locate(source).ok_or("no such pane")?;
                        let panes = self.sessions[psi].windows[wi].panes();
                        let index = panes.iter().position(|id| *id == source).unwrap();
                        panes[(index + if backward { panes.len() - 1 } else { 1 }) % panes.len()]
                    }
                };
                self.swap_panes(source, target)?;
            }
            Cmd::MoveWindow { backward } => {
                let s = &self.sessions[si];
                let from = s.active;
                let slot = if backward {
                    from.saturating_sub(1)
                } else {
                    (from + 2).min(s.windows.len())
                };
                crate::workspace::order::tab(self, si, from, slot).map_err(|e| e.message)?;
            }
            Cmd::ResizePane(m, n) => {
                let area = self.pane_area(&self.sessions[si]);
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                let (dir, sign, total) = match m {
                    Move::Left => (Dir::H, -1.0, area.w),
                    Move::Right => (Dir::H, 1.0, area.w),
                    Move::Up => (Dir::V, -1.0, area.h),
                    Move::Down => (Dir::V, 1.0, area.h),
                };
                let target = w.active;
                w.layout
                    .resize(target, dir, sign * n as f32 / total.max(1) as f32);
                self.relayout(si);
            }
            Cmd::Zoom => {
                let s = &mut self.sessions[si];
                let w = &mut s.windows[s.active];
                w.zoomed = !w.zoomed && w.panes().len() > 1;
                self.relayout(si);
            }
            Cmd::SelectLayout(_) | Cmd::NextLayout => {
                let wi = self.sessions[si].active;
                let preset = match cmd {
                    Cmd::SelectLayout(preset) => preset,
                    _ => self.sessions[si].windows[wi]
                        .layout_preset
                        .map(crate::layout::Preset::next)
                        .unwrap_or(crate::layout::Preset::EvenHorizontal),
                };
                self.select_layout(si, wi, preset);
            }
            Cmd::NextWindow | Cmd::PrevWindow | Cmd::SelectWindow(_) => {
                let s = &mut self.sessions[si];
                let n = s.windows.len();
                s.active = match cmd {
                    Cmd::NextWindow => (s.active + 1) % n,
                    Cmd::PrevWindow => (s.active + n - 1) % n,
                    Cmd::SelectWindow(i) if i < n => i,
                    _ => return Err("no such window".into()),
                };
                self.relayout(si);
            }
            Cmd::CopyMode { page_up } => {
                let pid = self.active_pane(si);
                if let Some(p) = self.panes.get_mut(&pid) {
                    let (cy, cx) = p.parser.screen().cursor_position();
                    let c = p.copy.get_or_insert(CopyState {
                        cx,
                        cy,
                        anchor: None,
                        line: false,
                    });
                    if page_up {
                        let off = p.parser.screen().scrollback() + p.rect.h as usize;
                        p.parser.screen_mut().set_scrollback(off);
                        c.cy = 0;
                    }
                }
            }
            Cmd::PasteBuffer => {
                if let Some(b) = self.buffer.clone() {
                    let pid = self.active_pane(si);
                    self.paste(pid, &b);
                } else {
                    return Err("no buffer".into());
                }
            }
            other => return Ok(Some(other)),
        }
        self.mark_dirty();
        Ok(None)
    }
}
