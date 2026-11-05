//! Central pane area: terminal grid painting, pane input and copy mode.

use crate::desktop_protocol::{self as grid, GridFrame, GridTarget, KeyModifiers, TerminalKey};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use super::{
    ConnectionState, Desktop, GuiAction, Selection, agent_status, grid_color, label, modifiers,
};

const PANE_HEADER_HEIGHT: f32 = 46.0;

fn app_mouse_enabled(mode: grid::MouseProtocol, shift: bool) -> bool {
    mode != grid::MouseProtocol::None && !shift
}

impl Desktop {
    pub(super) fn follow_active_terminal(
        &mut self,
        ctx: &egui::Context,
        previous: Option<(String, u64)>,
    ) {
        let Some((epoch, old_pane)) = previous else {
            return;
        };
        let Some(frame) = &self.state.frame else {
            return;
        };
        let Some(new_pane) = frame.active_pane else {
            return;
        };
        if frame.daemon_epoch == epoch
            && new_pane != old_pane
            && self.terminal_focus
            && self.composition.is_none()
            && !self.capture()
            && ctx.memory(|m| m.has_focus(egui::Id::new(("terminal", old_pane))))
        {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(("terminal", new_pane))));
        }
    }

    fn copy_selected(&mut self, ctx: &egui::Context, frame: &GridFrame) -> bool {
        let text = self.selection.as_ref().and_then(|selection| {
            frame
                .panes
                .iter()
                .find(|p| {
                    p.pane_id == selection.target.pane_id
                        && p.grid_epoch == selection.target.grid_epoch
                        && p.revision == selection.revision
                        && p.history.epoch == selection.history_epoch
                        && *self.history.get(&p.pane_id).unwrap_or(&0) == selection.history_offset
                })
                .and_then(|pane| grid::selection_text(pane, selection.start, selection.end).ok())
        });
        if let Some(text) = text {
            ctx.copy_text(text.clone());
            if self.state.controls.is_some() {
                self.send(GuiAction::SetCopyBuffer { text });
            }
            true
        } else {
            false
        }
    }

    pub(super) fn copy_key(&mut self, ctx: &egui::Context, frame: &GridFrame, key: egui::Key) {
        let Some((target, mut cursor, mut anchor)) = self.copy_cursor.clone() else {
            return;
        };
        let Some(pane) = frame
            .panes
            .iter()
            .find(|p| p.pane_id == target.pane_id && p.grid_epoch == target.grid_epoch)
        else {
            self.copy_cursor = None;
            return;
        };
        match key {
            egui::Key::Escape => {
                self.copy_cursor = None;
                self.selection = None;
                return;
            }
            egui::Key::Space => anchor = Some(anchor.unwrap_or(cursor)),
            egui::Key::ArrowLeft => cursor.1 = cursor.1.saturating_sub(1),
            egui::Key::ArrowRight => {
                cursor.1 = cursor.1.saturating_add(1).min(pane.cols.saturating_sub(1))
            }
            egui::Key::ArrowUp => cursor.0 = cursor.0.saturating_sub(1),
            egui::Key::ArrowDown => {
                cursor.0 = cursor.0.saturating_add(1).min(pane.rows.saturating_sub(1))
            }
            egui::Key::Home => cursor.1 = 0,
            egui::Key::End => cursor.1 = pane.cols.saturating_sub(1),
            egui::Key::PageUp | egui::Key::PageDown if !pane.modes.alternate_screen => {
                let old = *self.history.get(&target.pane_id).unwrap_or(&0);
                let offset = if key == egui::Key::PageUp {
                    old.saturating_add(u32::from(pane.rows))
                        .min(pane.history.available_rows)
                } else {
                    old.saturating_sub(u32::from(pane.rows))
                };
                if old != offset {
                    self.history.insert(target.pane_id, offset);
                    self.selection = None;
                    anchor = None;
                    self.send(GuiAction::History {
                        target: target.clone(),
                        offset,
                    });
                }
            }
            egui::Key::Enter => {
                if self.copy_selected(ctx, frame) {
                    self.copy_cursor = None;
                } else {
                    self.error = Some(
                        label(
                            self.language,
                            "Press Space to start a selection",
                            "按空白鍵開始選取",
                        )
                        .into(),
                    );
                }
                return;
            }
            _ => {}
        }
        if let Some(start) = anchor {
            self.selection = Some(Selection {
                target: target.clone(),
                revision: pane.revision,
                history_epoch: pane.history.epoch,
                history_offset: *self.history.get(&target.pane_id).unwrap_or(&0),
                start,
                end: cursor,
            });
        }
        self.copy_cursor = Some((target, cursor, anchor));
    }

    pub(super) fn terminal(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(frame) = self.state.frame.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(label(
                    self.language,
                    "Terminal unavailable — waiting for a compatible private daemon",
                    "終端機無法使用，正在等待相容的私人服務",
                ));
            });
            return;
        };
        let (canvas, _, text, accent) = self.colors();
        let surface = ui.available_rect_before_wrap();
        ui.painter().rect_filled(surface, 0.0, canvas);
        let ppp = ctx.pixels_per_point().max(0.01);
        let inner = surface.shrink(8.0);
        let mut area = Rect::from_min_max(
            Pos2::new(
                (inner.left() * ppp).ceil() / ppp,
                (inner.top() * ppp).ceil() / ppp,
            ),
            Pos2::new(
                (inner.right() * ppp).floor() / ppp,
                (inner.bottom() * ppp).floor() / ppp,
            ),
        );
        let font = FontId::monospace(15.0);
        let cell_w = snap_cell_size(ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'M')), ppp);
        let cell_h = snap_cell_size(22.0, ppp);
        let (native_size, foreground) = ctx.input(|i| {
            (
                i.viewport().inner_rect.map(|r| r.size()),
                i.viewport().focused.unwrap_or(false) && !i.viewport().minimized.unwrap_or(false),
            )
        });
        let layouts: Vec<_> = frame
            .layouts
            .iter()
            .filter(|p| Some(p.tab_id) == frame.active_tab)
            .collect();
        let depths = pane_header_depths(&layouts);
        let compact = compact_panes(area.size(), &depths, cell_h);
        if compact {
            let marker = Rect::from_min_max(
                area.min,
                Pos2::new(area.right(), (area.top() + 20.0).min(area.bottom())),
            );
            ui.painter().with_clip_rect(marker).text(
                marker.left_top(),
                egui::Align2::LEFT_TOP,
                format!("[{}]", label(self.language, "Compact view", "精簡檢視")),
                FontId::monospace(11.5),
                text,
            );
            area.min.y = marker.bottom();
        }
        let header_rows = if compact {
            1
        } else {
            depths.iter().copied().max().unwrap_or(1)
        };
        let cols = (area.width() / cell_w).floor().clamp(1.0, 512.0) as u16;
        let rows = ((area.height() - header_rows as f32 * PANE_HEADER_HEIGHT) / cell_h)
            .floor()
            .clamp(1.0, 256.0) as u16;
        // Central area can change when a sidebar or status bar changes even if the
        // native window does not. Deduplicate while a resize frame is in flight.
        let resize_id = egui::Id::new("terminal-viewport-request");
        let resize_request = (
            frame.daemon_epoch.clone(),
            frame.active_workspace,
            cols,
            rows,
        );
        if frame.viewport.cols == cols && frame.viewport.rows == rows {
            ctx.data_mut(|data| data.remove::<(String, Option<u64>, u16, u16)>(resize_id));
        }
        let previous = ctx.data(|data| data.get_temp::<(String, Option<u64>, u16, u16)>(resize_id));
        if foreground
            && self.state.connection == ConnectionState::Connected
            && native_size.is_some()
            && (self.initial_resize_pending
                || frame.viewport.cols != cols
                || frame.viewport.rows != rows)
            && (self.initial_resize_pending || previous.as_ref() != Some(&resize_request))
        {
            let result = self.backend.send(GuiAction::Resize { cols, rows });
            self.initial_resize_pending = false;
            ctx.data_mut(|data| data.insert_temp(resize_id, resize_request));
            if let Err(error) = result {
                self.error = Some(error);
            }
        }
        let min_col = layouts.iter().map(|p| p.col).min().unwrap_or(0);
        let min_row = layouts.iter().map(|p| p.row).min().unwrap_or(0);
        let mut caret = None;
        let mut input_target = None;
        let mut restore_composition_focus = None;
        for (layout, depth) in layouts.into_iter().zip(depths) {
            if compact && Some(layout.pane_id) != frame.active_pane {
                continue;
            }
            let Some(pane) = frame.panes.iter().find(|p| p.pane_id == layout.pane_id) else {
                continue;
            };
            let slot = if compact {
                area
            } else {
                pane_slot(area, layout, min_col, min_row, depth, cell_w, cell_h)
            };
            let header = Rect::from_min_max(
                slot.min,
                Pos2::new(
                    slot.right(),
                    (slot.top() + PANE_HEADER_HEIGHT).min(slot.bottom()),
                ),
            );
            let pane_area = Rect::from_min_max(Pos2::new(slot.left(), header.bottom()), slot.max);
            if !header.is_positive() || !pane_area.is_positive() {
                continue;
            }
            let metadata = frame
                .pane_metadata
                .iter()
                .find(|m| m.pane_id == pane.pane_id);
            let state = metadata.map_or(grid::PaneState::Unknown, |m| m.state);
            let presentation = crate::semantic::Presentation::from(agent_status(state));
            let name = if self.privacy {
                label(self.language, "Agent", "代理")
            } else {
                metadata.and_then(|m| m.agent.as_deref()).unwrap_or(label(
                    self.language,
                    "Pane",
                    "窗格",
                ))
            };
            let tokens = self.tokens();
            let blocked = state == grid::PaneState::Blocked;
            let warning = label(
                self.language,
                "Go to pane only changes focus. No approval or command is sent.",
                "前往窗格只切換焦點，不會代您核准或執行命令。",
            );
            ui.painter()
                .rect_filled(header, 0.0, if blocked { tokens.bg3 } else { tokens.bg1 });
            if blocked {
                ui.painter().rect_stroke(
                    header,
                    0.0,
                    Stroke::new(2.0, ui.visuals().warn_fg_color),
                    egui::StrokeKind::Inside,
                );
            }
            let header_response = ui.interact(
                header,
                egui::Id::new(("pane-header", pane.pane_id)),
                Sense::CLICK,
            );
            let title = format!(
                "{} {}  p{}  {}",
                presentation.glyph(false),
                name,
                pane.pane_id,
                presentation.word(self.language)
            );
            header_response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, &title));
            let title_rect = Rect::from_min_max(
                header.min,
                Pos2::new(
                    if blocked && header.width() > 180.0 {
                        header.right() - 110.0
                    } else {
                        header.right()
                    },
                    (header.top() + 28.0).min(header.bottom()),
                ),
            );
            ui.painter()
                .with_clip_rect(title_rect.shrink2(Vec2::new(5.0, 0.0)))
                .text(
                    title_rect.left_center() + Vec2::new(6.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    &title,
                    FontId::proportional(13.0),
                    if blocked {
                        ui.visuals().warn_fg_color
                    } else {
                        tokens.text
                    },
                );
            if blocked {
                ui.painter()
                    .with_clip_rect(header.shrink2(Vec2::new(5.0, 0.0)))
                    .text(
                        Pos2::new(header.left() + 6.0, header.top() + 29.0),
                        egui::Align2::LEFT_TOP,
                        warning,
                        FontId::proportional(11.5),
                        tokens.text,
                    );
            }
            let mut go_button_rect = None;
            if blocked && header.width() > 180.0 {
                let button_rect = Rect::from_min_max(
                    Pos2::new(header.right() - 108.0, header.top()),
                    Pos2::new(header.right(), (header.top() + 28.0).min(header.bottom())),
                );
                go_button_rect = Some(button_rect);
                ui.scope_builder(egui::UiBuilder::new().max_rect(button_rect), |ui| {
                    let button = ui
                        .button(label(self.language, "Go to pane", "前往窗格"))
                        .on_hover_text(warning);
                    if button.gained_focus()
                        && let Some((target, _)) = &self.composition
                    {
                        restore_composition_focus = Some(target.pane_id);
                    }
                    if button.clicked() {
                        self.go_to_pane(pane.pane_id);
                    }
                });
            }
            if header_response.clicked()
                && !header_response
                    .interact_pointer_pos()
                    .is_some_and(|pos| go_button_rect.is_some_and(|rect| rect.contains(pos)))
            {
                self.go_to_pane(pane.pane_id);
                if let Some((target, _)) = &self.composition {
                    restore_composition_focus = Some(target.pane_id);
                }
            }
            let header_response = if blocked {
                header_response.on_hover_text(warning)
            } else {
                header_response
            };
            header_response.context_menu(|ui| {
                if ui
                    .button(label(self.language, "Copy pane ID", "複製窗格 ID"))
                    .clicked()
                {
                    ctx.copy_text(format!("p{}", pane.pane_id));
                    ui.close();
                }
                if ui
                    .button(label(
                        self.language,
                        "Copy CLI read command",
                        "複製 CLI 讀取命令",
                    ))
                    .clicked()
                {
                    ctx.copy_text(format!(
                        "crewdesk-cli pane read p{} --lines 80",
                        pane.pane_id
                    ));
                    ui.close();
                }
                if blocked {
                    ui.label(warning);
                    if ui
                        .button(label(self.language, "Go to pane", "前往窗格"))
                        .clicked()
                    {
                        self.go_to_pane(pane.pane_id);
                        ui.close();
                    }
                }
            });
            let response = ui.interact(
                pane_area,
                egui::Id::new(("terminal", pane.pane_id)),
                Sense::click_and_drag(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Other,
                    true,
                    format!(
                        "{} #{}",
                        label(self.language, "Terminal pane", "終端窗格"),
                        pane.pane_id
                    ),
                )
            });
            if response.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        response.id,
                        egui::EventFilter {
                            tab: true,
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: true,
                        },
                    )
                });
            }
            if response.gained_focus() && self.composition.is_none() {
                self.terminal_focus = true;
                if Some(pane.pane_id) != frame.active_pane {
                    self.send(GuiAction::FocusPane {
                        pane_id: pane.pane_id,
                    });
                }
            }
            let target = Self::target(&frame, pane);
            if Some(pane.pane_id) == frame.active_pane && response.has_focus() {
                input_target = Some(target.clone());
            }
            let shift = ctx.input(|i| i.modifiers.shift);
            let app_mouse = app_mouse_enabled(pane.modes.mouse_protocol, shift);
            let mut local_release = false;
            let scroll = if response.hovered() {
                ctx.input(|i| i.raw_scroll_delta.y)
            } else {
                0.0
            };
            if scroll != 0.0 && !app_mouse && !pane.modes.alternate_screen {
                let old = *self.history.get(&pane.pane_id).unwrap_or(&0);
                let delta = (scroll.abs() / 22.0).ceil().max(1.0) as u32;
                let offset = if scroll > 0.0 {
                    old.saturating_add(delta).min(pane.history.available_rows)
                } else {
                    old.saturating_sub(delta)
                };
                if old != offset {
                    self.selection = None;
                    self.history.insert(pane.pane_id, offset);
                    self.send(GuiAction::History {
                        target: target.clone(),
                        offset,
                    });
                }
            }
            let point_to_cell = |pos: Pos2| -> (u16, u16) {
                let row = ((pos.y - pane_area.top()) / cell_h).floor().max(0.0) as u16;
                let col = ((pos.x - pane_area.left()) / cell_w).floor().max(0.0) as u16;
                (
                    row.min(pane.rows.saturating_sub(1)),
                    col.min(pane.cols.saturating_sub(1)),
                )
            };
            if self.state.connection == ConnectionState::Connected
                && !self.capture()
                && self.composition.is_none()
            {
                for event in ctx.input(|i| i.events.clone()) {
                    match event {
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: mods,
                        } => {
                            let button = match button {
                                egui::PointerButton::Primary => Some(grid::PointerButton::Left),
                                egui::PointerButton::Secondary => Some(grid::PointerButton::Right),
                                egui::PointerButton::Middle => Some(grid::PointerButton::Middle),
                                _ => None,
                            };
                            if let Some(button) = button {
                                let captured = self
                                    .app_drag
                                    .as_ref()
                                    .is_some_and(|(t, b)| *t == target && *b == button);
                                if button == grid::PointerButton::Left
                                    && pressed
                                    && pane_area.contains(pos)
                                    && !app_mouse_enabled(pane.modes.mouse_protocol, mods.shift)
                                {
                                    self.local_drag = Some(target.clone());
                                }
                                if button == grid::PointerButton::Left
                                    && !pressed
                                    && self.local_drag.as_ref() == Some(&target)
                                {
                                    local_release = true;
                                }
                                if pressed
                                    && pane_area.contains(pos)
                                    && self.local_drag.is_none()
                                    && app_mouse_enabled(pane.modes.mouse_protocol, mods.shift)
                                {
                                    response.request_focus();
                                    self.terminal_focus = true;
                                    if Some(pane.pane_id) != frame.active_pane {
                                        self.send(GuiAction::FocusPane {
                                            pane_id: pane.pane_id,
                                        });
                                    }
                                    self.selection = None;
                                    self.app_drag = Some((target.clone(), button));
                                    let (row, col) = point_to_cell(pos);
                                    self.send(GuiAction::Pointer {
                                        target: target.clone(),
                                        row,
                                        col,
                                        button,
                                        kind: grid::PointerKind::Press,
                                        modifiers: modifiers(mods),
                                    });
                                } else if !pressed && captured {
                                    self.app_drag = None;
                                    if pane.modes.mouse_protocol != grid::MouseProtocol::Press {
                                        let (row, col) = point_to_cell(pos);
                                        self.send(GuiAction::Pointer {
                                            target: target.clone(),
                                            row,
                                            col,
                                            button,
                                            kind: grid::PointerKind::Release,
                                            modifiers: modifiers(mods),
                                        });
                                    }
                                }
                            }
                        }
                        egui::Event::PointerMoved(pos) => {
                            if let Some((drag_target, button)) = self.app_drag.clone() {
                                if drag_target == target
                                    && matches!(
                                        pane.modes.mouse_protocol,
                                        grid::MouseProtocol::ButtonMotion
                                            | grid::MouseProtocol::AnyMotion
                                    )
                                {
                                    let (row, col) = point_to_cell(pos);
                                    self.send(GuiAction::Pointer {
                                        target: target.clone(),
                                        row,
                                        col,
                                        button,
                                        kind: grid::PointerKind::Move,
                                        modifiers: modifiers(ctx.input(|i| i.modifiers)),
                                    });
                                }
                            } else if self.local_drag.is_none()
                                && pane_area.contains(pos)
                                && pane.modes.mouse_protocol == grid::MouseProtocol::AnyMotion
                                && !ctx.input(|i| i.modifiers.shift)
                            {
                                let (row, col) = point_to_cell(pos);
                                self.send(GuiAction::Pointer {
                                    target: target.clone(),
                                    row,
                                    col,
                                    button: grid::PointerButton::None,
                                    kind: grid::PointerKind::Move,
                                    modifiers: modifiers(ctx.input(|i| i.modifiers)),
                                });
                            }
                        }
                        egui::Event::MouseWheel {
                            delta,
                            modifiers: mods,
                            ..
                        } if response.hovered()
                            && delta.y != 0.0
                            && app_mouse_enabled(pane.modes.mouse_protocol, mods.shift) =>
                        {
                            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                                let (row, col) = point_to_cell(pos);
                                let button = if delta.y > 0.0 {
                                    grid::PointerButton::WheelUp
                                } else {
                                    grid::PointerButton::WheelDown
                                };
                                self.send(GuiAction::Pointer {
                                    target: target.clone(),
                                    row,
                                    col,
                                    button,
                                    kind: grid::PointerKind::Press,
                                    modifiers: modifiers(mods),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            if (!app_mouse || self.local_drag.as_ref() == Some(&target))
                && self.app_drag.is_none()
                && self.composition.is_none()
                && !self.capture()
                && (response.clicked() || response.drag_started())
            {
                response.request_focus();
                self.terminal_focus = true;
                if Some(pane.pane_id) != frame.active_pane {
                    self.send(GuiAction::FocusPane {
                        pane_id: pane.pane_id,
                    });
                }
                if response.clicked() {
                    self.selection = None;
                }
                if response.drag_started()
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    let p = point_to_cell(pos);
                    self.selection = Some(Selection {
                        target: target.clone(),
                        revision: pane.revision,
                        history_epoch: pane.history.epoch,
                        history_offset: *self.history.get(&pane.pane_id).unwrap_or(&0),
                        start: p,
                        end: p,
                    });
                }
            }
            if (!app_mouse || self.local_drag.as_ref() == Some(&target))
                && self.app_drag.is_none()
                && self.composition.is_none()
                && !self.capture()
                && response.dragged()
                && let (Some(pos), Some(selection)) =
                    (response.interact_pointer_pos(), self.selection.as_mut())
                && selection.target == target
            {
                selection.end = point_to_cell(pos);
            }
            if local_release {
                self.local_drag = None;
            }
            let painter = ui.painter().with_clip_rect(pane_area);
            for row in &pane.row_data {
                for (col, cell) in row.cells.iter().enumerate() {
                    let rect = Rect::from_min_size(
                        pane_area.min + Vec2::new(col as f32 * cell_w, row.row as f32 * cell_h),
                        Vec2::new(cell_w, cell_h),
                    );
                    if !rect.intersects(pane_area) {
                        continue;
                    }
                    let mut bg = if cell.attrs.inverse {
                        grid_color(cell.fg, text)
                    } else {
                        grid_color(cell.bg, canvas)
                    };
                    if self.selection.as_ref().is_some_and(|s| {
                        s.target == target
                            && s.revision == pane.revision
                            && (row.row, col as u16) >= s.start.min(s.end)
                            && (row.row, col as u16) <= s.start.max(s.end)
                    }) {
                        bg = accent;
                    }
                    painter.rect_filled(rect, 0.0, bg);
                }
            }
            // Paint glyphs after all backgrounds so a wide glyph is not covered by its continuation.
            for row in &pane.row_data {
                for (col, cell) in row.cells.iter().enumerate() {
                    let rect = Rect::from_min_size(
                        pane_area.min + Vec2::new(col as f32 * cell_w, row.row as f32 * cell_h),
                        Vec2::new(cell_w, cell_h),
                    );
                    if !rect.intersects(pane_area) {
                        continue;
                    }
                    let mut fg = grid_color(cell.fg, text);
                    let mut bg = grid_color(cell.bg, canvas);
                    if cell.attrs.inverse {
                        std::mem::swap(&mut fg, &mut bg);
                    }
                    if cell.attrs.dim {
                        fg = Color32::from_rgb(
                            ((fg.r() as u16 + bg.r() as u16) / 2) as u8,
                            ((fg.g() as u16 + bg.g() as u16) / 2) as u8,
                            ((fg.b() as u16 + bg.b() as u16) / 2) as u8,
                        );
                    }
                    if self.selection.as_ref().is_some_and(|s| {
                        s.target == target
                            && s.revision == pane.revision
                            && (row.row, col as u16) >= s.start.min(s.end)
                            && (row.row, col as u16) <= s.start.max(s.end)
                    }) {
                        fg = accent_text(accent);
                    }
                    if cell.width > 0 && !cell.text.is_empty() {
                        let mut chars = cell.text.chars();
                        let procedural = cell.width == 1
                            && chars.next().is_some_and(|ch| {
                                chars.next().is_none()
                                    && crate::desktop_glyphs::paint_terminal_glyph(
                                        &painter, rect, ch, fg,
                                    )
                            });
                        if procedural {
                            if cell.attrs.underline {
                                painter.hline(
                                    rect.x_range(),
                                    rect.bottom() - 1.0 / ppp,
                                    Stroke::new(1.0 / ppp, fg),
                                );
                            }
                            continue;
                        }
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            &cell.text,
                            0.0,
                            egui::TextFormat {
                                font_id: font.clone(),
                                color: fg,
                                italics: cell.attrs.italic,
                                underline: if cell.attrs.underline {
                                    Stroke::new(1.0, fg)
                                } else {
                                    Stroke::NONE
                                },
                                ..Default::default()
                            },
                        );
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        painter.galley(rect.min, galley.clone(), fg);
                        if cell.attrs.bold {
                            painter.galley(rect.min + Vec2::new(0.5, 0.0), galley, fg);
                        }
                    }
                }
            }
            if Some(pane.pane_id) != frame.active_pane {
                painter.rect_filled(
                    pane_area,
                    0.0,
                    Color32::from_rgba_unmultiplied(canvas.r(), canvas.g(), canvas.b(), 89),
                );
            }
            let caret_target = self
                .composition
                .as_ref()
                .map(|c| c.0.pane_id)
                .or(frame.active_pane);
            if let Some((copy_target, (row, col), _)) = &self.copy_cursor
                && *copy_target == target
            {
                let pos = pane_area.min + Vec2::new(*col as f32 * cell_w, *row as f32 * cell_h);
                painter.rect_stroke(
                    Rect::from_min_size(pos, Vec2::new(cell_w, cell_h)),
                    0.0,
                    Stroke::new(2.0, accent),
                    egui::StrokeKind::Inside,
                );
            }
            if pane.cursor.visible {
                let col = pane.cursor.col.min(pane.cols.saturating_sub(1));
                let cursor_row = pane.row_data.iter().find(|row| row.row == pane.cursor.row);
                let lead_col = cursor_row.map_or(col, |row| cursor_lead(row, col));
                let cursor_cell = cursor_row.and_then(|row| row.cells.get(lead_col as usize));
                let width = if cursor_cell.is_some_and(|cell| cell.width == 2) {
                    2.0
                } else {
                    1.0
                };
                let pos = pane_area.min
                    + Vec2::new(lead_col as f32 * cell_w, pane.cursor.row as f32 * cell_h);
                let rect = Rect::from_min_size(pos, Vec2::new(cell_w * width, cell_h));
                let focused = response.has_focus() && Some(pane.pane_id) == frame.active_pane;
                if self
                    .composition
                    .as_ref()
                    .is_some_and(|(target, _)| target.pane_id == pane.pane_id)
                {
                    painter.vline(
                        rect.left(),
                        rect.y_range(),
                        Stroke::new((2.0 * ppp).round() / ppp, accent),
                    );
                } else if focused {
                    painter.rect_filled(rect, 0.0, accent);
                    if let Some(cell) = cursor_cell {
                        let ink = accent_text(accent);
                        if cell.width == 1
                            && cell.text.chars().count() == 1
                            && crate::desktop_glyphs::paint_terminal_glyph(
                                &painter,
                                rect,
                                cell.text.chars().next().unwrap(),
                                ink,
                            )
                        {
                            if cell.attrs.underline {
                                painter.hline(
                                    rect.x_range(),
                                    rect.bottom() - 1.0 / ppp,
                                    Stroke::new(1.0 / ppp, ink),
                                );
                            }
                        } else if !cell.text.is_empty() {
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &cell.text,
                                0.0,
                                egui::TextFormat {
                                    font_id: font.clone(),
                                    color: ink,
                                    italics: cell.attrs.italic,
                                    underline: if cell.attrs.underline {
                                        Stroke::new(1.0 / ppp, ink)
                                    } else {
                                        Stroke::NONE
                                    },
                                    ..Default::default()
                                },
                            );
                            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                            painter.galley(rect.min, galley.clone(), ink);
                            if cell.attrs.bold {
                                painter.galley(rect.min + Vec2::new(0.5, 0.0), galley, ink);
                            }
                        }
                    }
                } else {
                    painter.rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(1.0 / ppp, accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if Some(pane.pane_id) == caret_target {
                    caret = Some((target.clone(), rect, pane_area));
                }
            }
            if response.has_focus() {
                // Keep the focus outline outside cell pixels; an inside stroke covers
                // the first row's glyph tops and the first column's glyph edges.
                ui.painter().rect_stroke(
                    pane_area.expand(2.0),
                    0.0,
                    Stroke::new(1.0 / ppp, accent),
                    egui::StrokeKind::Inside,
                );
            }
        }
        // Terminal interaction can surrender focus for an outside click. Restore
        // an IME target only after all pane interactions have seen that click.
        if let Some(pane_id) = restore_composition_focus {
            ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("terminal", pane_id))));
        }
        let focus_target = self
            .composition
            .as_ref()
            .map(|c| c.0.pane_id)
            .or(frame.active_pane);
        let active_has_focus = focus_target
            .is_some_and(|id| ctx.memory(|m| m.has_focus(egui::Id::new(("terminal", id)))));
        if self.composition.is_some()
            && caret
                .as_ref()
                .is_none_or(|(_, rect, area)| !rect.intersects(*area))
        {
            self.cancel_composition();
        }
        if self.terminal_focus
            && active_has_focus
            && !self.capture()
            && self.state.connection == ConnectionState::Connected
            && let Some(target) = input_target
        {
            let visible_caret = caret.filter(|(caret_target, rect, area)| {
                *caret_target == target && rect.intersects(*area)
            });
            if let Some((_, rect, _)) = &visible_caret {
                if !self.ime_suppressed {
                    ctx.output_mut(|o| {
                        o.ime = Some(egui::output::IMEOutput {
                            rect: Rect::from_min_size(rect.min, Vec2::new(1.0, rect.height())),
                            cursor_rect: Rect::from_min_size(
                                rect.min,
                                Vec2::new(1.0, rect.height()),
                            ),
                        })
                    });
                }
                if let Some((composition_target, preedit)) = &self.composition
                    && composition_target == &target
                {
                    ui.painter().text(
                        rect.min,
                        egui::Align2::LEFT_TOP,
                        preedit,
                        font.clone(),
                        text,
                    );
                }
            }
            self.input(ctx, &frame, target, visible_caret.is_some());
        }
    }

    pub(super) fn input(
        &mut self,
        ctx: &egui::Context,
        frame: &GridFrame,
        target: GridTarget,
        ime_available: bool,
    ) {
        if self
            .prefix_target
            .as_ref()
            .is_some_and(|pending| *pending != target)
        {
            self.prefix_pending = false;
            self.prefix_target = None;
            self.error = Some(
                label(
                    self.language,
                    "Prefix cancelled because the active pane changed",
                    "作用中窗格已變更，前綴鍵已取消",
                )
                .into(),
            );
        }
        let events = ctx.input(|i| i.events.clone());
        let clipboard_shortcut = events
            .iter()
            .any(|e| matches!(e, egui::Event::Copy | egui::Event::Paste(_)));
        let commits: Vec<_> = events
            .iter()
            .filter_map(|e| {
                if let egui::Event::Ime(egui::ImeEvent::Commit(text)) = e {
                    Some(text.clone())
                } else {
                    None
                }
            })
            .collect();
        for event in events {
            // A prompt or overlay opened during this frame owns the rest of the
            // keyboard input; nothing else may reach the terminal.
            if self.rename.is_some() || self.list_keys {
                break;
            }
            if self.copy_cursor.is_some() && matches!(event, egui::Event::Ime(_)) {
                continue;
            }
            if self.ime_suppressed && matches!(event, egui::Event::Ime(_)) {
                continue;
            }
            match event {
                egui::Event::Ime(egui::ImeEvent::Enabled) => {}
                egui::Event::Ime(egui::ImeEvent::Preedit(text)) if ime_available => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    if self.composition.is_none() {
                        self.send(GuiAction::Composition {
                            target: target.clone(),
                            active: true,
                        });
                        self.composition = Some((target.clone(), String::new()));
                    }
                    if let Some((_, s)) = &mut self.composition {
                        *s = text;
                    }
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text)) if ime_available => {
                    let dest = self
                        .composition
                        .take()
                        .map(|c| c.0)
                        .unwrap_or_else(|| target.clone());
                    if !text.is_empty() {
                        self.send(GuiAction::TextCommit {
                            target: dest.clone(),
                            text,
                        });
                    }
                    self.send(GuiAction::Composition {
                        target: dest,
                        active: false,
                    });
                }
                egui::Event::Ime(egui::ImeEvent::Disabled) => {
                    if let Some((dest, _)) = self.composition.take() {
                        self.send(GuiAction::Composition {
                            target: dest,
                            active: false,
                        });
                    }
                }
                egui::Event::Text(text) if self.copy_cursor.is_some() => {
                    let _ = text;
                }
                egui::Event::Text(text) if self.prefix_pending => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    if let Some(controls) = self.state.controls.clone() {
                        let name = if text == " " { "Space" } else { &text };
                        if name == controls.prefix {
                            self.send(GuiAction::TextCommit {
                                target: target.clone(),
                                text,
                            });
                        } else if let Some(control) = controls
                            .bindings
                            .iter()
                            .find(|b| b.key == name)
                            .map(|b| b.control.clone())
                        {
                            self.activate_control(ctx, &control);
                        } else {
                            self.error = Some(format!(
                                "{} {}: {}",
                                controls.prefix,
                                name,
                                label(self.language, "unbound", "未綁定")
                            ));
                        }
                    }
                }
                egui::Event::Text(text)
                    if self.composition.is_none()
                        && !commits.contains(&text)
                        && self.state.controls.as_ref().is_some_and(|c| {
                            c.prefix == text || (c.prefix == "Space" && text == " ")
                        }) =>
                {
                    self.prefix_pending = true;
                    self.prefix_target = Some(target.clone());
                }
                egui::Event::Text(text)
                    if self.composition.is_none()
                        && !text.is_empty()
                        && !commits.contains(&text) =>
                {
                    self.send(GuiAction::TextCommit {
                        target: target.clone(),
                        text,
                    })
                }
                egui::Event::Paste(_) if self.prefix_pending || self.copy_cursor.is_some() => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    self.error = Some(
                        label(
                            self.language,
                            "Paste unavailable in this mode",
                            "此模式無法貼上",
                        )
                        .into(),
                    );
                }
                egui::Event::Paste(text) => self.send(GuiAction::Paste {
                    target: target.clone(),
                    text,
                }),
                egui::Event::Copy if self.prefix_pending => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    self.error = Some(
                        label(
                            self.language,
                            "Unbound prefix sequence",
                            "未綁定的前綴鍵組合",
                        )
                        .into(),
                    );
                }
                egui::Event::Copy if self.copy_cursor.is_some() => {
                    if !self.copy_selected(ctx, frame) {
                        self.error = Some(
                            label(
                                self.language,
                                "Press Space to start a selection",
                                "按空白鍵開始選取",
                            )
                            .into(),
                        );
                    }
                }
                egui::Event::Copy => {
                    if !self.copy_selected(ctx, frame) {
                        self.send(GuiAction::Key {
                            target: target.clone(),
                            key: TerminalKey::Character('c'),
                            modifiers: KeyModifiers {
                                control: true,
                                ..Default::default()
                            },
                            repeat: false,
                        });
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if self.composition.is_none() => {
                    if !self.prefix_pending
                        && modifiers.ctrl
                        && modifiers.shift
                        && !modifiers.alt
                        && key == egui::Key::B
                    {
                        if let Some(id) = self.sidebar_toggle_id {
                            ctx.memory_mut(|memory| memory.request_focus(id));
                            self.terminal_focus = false;
                        }
                        continue;
                    }
                    if self
                        .copy_cursor
                        .as_ref()
                        .is_some_and(|(copy_target, _, _)| *copy_target != target)
                    {
                        self.copy_cursor = None;
                        self.selection = None;
                    }
                    if self.copy_cursor.is_some() {
                        self.copy_key(ctx, frame, key);
                        continue;
                    }
                    if let Some(controls) = self.state.controls.clone() {
                        let name = input_key_name(key, modifiers);
                        if self.prefix_pending {
                            if name.is_none() {
                                continue;
                            }
                            let name = name.unwrap();
                            self.prefix_target = None;
                            if name == controls.prefix {
                                self.prefix_pending = false;
                                if let Some(key) = terminal_key(key, modifiers) {
                                    self.send(GuiAction::Key {
                                        target: target.clone(),
                                        key,
                                        modifiers: self::modifiers(modifiers),
                                        repeat,
                                    });
                                }
                            } else if key == egui::Key::Escape {
                                self.prefix_pending = false;
                            } else {
                                self.prefix_pending = false;
                                let binding = controls
                                    .bindings
                                    .iter()
                                    .find(|b| b.key == name)
                                    .map(|b| b.control.clone());
                                let fallback = if self.toolbar_shown()
                                    && !modifiers.shift
                                    && !modifiers.ctrl
                                    && !modifiers.alt
                                    && !modifiers.mac_cmd
                                {
                                    function_number(key)
                                        .and_then(|n| controls.buttons.get(n - 1))
                                        .cloned()
                                } else {
                                    None
                                };
                                if let Some(control) = binding.or(fallback) {
                                    self.activate_control(ctx, &control);
                                } else {
                                    self.error = Some(format!(
                                        "{} {}: {}",
                                        controls.prefix,
                                        name,
                                        label(self.language, "unbound", "未綁定")
                                    ));
                                }
                            }
                            continue;
                        }
                        if name.as_deref() == Some(controls.prefix.as_str()) {
                            self.prefix_pending = true;
                            self.prefix_target = Some(target.clone());
                            continue;
                        }
                        if key == egui::Key::F1
                            && !modifiers.ctrl
                            && !modifiers.alt
                            && !modifiers.mac_cmd
                        {
                            self.set_toolbar_visible(!self.toolbar_shown());
                            continue;
                        }
                        if self.toolbar_shown()
                            && controls.toolbar_fkeys
                            && !modifiers.shift
                            && !modifiers.ctrl
                            && !modifiers.alt
                            && !modifiers.mac_cmd
                            && let Some(control) =
                                function_number(key).and_then(|n| controls.buttons.get(n - 1))
                        {
                            self.activate_control(ctx, control);
                            continue;
                        }
                    }
                    if self.state.controls.is_none()
                        && key == egui::Key::F1
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.mac_cmd
                    {
                        self.set_toolbar_visible(!self.toolbar_shown());
                        continue;
                    }
                    if clipboard_shortcut
                        && modifiers.command
                        && matches!(key, egui::Key::C | egui::Key::V)
                    {
                        continue;
                    }
                    if let Some(key) = terminal_key(key, modifiers) {
                        self.send(GuiAction::Key {
                            target: target.clone(),
                            key,
                            modifiers: KeyModifiers {
                                shift: modifiers.shift,
                                alt: modifiers.alt,
                                control: modifiers.ctrl,
                            },
                            repeat,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(self.tokens().bg0))
            .show(ctx, |ui| self.terminal(ui, ctx));
    }

    fn go_to_pane(&mut self, pane_id: u64) {
        if self.composition.is_some() {
            self.error = Some(
                label(
                    self.language,
                    "Finish or cancel composition before switching panes",
                    "切換窗格前請完成或取消輸入",
                )
                .into(),
            );
            return;
        }
        self.send(GuiAction::FocusPane { pane_id });
        self.terminal_focus = true;
        self.focus_after_pane = Some(pane_id);
    }
}

// A split tree can have several rows of panes. Reserve one header per row
// along the longest overlapping vertical path, without changing terminal cell sizes.
fn compact_panes(size: Vec2, depths: &[usize], cell_h: f32) -> bool {
    depths.len() > 1
        && (size.x < 646.0
            || size.y < 446.0
            || size.y
                < depths.iter().copied().max().unwrap_or(1) as f32 * (PANE_HEADER_HEIGHT + cell_h))
}

fn pane_header_depths(layouts: &[&grid::PaneRect]) -> Vec<usize> {
    let mut depths = vec![1; layouts.len()];
    let mut indices: Vec<usize> = (0..layouts.len()).collect();
    indices.sort_by_key(|&i| layouts[i].row);
    for &i in &indices {
        let pane = layouts[i];
        for &j in &indices {
            let above = layouts[j];
            if u32::from(above.row) + u32::from(above.rows) <= u32::from(pane.row)
                && u32::from(above.col) < u32::from(pane.col) + u32::from(pane.cols)
                && u32::from(pane.col) < u32::from(above.col) + u32::from(above.cols)
            {
                depths[i] = depths[i].max(depths[j] + 1);
            }
        }
    }
    depths
}

fn pane_slot(
    area: Rect,
    pane: &grid::PaneRect,
    min_col: u16,
    min_row: u16,
    depth: usize,
    cell_w: f32,
    cell_h: f32,
) -> Rect {
    Rect::from_min_size(
        area.min
            + Vec2::new(
                pane.col.saturating_sub(min_col) as f32 * cell_w,
                pane.row.saturating_sub(min_row) as f32 * cell_h
                    + (depth - 1) as f32 * PANE_HEADER_HEIGHT,
            ),
        Vec2::new(
            pane.cols as f32 * cell_w,
            pane.rows as f32 * cell_h + PANE_HEADER_HEIGHT,
        ),
    )
    .intersect(area)
}

fn accent_text(accent: Color32) -> Color32 {
    let linear = |value: u8| {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance =
        0.2126 * linear(accent.r()) + 0.7152 * linear(accent.g()) + 0.0722 * linear(accent.b());
    if luminance <= 0.18 {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn cursor_lead(row: &grid::GridRow, col: u16) -> u16 {
    if col > 0
        && row
            .cells
            .get(col as usize)
            .is_some_and(|cell| cell.width == 0)
        && row
            .cells
            .get((col - 1) as usize)
            .is_some_and(|cell| cell.width == 2)
    {
        col - 1
    } else {
        col
    }
}

fn snap_cell_size(value: f32, pixels_per_point: f32) -> f32 {
    (value * pixels_per_point).round().max(1.0) / pixels_per_point
}

fn function_number(key: egui::Key) -> Option<usize> {
    use egui::Key::*;
    Some(match key {
        F1 => 1,
        F2 => 2,
        F3 => 3,
        F4 => 4,
        F5 => 5,
        F6 => 6,
        F7 => 7,
        F8 => 8,
        F9 => 9,
        F10 => 10,
        F11 => 11,
        F12 => 12,
        _ => return None,
    })
}

fn input_key_name(key: egui::Key, mods: egui::Modifiers) -> Option<String> {
    // Printable unmodified characters arrive as Text, including keyboard-layout-dependent punctuation.
    if !mods.ctrl && !mods.alt && key.name().chars().count() == 1 {
        return None;
    }
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers as M};
    let code = match terminal_key(key, mods)? {
        TerminalKey::Character(c) => KeyCode::Char(c),
        TerminalKey::Enter => KeyCode::Enter,
        TerminalKey::Tab => KeyCode::Tab,
        TerminalKey::BackTab => KeyCode::BackTab,
        TerminalKey::Backspace => KeyCode::Backspace,
        TerminalKey::Escape => KeyCode::Esc,
        TerminalKey::Up => KeyCode::Up,
        TerminalKey::Down => KeyCode::Down,
        TerminalKey::Left => KeyCode::Left,
        TerminalKey::Right => KeyCode::Right,
        TerminalKey::Home => KeyCode::Home,
        TerminalKey::End => KeyCode::End,
        TerminalKey::Insert => KeyCode::Insert,
        TerminalKey::Delete => KeyCode::Delete,
        TerminalKey::PageUp => KeyCode::PageUp,
        TerminalKey::PageDown => KeyCode::PageDown,
        TerminalKey::Function(n) => KeyCode::F(n),
    };
    let mut m = M::empty();
    if mods.ctrl {
        m |= M::CONTROL;
    }
    if mods.alt {
        m |= M::ALT;
    }
    if mods.shift {
        m |= M::SHIFT;
    }
    crate::commands::key_name(&KeyEvent::new(code, m))
}

fn terminal_key(key: egui::Key, modifiers: egui::Modifiers) -> Option<TerminalKey> {
    use egui::Key as K;
    Some(match key {
        K::Enter => TerminalKey::Enter,
        K::Tab if modifiers.shift => TerminalKey::BackTab,
        K::Tab => TerminalKey::Tab,
        K::Backspace => TerminalKey::Backspace,
        K::Escape => TerminalKey::Escape,
        K::ArrowUp => TerminalKey::Up,
        K::ArrowDown => TerminalKey::Down,
        K::ArrowLeft => TerminalKey::Left,
        K::ArrowRight => TerminalKey::Right,
        K::Home => TerminalKey::Home,
        K::End => TerminalKey::End,
        K::Insert => TerminalKey::Insert,
        K::Delete => TerminalKey::Delete,
        K::PageUp => TerminalKey::PageUp,
        K::PageDown => TerminalKey::PageDown,
        K::F1 => TerminalKey::Function(1),
        K::F2 => TerminalKey::Function(2),
        K::F3 => TerminalKey::Function(3),
        K::F4 => TerminalKey::Function(4),
        K::F5 => TerminalKey::Function(5),
        K::F6 => TerminalKey::Function(6),
        K::F7 => TerminalKey::Function(7),
        K::F8 => TerminalKey::Function(8),
        K::F9 => TerminalKey::Function(9),
        K::F10 => TerminalKey::Function(10),
        K::F11 => TerminalKey::Function(11),
        K::F12 => TerminalKey::Function(12),
        _ if modifiers.ctrl || modifiers.alt => {
            let name = key.name();
            let mut chars = name.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            TerminalKey::Character(ch.to_ascii_lowercase())
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_marker_is_not_covered_by_the_pane_header() {
        let (mut app, _) = super::super::tests::app();
        let mut frame = super::super::tests::controls_frame();
        frame.layouts = vec![
            grid::PaneRect {
                pane_id: 7,
                tab_id: 1,
                row: 0,
                col: 0,
                rows: 10,
                cols: 20,
            },
            grid::PaneRect {
                pane_id: 8,
                tab_id: 1,
                row: 0,
                col: 20,
                rows: 10,
                cols: 20,
            },
        ];
        app.state.frame = Some(std::sync::Arc::new(frame));
        let ctx = egui::Context::default();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 400.0))),
                ..Default::default()
            },
            |ctx| app.central_panel(ctx),
        );
        let (index, marker) = output
            .shapes
            .iter()
            .enumerate()
            .find_map(|(i, shape)| {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.job.text.contains("Compact view")
                {
                    Some((i, shape))
                } else {
                    None
                }
            })
            .expect("compact marker was painted");
        assert!(
            output.shapes[index + 1..].iter().all(|shape| {
                if let egui::Shape::Rect(rect) = &shape.shape {
                    !rect
                        .rect
                        .intersect(shape.clip_rect)
                        .intersect(marker.clip_rect)
                        .is_positive()
                } else {
                    true
                }
            }),
            "a later rectangle covers the compact marker"
        );
    }

    #[test]
    fn pane_header_click_focuses_and_preserves_ime_guard() {
        let (mut app, actions) = super::super::tests::app();
        app.state.connection = ConnectionState::Connected;
        let mut frame = super::super::tests::controls_frame();
        frame.layouts = vec![grid::PaneRect {
            pane_id: 7,
            tab_id: 1,
            row: 0,
            col: 0,
            rows: 10,
            cols: 80,
        }];
        app.state.frame = Some(std::sync::Arc::new(frame));
        let ctx = egui::Context::default();
        let draw = |app: &mut Desktop, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.central_panel(ctx),
            );
        };
        draw(&mut app, vec![]);
        let pos = Pos2::new(30.0, 20.0);
        let click = |app: &mut Desktop| {
            for pressed in [true, false] {
                draw(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        click(&mut app);
        assert!(matches!(
            actions.lock().unwrap().as_slice(),
            [GuiAction::FocusPane { pane_id: 7 }]
        ));
        assert!(app.terminal_focus);
        assert_eq!(app.focus_after_pane, Some(7));
        app.focus_after_pane = None;
        let target = Desktop::target(
            app.state.frame.as_ref().unwrap(),
            &app.state.frame.as_ref().unwrap().panes[0],
        );
        app.composition = Some((target, "輸入".into()));
        let terminal_id = egui::Id::new(("terminal", 7_u64));
        ctx.memory_mut(|memory| memory.request_focus(terminal_id));
        click(&mut app);
        assert_eq!(actions.lock().unwrap().len(), 1);
        assert!(app.composition.is_some());
        assert!(ctx.memory(|memory| memory.has_focus(terminal_id)));
        assert!(
            app.error
                .as_deref()
                .is_some_and(|error| error.contains("composition"))
        );
    }

    #[test]
    fn failed_resize_is_not_retried_until_size_changes() {
        struct FailingResize(std::sync::Arc<std::sync::Mutex<Vec<(u16, u16)>>>);
        impl super::super::DesktopBackend for FailingResize {
            fn poll(&mut self) -> Option<super::super::GuiState> {
                None
            }
            fn send(&mut self, action: GuiAction) -> Result<(), String> {
                if let GuiAction::Resize { cols, rows } = action {
                    self.0.lock().unwrap().push((cols, rows));
                    Err("resize failed".into())
                } else {
                    Ok(())
                }
            }
        }
        let (mut app, _) = super::super::tests::app();
        let attempts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        app.backend = Box::new(FailingResize(attempts.clone()));
        app.state.connection = ConnectionState::Connected;
        app.state.frame = Some(std::sync::Arc::new(super::super::tests::controls_frame()));
        app.initial_resize_pending = true;
        let ctx = egui::Context::default();
        for width in [1000.0, 1000.0, 900.0] {
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0));
            let mut raw = egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            };
            let viewport = raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.inner_rect = Some(rect);
            viewport.focused = Some(true);
            let _ = ctx.run(raw, |ctx| app.central_panel(ctx));
        }
        let attempts = attempts.lock().unwrap();
        assert_eq!(attempts.len(), 2);
        assert_ne!(attempts[0], attempts[1]);
        assert_eq!(app.error.as_deref(), Some("resize failed"));
    }

    #[test]
    fn pane_header_budget_keeps_eight_stacked_panes_in_compact_mode() {
        assert!(compact_panes(
            Vec2::new(700.0, 500.0),
            &[1, 2, 3, 4, 5, 6, 7, 8],
            22.0
        ));
        assert!(!compact_panes(
            Vec2::new(700.0, 600.0),
            &[1, 2, 3, 4, 5, 6, 7, 8],
            22.0
        ));
    }

    #[test]
    fn pane_header_go_button_only_focuses_and_restores_terminal_keyboard_target() {
        let (mut app, actions) = super::super::tests::app();
        app.state.connection = ConnectionState::Connected;
        let mut frame = super::super::tests::controls_frame();
        frame.pane_metadata.push(grid::PaneMeta {
            pane_id: 7,
            title: "private title".into(),
            agent: Some("codex".into()),
            state: grid::PaneState::Blocked,
            autofocus: false,
        });
        frame.layouts = vec![grid::PaneRect {
            pane_id: 7,
            tab_id: 1,
            row: 0,
            col: 0,
            rows: 10,
            cols: 80,
        }];
        app.state.frame = Some(std::sync::Arc::new(frame));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let draw = |app: &mut Desktop, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.central_panel(ctx),
            )
        };
        let output = draw(&mut app, vec![]);
        let update = output.platform_output.accesskit_update.unwrap();
        let button = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Go to pane"))
            .expect("blocked action visible")
            .1
            .bounds()
            .unwrap();
        let pos = Pos2::new(
            ((button.x0 + button.x1) / 2.0) as f32,
            ((button.y0 + button.y1) / 2.0) as f32,
        );
        for pressed in [true, false] {
            draw(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(matches!(
            actions.lock().unwrap().as_slice(),
            [GuiAction::FocusPane { pane_id: 7 }]
        ));
        assert!(app.terminal_focus);
        assert_eq!(app.focus_after_pane, Some(7));
        app.composition = Some((
            Desktop::target(
                app.state.frame.as_ref().unwrap(),
                &app.state.frame.as_ref().unwrap().panes[0],
            ),
            "輸入".into(),
        ));
        app.go_to_pane(7);
        assert_eq!(actions.lock().unwrap().len(), 1);
    }

    #[test]
    fn cursor_lead_and_accent_ink_cover_wide_chinese_and_low_contrast_accent() {
        let row = grid::GridRow {
            row: 0,
            wrapped: false,
            cells: vec![
                grid::GridCell {
                    text: "中".into(),
                    width: 2,
                    ..Default::default()
                },
                grid::GridCell {
                    text: String::new(),
                    width: 0,
                    ..Default::default()
                },
                grid::GridCell {
                    text: "x".into(),
                    width: 1,
                    ..Default::default()
                },
            ],
        };
        assert_eq!(cursor_lead(&row, 0), 0);
        assert_eq!(cursor_lead(&row, 1), 0);
        assert_eq!(cursor_lead(&row, 2), 2);
        assert_eq!(accent_text(Color32::from_gray(128)), Color32::BLACK);
    }

    #[test]
    fn key_normalization_keeps_shifted_function_distinct() {
        let shift = egui::Modifiers {
            shift: true,
            ..egui::Modifiers::NONE
        };
        assert_eq!(
            input_key_name(egui::Key::F2, shift).as_deref(),
            Some("S-F2")
        );
        assert_eq!(
            input_key_name(egui::Key::F2, egui::Modifiers::NONE).as_deref(),
            Some("F2")
        );
        assert!(input_key_name(egui::Key::A, egui::Modifiers::NONE).is_none());
    }

    #[test]
    fn cell_dimensions_snap_to_physical_pixels_at_fractional_dpi() {
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            for dimension in [8.3_f32, 22.0] {
                let pixels = snap_cell_size(dimension, scale) * scale;
                assert!((pixels - pixels.round()).abs() < 0.0001);
                assert!(pixels >= 1.0);
            }
        }
    }

    #[test]
    fn pane_headers_keep_grid_origins_and_stacked_content_in_the_central_area() {
        let rect = |pane_id, row, col, rows, cols| grid::PaneRect {
            pane_id,
            tab_id: 1,
            row,
            col,
            rows,
            cols,
        };
        // Stale TUI coordinates have a sidebar and top toolbar offset. The
        // native viewport starts at zero after resize; neither may create a gap.
        let left = rect(1, 2, 30, 10, 40);
        let right_top = rect(2, 2, 70, 5, 40);
        let right_bottom = rect(3, 7, 70, 5, 40);
        let layouts = [&left, &right_top, &right_bottom];
        let depths = pane_header_depths(&layouts);
        assert_eq!(depths, [1, 1, 2]);
        let area = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(800.0, 312.0));
        let slots: Vec<_> = layouts
            .iter()
            .zip(depths)
            .map(|(p, depth)| pane_slot(area, p, 30, 2, depth, 10.0, 22.0))
            .collect();
        assert_eq!(slots[0].left(), area.left());
        assert_eq!(slots[0].top(), area.top());
        assert_eq!(slots[1].bottom(), slots[2].top());
        assert!(slots.iter().all(|slot| area.contains_rect(*slot)));
        for (slot, pane) in slots.iter().zip(layouts) {
            assert_eq!(slot.height() - PANE_HEADER_HEIGHT, pane.rows as f32 * 22.0);
            assert_eq!(slot.width(), pane.cols as f32 * 10.0);
        }
    }

    #[test]
    fn pane_header_depth_counts_parallel_panes_once() {
        let layouts = [
            grid::PaneRect {
                pane_id: 1,
                tab_id: 1,
                row: 0,
                col: 0,
                rows: 5,
                cols: 20,
            },
            grid::PaneRect {
                pane_id: 2,
                tab_id: 1,
                row: 0,
                col: 20,
                rows: 5,
                cols: 20,
            },
            grid::PaneRect {
                pane_id: 3,
                tab_id: 1,
                row: 5,
                col: 0,
                rows: 5,
                cols: 40,
            },
        ];
        assert_eq!(
            pane_header_depths(&layouts.iter().collect::<Vec<_>>()),
            [1, 1, 2]
        );
    }

    #[test]
    fn shift_is_always_local_selection_override() {
        for mode in [
            grid::MouseProtocol::Press,
            grid::MouseProtocol::PressRelease,
            grid::MouseProtocol::ButtonMotion,
            grid::MouseProtocol::AnyMotion,
        ] {
            assert!(app_mouse_enabled(mode, false));
            assert!(!app_mouse_enabled(mode, true));
        }
        assert!(!app_mouse_enabled(grid::MouseProtocol::None, false));
    }
}
