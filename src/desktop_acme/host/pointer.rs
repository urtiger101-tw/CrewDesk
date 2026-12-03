//! Pointer, wheel and cursor handling of the desktop host.
use super::*;

impl Host {
    // ── Pointer ─────────────────────────────────────────────────────────────────────

    pub(super) fn body_of(&self, pane_id: u64) -> Option<[f32; 4]> {
        self.bodies
            .iter()
            .find(|(id, _)| *id == pane_id)
            .map(|(_, r)| *r)
    }

    pub(super) fn cell_at(&self, pane_id: u64, point: (f32, f32)) -> Option<(i32, i32)> {
        let body = self.body_of(pane_id)?;
        let cell = self.app.cell?;
        Some(terminal::cell_at(body, cell, point))
    }

    pub(super) fn pointer_button(
        &mut self,
        pressed: bool,
        (x, y): (f32, f32),
        button: u16,
    ) -> bool {
        self.pointer.pos = Some((x, y));
        self.pointer.pressed = pressed && button == 0;
        // Back/forward (3, 4) and anything else are not terminal buttons.
        let Some(name) = (match button {
            0 => Some("left"),
            1 => Some("right"),
            2 => Some("middle"),
            _ => None,
        }) else {
            return false;
        };
        // Floating image cards: header drag, grip resize, image pan and double-click reset.
        if button == 0 {
            if pressed {
                if !self.modal()
                    && self.menu.is_none()
                    && self.image_floats.pointer_down((x, y), Instant::now())
                {
                    self.sync_cursor((x, y));
                    return true;
                }
            } else if self.image_floats.pointer_up() {
                self.sync_cursor((x, y));
                return true;
            }
        }
        if pressed {
            self.press_at((x, y), button, name);
            return true;
        }
        match self.press.take() {
            Some(Press::Pane(pane_id, pressed_name)) => {
                if let Some((row, col)) = self.cell_at(pane_id, (x, y)) {
                    self.app
                        .pointer(pane_id, row, col, pressed_name, "release", self.shift, 1);
                }
            }
            // Chrome controls are clicked with the left button only, like Slint's `clicked`.
            Some(Press::Chrome(action)) if button == 0 => {
                let still = canvas::hit_at(&self.hits, (x, y)).map(|h| &h.action) == Some(&action);
                if still {
                    self.run_action(action);
                }
            }
            Some(Press::Header(drag)) if button == 0 => {
                if let Some((pane_id, other_pane_id)) = drag.release().filter(|_| !self.modal()) {
                    self.app.send(GuiAction::SwapPanes {
                        pane_id,
                        other_pane_id,
                    });
                }
                self.sync_cursor((x, y));
            }
            Some(Press::Resize(drag)) if button == 0 => {
                if drag.valid(&self.app.state, self.resize_blocked()) {
                    if let Some(action) = self.pane_resize.release(drag, (x, y), Instant::now()) {
                        self.send_final_resize(action);
                    }
                } else {
                    self.pane_resize.cancel();
                }
                self.sync_cursor((x, y));
            }
            Some(Press::Resize(drag)) => self.press = Some(Press::Resize(drag)),
            Some(Press::Scrollbar { target, bar, grab }) if button == 0 => {
                if !self.modal()
                    && self
                        .app
                        .pane(target.pane_id)
                        .is_some_and(|(current, _)| current == target)
                {
                    self.app.scroll_to(target.pane_id, bar.offset_at(y, grab));
                }
            }
            Some(drag @ Press::Scrollbar { .. }) => self.press = Some(drag),
            Some(Press::SubagentMove { hub, key, grab }) if button == 0 => {
                if !self.modal() && self.app.state.active_hub == hub {
                    self.floats.move_card(&hub, &key, (x - grab.0, y - grab.1));
                }
                self.sync_cursor((x, y));
            }
            Some(Press::SubagentScroll {
                hub,
                key,
                bar,
                grab,
            }) if button == 0 => {
                if !self.modal() && self.app.state.active_hub == hub {
                    self.floats
                        .scroll_to(&hub, &key, bar.offset_at(y, grab) as usize);
                }
                self.sync_cursor((x, y));
            }
            Some(drag @ (Press::SubagentMove { .. } | Press::SubagentScroll { .. })) => {
                self.press = Some(drag)
            }
            // Another button released mid-drag: keep the drag.
            Some(Press::Header(drag)) => self.press = Some(Press::Header(drag)),
            // Released before the pointer travelled far enough to move the window: a click.
            Some(Press::Caption(press)) if button == 0 => {
                if self
                    .title_clicks
                    .click(Instant::now(), press.origin, frame::DOUBLE_CLICK)
                {
                    self.run_action(UiAction::WindowToggleMaximize);
                }
            }
            Some(Press::Caption(_) | Press::Chrome(_)) | None => {}
        }
        true
    }

    pub(super) fn press_at(&mut self, point: (f32, f32), button: u16, name: &'static str) {
        // A second button pressed over a pane would overwrite the first button's press and
        // lose its release, so release the first one now.
        if let Some(Press::Pane(pane_id, held)) = self.press
            && held != name
            && let Some((row, col)) = self.cell_at(pane_id, point)
        {
            self.app
                .pointer(pane_id, row, col, held, "release", self.shift, 1);
        }
        // A second button during a pane or image card drag cancels it instead of starting
        // something new under the pointer.
        if self.image_floats.is_interacting()
            || matches!(
                self.press,
                Some(
                    Press::Header(_)
                        | Press::Resize(_)
                        | Press::Scrollbar { .. }
                        | Press::SubagentMove { .. }
                        | Press::SubagentScroll { .. }
                )
            )
        {
            self.cancel_drag();
            return;
        }
        let action = canvas::hit_at(&self.hits, point).map(|h| h.action.clone());
        // Any press outside the prompt field takes the keyboard back from it.
        if !matches!(
            action,
            Some(UiAction::AgentSession(
                agent_session_float::CardAction::FocusPrompt(_)
            ))
        ) {
            self.agent_cards.blur();
        }
        let over_scrollbar = matches!(action, Some(UiAction::PaneScrollbar(_))) && !self.modal();
        let over_float = matches!(
            action,
            Some(
                UiAction::SubagentCard { .. }
                    | UiAction::SubagentDrag(_)
                    | UiAction::SubagentScrollbar { .. }
                    | UiAction::DismissSubagent(_)
                    | UiAction::CancelSubagent(_)
                    | UiAction::SubagentPage { .. }
                    | UiAction::SubagentExpand(_)
                    | UiAction::AgentSession(_)
            )
        );
        // Scrollbars own their right gutter, even beside a snapped divider.
        if button == 0
            && !over_scrollbar
            && !over_float
            && let Some(edge) = self.resize_edge(point)
        {
            self.requests.push(WindowRequest::DragResize(edge));
            // The OS move/resize loop takes the pointer and swallows the release.
            self.press = None;
            self.pointer.pressed = false;
            return;
        }
        if button == 0
            && !over_scrollbar
            && !over_float
            && let Some(boundary) =
                self.pane_resize
                    .hit(&self.app.state, self.resize_blocked(), point)
        {
            self.press = self.pane_resize.begin(boundary, point).map(Press::Resize);
            self.set_cursor(boundary.cursor());
            return;
        }
        self.pane_resize.cancel();
        if button == 1 && !self.modal() {
            let target = match action {
                Some(UiAction::PaneBody(id))
                    if !self.shift
                        && self.app.pane(id).is_some_and(|(_, pane)| {
                            pane.modes.mouse_protocol
                                != crate::desktop_protocol::MouseProtocol::None
                        })
                        && !self.app.selection.as_ref().is_some_and(|selection| {
                            selection.pane_id == id && !selection.is_empty()
                        }) =>
                {
                    None
                }
                Some(
                    UiAction::PaneBody(id) | UiAction::FocusPane(id) | UiAction::ClosePane(id),
                ) => Some(ContextTarget::Pane(id)),
                Some(UiAction::FocusAgent { pane_id, .. }) => Some(ContextTarget::Pane(pane_id)),
                Some(
                    UiAction::SwitchTab(id)
                    | UiAction::CloseTab(id)
                    | UiAction::ToggleNode(NodeKey::Tab(id)),
                ) => Some(ContextTarget::Tab(id)),
                None => Some(ContextTarget::Workspace),
                Some(UiAction::CloseMenu) => {
                    self.menu = None;
                    self.press = None;
                    return;
                }
                _ => None,
            };
            if let Some(target) = target {
                self.toggle_menu(MenuKind::Context { target, at: point });
                let enabled: Vec<bool> = self
                    .current_menu_items()
                    .iter()
                    .map(|item| item.enabled)
                    .collect();
                if let Some(first) = frame::edge_selection(&enabled, false) {
                    self.set_menu_selection(first);
                }
                self.press = None;
                return;
            }
        }
        self.press = match action {
            Some(UiAction::SubagentDrag(key)) if button == 0 && !self.modal() => {
                let rect = canvas::hit_at(&self.hits, point).unwrap().rect;
                let hub = self.app.state.active_hub.clone();
                self.floats.move_card(&hub, &key, (rect[0], rect[1]));
                self.set_cursor(CursorIcon::Grabbing);
                Some(Press::SubagentMove {
                    hub,
                    key,
                    grab: (point.0 - rect[0], point.1 - rect[1]),
                })
            }
            Some(UiAction::SubagentScrollbar {
                key,
                rows,
                max,
                offset,
                ..
            }) if button == 0 && !self.modal() => {
                let track = canvas::hit_at(&self.hits, point).unwrap().rect;
                let bar = terminal::Scrollbar::new(track, rows as u16, max as u32, offset as u32);
                let grab = if canvas::contains(bar.thumb, point) {
                    point.1 - bar.thumb[1]
                } else {
                    bar.thumb[3] / 2.0
                };
                let hub = self.app.state.active_hub.clone();
                self.floats
                    .scroll_to(&hub, &key, bar.offset_at(point.1, grab) as usize);
                Some(Press::SubagentScroll {
                    hub,
                    key,
                    bar,
                    grab,
                })
            }
            Some(UiAction::PaneScrollbar(pane_id)) if button == 0 && !self.modal() => {
                let track = canvas::hit_at(&self.hits, point).unwrap().rect;
                let Some((target, pane)) = self.app.pane(pane_id) else {
                    return;
                };
                if pane.modes.alternate_screen || pane.history.available_rows == 0 {
                    return;
                }
                let offset = self.app.history_offset(pane_id);
                let bar =
                    terminal::Scrollbar::new(track, pane.rows, pane.history.available_rows, offset);
                if canvas::contains(bar.thumb, point) {
                    Some(Press::Scrollbar {
                        target,
                        bar,
                        grab: point.1 - bar.thumb[1],
                    })
                } else {
                    let page = u32::from(pane.rows);
                    let next = if point.1 < bar.thumb[1] {
                        offset.saturating_add(page)
                    } else {
                        offset.saturating_sub(page)
                    };
                    self.app.scroll_to(pane_id, next);
                    None
                }
            }
            Some(UiAction::PaneBody(pane_id)) if !self.modal() => {
                self.pane_press(pane_id, point, name);
                Some(Press::Pane(pane_id, name))
            }
            Some(UiAction::FocusPane(pane_id)) if !self.modal() => {
                self.focus_pane(pane_id);
                (button == 0).then(|| Press::Header(HeaderDrag::new(pane_id, point)))
            }
            // With native decorations the titlebar is not ours to drag: a press only dismisses
            // an open menu, as any click outside it does.
            Some(UiAction::TitleDrag) if !self.custom_caption() => {
                self.menu = None;
                None
            }
            // Only the press is recorded here; the window move starts once the pointer leaves
            // the threshold (see `caption_moved`), because the OS loop would eat the release.
            Some(UiAction::TitleDrag) if button == 0 => {
                self.menu = None;
                Some(Press::Caption(frame::TitlePress { origin: point }))
            }
            Some(UiAction::TitleDrag) if button == 1 => {
                self.requests.push(WindowRequest::ShowSystemMenu {
                    x: point.0,
                    y: point.1,
                });
                None
            }
            // Middle click on a tab closes it, like the tab's ×.
            Some(UiAction::SwitchTab(tab_id)) if button == 2 => {
                self.run_action(UiAction::CloseTab(tab_id));
                None
            }
            Some(action) if button == 0 => Some(Press::Chrome(action)),
            _ => None,
        };
    }

    /// A titlebar press becomes a window move once the pointer leaves the threshold. The OS
    /// move loop swallows the release, so the press is dropped at that point; a press whose
    /// button is already up never starts a move.
    pub(super) fn caption_moved(&mut self, press: frame::TitlePress, point: (f32, f32)) {
        if !self.pointer.pressed {
            self.press = None;
        } else if frame::exceeds_threshold(press.origin, point) {
            self.press = None;
            self.pointer.pressed = false;
            self.requests.push(WindowRequest::DragMove);
        }
    }

    pub(super) fn pointer_moved(&mut self, point: (f32, f32)) -> bool {
        let before = self.hovered();
        self.pointer.pos = Some(point);
        if self.image_floats.is_interacting() {
            if self.modal() {
                self.image_floats.pointer_up();
            } else {
                self.image_floats.pointer_move(point);
                self.sync_cursor(point);
                return true;
            }
        }
        if let Some(Press::SubagentMove { hub, key, grab }) = &self.press {
            if self.modal() || self.app.state.active_hub != *hub {
                self.cancel_drag();
            } else {
                self.floats
                    .move_card(hub, key, (point.0 - grab.0, point.1 - grab.1));
                self.set_cursor(CursorIcon::Grabbing);
            }
            return true;
        }
        if let Some(Press::SubagentScroll {
            hub,
            key,
            bar,
            grab,
        }) = &self.press
        {
            if self.modal() || self.app.state.active_hub != *hub {
                self.cancel_drag();
            } else {
                self.floats
                    .scroll_to(hub, key, bar.offset_at(point.1, *grab) as usize);
            }
            return true;
        }
        if let Some(Press::Scrollbar { target, bar, grab }) = &self.press {
            if self.modal()
                || !self
                    .app
                    .pane(target.pane_id)
                    .is_some_and(|(current, _)| current == *target)
            {
                return self.cancel_drag();
            }
            let offset = bar.offset_at(point.1, *grab);
            let changed = self.app.scroll_to(target.pane_id, offset);
            // The scrollbar still needs to repaint when the pointer crosses its track.
            return changed || before != self.hovered();
        }
        if let Some(Press::Caption(press)) = self.press {
            self.caption_moved(press, point);
        }
        if matches!(self.press, Some(Press::Resize(_))) {
            let blocked = self.resize_blocked();
            if let Some(Press::Resize(mut drag)) = self.press.take() {
                if !drag.valid(&self.app.state, blocked) {
                    self.pane_resize.cancel();
                    self.pointer.pressed = false;
                    self.set_cursor(CursorIcon::Default);
                    return true;
                }
                if let Some(action) = drag.moved(point, Instant::now()) {
                    self.app.send(action);
                    // Only a delivered newer motion supersedes an older final position.
                    if self.app.local_notice.is_none() {
                        self.pane_resize.clear_pending();
                    }
                }
                self.set_cursor(drag.boundary.cursor());
                self.press = Some(Press::Resize(drag));
            }
            return false; // Daemon frames drive painting; no speculative local layout.
        }
        if let Some(Press::Header(drag)) = &mut self.press {
            let over = pane_under(&self.hits, point);
            let changed = drag.moved(point, over);
            let icon = if drag.live() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Default
            };
            self.set_cursor(icon);
            return changed;
        }
        // Hovering a menu row selects it, as the keyboard would.
        if let Some(open) = self.menu
            && let Some(UiAction::SelectMenuItem(index)) =
                canvas::hit_at(&self.hits, point).map(|h| h.action.clone())
            && open.selected != index
        {
            self.set_menu_selection(index);
            return true;
        }
        self.sync_cursor(point);
        if let Some(Press::Pane(pane_id, _)) = self.press
            && let Some((row, col)) = self.cell_at(pane_id, point)
            && self.app.pointer_move(pane_id, row, col)
        {
            return true;
        }
        if self.press.is_none()
            && !self.modal()
            && let Some(UiAction::PaneBody(pane_id)) =
                canvas::hit_at(&self.hits, point).map(|h| h.action.clone())
            && let Some((row, col)) = self.cell_at(pane_id, point)
        {
            self.app.pointer_hover(pane_id, row, col);
        }
        before != self.hovered()
    }

    /// I-beam over a terminal grid (selection works there), arrow elsewhere.
    pub(super) fn sync_cursor(&mut self, point: (f32, f32)) {
        if !self.modal()
            && let Some(kind) = self.image_floats.cursor_at(point)
        {
            self.set_cursor(match kind {
                image_float::CursorKind::Grab | image_float::CursorKind::Pan => CursorIcon::Grab,
                image_float::CursorKind::Grabbing => CursorIcon::Grabbing,
                image_float::CursorKind::Resize => CursorIcon::ResizeNwSe,
            });
            return;
        }
        if !self.modal() {
            match canvas::hit_at(&self.hits, point).map(|h| &h.action) {
                Some(UiAction::SubagentDrag(_)) => {
                    self.set_cursor(CursorIcon::Grab);
                    return;
                }
                Some(UiAction::AgentSession(agent_session_float::CardAction::FocusPrompt(_))) => {
                    self.set_cursor(CursorIcon::Text);
                    return;
                }
                Some(UiAction::AgentSession(_)) => {
                    self.set_cursor(CursorIcon::Default);
                    return;
                }
                Some(
                    UiAction::SubagentCard { .. }
                    | UiAction::SubagentScrollbar { .. }
                    | UiAction::DismissSubagent(_)
                    | UiAction::CancelSubagent(_)
                    | UiAction::SubagentPage { .. }
                    | UiAction::SubagentExpand(_),
                ) => {
                    self.set_cursor(CursorIcon::Default);
                    return;
                }
                _ => {}
            }
        }
        if !self.modal()
            && matches!(
                canvas::hit_at(&self.hits, point).map(|h| &h.action),
                Some(UiAction::PaneScrollbar(_))
            )
        {
            self.set_cursor(CursorIcon::Default);
            return;
        }
        if let Some(edge) = self.resize_edge(point) {
            self.set_cursor(frame::edge_cursor(edge));
            return;
        }
        if let Some(boundary) = self
            .pane_resize
            .hit(&self.app.state, self.resize_blocked(), point)
        {
            self.set_cursor(boundary.cursor());
            return;
        }
        let over_grid = !self.modal()
            && self
                .bodies
                .iter()
                .any(|(_, body)| canvas::contains(*body, point));
        let icon = if over_grid {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        };
        self.set_cursor(icon);
    }

    pub(super) fn set_cursor(&mut self, icon: CursorIcon) {
        if self.cursor != icon {
            self.cursor = icon;
            self.requests.push(WindowRequest::SetCursor(icon));
        }
    }

    pub(super) fn hovered(&self) -> Option<usize> {
        let p = self.pointer.pos?;
        self.hits.iter().rposition(|h| canvas::contains(h.rect, p))
    }

    /// Whole terminal lines for a wheel delta in logical pixels. A 32 px notch is 3 lines;
    /// smaller deltas (precision touchpads) accumulate in `wheel_carry` until a whole line.
    pub(super) fn wheel_lines(&mut self, delta_y: f32) -> i32 {
        if !delta_y.is_finite() {
            return 0;
        }
        if self.wheel_carry != 0.0 && (self.wheel_carry < 0.0) != (delta_y < 0.0) {
            self.wheel_carry = 0.0;
        }
        let exact = self.wheel_carry + delta_y / 32.0 * 3.0;
        let lines = exact.trunc();
        self.wheel_carry = exact - lines;
        lines as i32
    }

    /// `delta_y` is in logical pixels for both line and pixel wheels (a line is 32 px).
    pub(super) fn scroll(&mut self, point: (f32, f32), delta_y: f32) -> bool {
        if delta_y == 0.0 {
            return false;
        }
        if self.modal() {
            return super::super::dialogs::scroll_lan(
                &mut self.dialog,
                self.size.1,
                delta_y,
                self.app.zh,
            );
        }
        if let Some(changed) = self.image_floats.wheel(point, delta_y) {
            return changed;
        }
        match canvas::hit_at(&self.hits, point).map(|h| h.action.clone()) {
            Some(UiAction::PaneBody(pane_id)) => {
                let lines = self.wheel_lines(delta_y);
                if lines != 0 {
                    self.app.scroll(pane_id, lines);
                }
                return false;
            }
            Some(UiAction::PaneScrollbar(pane_id)) => {
                let lines = self.wheel_lines(delta_y);
                if lines == 0 {
                    return false;
                }
                let current = self.app.history_offset(pane_id);
                let next = current.saturating_add_signed(lines);
                return self.app.scroll_to(pane_id, next);
            }
            Some(UiAction::SubagentCard { key, rows, columns })
            | Some(UiAction::SubagentScrollbar {
                key, rows, columns, ..
            }) => {
                let delta = self.wheel_lines(delta_y);
                if delta == 0 {
                    return false;
                }
                return self.floats.scroll_content(
                    &self.app.state.active_hub,
                    &key,
                    rows,
                    columns,
                    delta,
                );
            }
            Some(UiAction::AgentSession(agent_session_float::CardAction::Body {
                session,
                rows,
                columns,
            })) => {
                let delta = self.wheel_lines(delta_y);
                return delta != 0 && self.agent_cards.scroll(&session, rows, columns, delta);
            }
            Some(UiAction::AgentSession(_)) => return false,
            Some(UiAction::SubagentDrag(_)) => return false,
            Some(UiAction::ImagePreviewCard { .. }) => {
                return false;
            }
            _ => {}
        }
        let Some(m) = self.sidebar else {
            return false;
        };
        let (offset, max) = if canvas::contains(m.tree, point) {
            (&mut self.tree_scroll, m.tree_max())
        } else if canvas::contains(m.recent, point) {
            (&mut self.recent_scroll, m.recent_max())
        } else if canvas::contains(m.agents, point) {
            (&mut self.agent_scroll, m.agent_max())
        } else {
            return false;
        };
        let next = (*offset - delta_y).clamp(0.0, max);
        let changed = next != *offset;
        *offset = next;
        changed
    }
}
