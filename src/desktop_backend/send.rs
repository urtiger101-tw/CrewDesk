//! Daemon messages for GUI actions, one helper per action domain. Each arm is moved
//! unchanged out of `Backend::send`; the catch-all arms are unreachable from `send`.
use super::*;

pub(super) fn input_message(
    s: &mut Shared,
    frame: &grid::GridFrame,
    id: u64,
    action: GuiAction,
) -> Result<Message, String> {
    let target_ok = |target: &grid::GridTarget| {
        target.daemon_epoch == frame.daemon_epoch
            && frame
                .panes
                .iter()
                .any(|p| p.pane_id == target.pane_id && p.grid_epoch == target.grid_epoch)
    };
    Ok(match action {
        GuiAction::TextCommit { target, text } => {
            if !target_ok(&target) || text.len() > s.limits.max_text_bytes as usize {
                return Err("Stale target or text too large".into());
            }
            Message::TextCommit {
                request_id: id,
                target,
                input_seq: input_seq(s)?,
                text,
            }
        }
        GuiAction::Paste { target, text } => {
            if !target_ok(&target) || text.len() > s.limits.max_text_bytes as usize {
                return Err("Stale target or text too large".into());
            }
            Message::Paste {
                request_id: id,
                target,
                input_seq: input_seq(s)?,
                text,
            }
        }
        GuiAction::Key {
            target,
            key,
            modifiers,
            repeat,
        } => {
            if !target_ok(&target) {
                return Err("Stale target".into());
            }
            Message::Key {
                request_id: id,
                target,
                input_seq: input_seq(s)?,
                key,
                modifiers,
                repeat,
            }
        }
        GuiAction::Pointer {
            target,
            row,
            col,
            button,
            kind,
            modifiers,
        } => {
            if !target_ok(&target) {
                return Err("Stale target".into());
            }
            Message::Pointer {
                request_id: id,
                target,
                input_seq: input_seq(s)?,
                row,
                col,
                button,
                kind,
                modifiers,
            }
        }
        GuiAction::Composition { target, active } => {
            if !target_ok(&target) {
                return Err("Stale target".into());
            }
            Message::Composition {
                request_id: id,
                target,
                active,
            }
        }
        GuiAction::History { target, offset } => {
            if !target_ok(&target) {
                return Err("Stale target".into());
            }
            Message::SetScroll {
                request_id: id,
                target,
                offset_from_live_rows: offset,
            }
        }
        _ => return Err("Invalid action routing".into()),
    })
}

pub(super) fn view_message(
    s: &mut Shared,
    frame: &grid::GridFrame,
    id: u64,
    action: GuiAction,
) -> Result<Message, String> {
    Ok(match action {
        GuiAction::FocusPane { pane_id } => {
            let pane = frame
                .panes
                .iter()
                .find(|p| p.pane_id == pane_id)
                .ok_or("Stale pane")?;
            Message::SelectPane {
                request_id: id,
                target: grid::GridTarget {
                    daemon_epoch: frame.daemon_epoch.clone(),
                    pane_id,
                    grid_epoch: pane.grid_epoch,
                },
            }
        }
        GuiAction::SwitchTab { tab_id } => {
            if !frame.tabs.iter().any(|t| t.tab_id == tab_id) {
                return Err("Stale tab".into());
            }
            Message::SelectTab {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                tab_id,
            }
        }
        GuiAction::Resize { cols, rows } => {
            if cols == 0 || rows == 0 || cols > s.limits.max_cols || rows > s.limits.max_rows {
                return Err("Invalid viewport".into());
            }
            Message::ResizeViewport {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                viewport: grid::Viewport { cols, rows },
                foreground: true,
            }
        }
        _ => return Err("Invalid action routing".into()),
    })
}

pub(super) fn pane_message(
    frame: &grid::GridFrame,
    id: u64,
    profile: Option<String>,
    account: Option<String>,
    action: GuiAction,
) -> Result<Message, String> {
    Ok(match action {
        GuiAction::NewPane | GuiAction::NewPaneAt { .. } => {
            let pane_id = match action {
                GuiAction::NewPaneAt { pane_id } => pane_id,
                _ => frame.active_pane.ok_or("No active pane")?,
            };
            if !frame.panes.iter().any(|pane| pane.pane_id == pane_id) {
                return Err("Pane unavailable".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::NewPane {
                    pane_id,
                    profile,
                    account,
                },
            }
        }
        GuiAction::NewTab => Message::Action {
            request_id: id,
            daemon_epoch: frame.daemon_epoch.clone(),
            action: GridAction::NewTab {
                workspace_id: frame.active_workspace.ok_or("No active workspace")?,
                profile,
                account,
            },
        },
        GuiAction::ClosePane { pane_id, confirmed } => {
            if !confirmed {
                return Err("Closing a pane needs confirmation".into());
            }
            if !frame.layouts.iter().any(|p| p.pane_id == pane_id) {
                return Err("Stale pane".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::ClosePane { pane_id, confirmed },
            }
        }
        GuiAction::CloseTab { tab_id, confirmed } => {
            // Same policy as ClosePane: closing kills the tab's processes, so the shell asks first.
            if !confirmed {
                return Err("Closing a tab needs confirmation".into());
            }
            if !frame.tabs.iter().any(|t| t.tab_id == tab_id) {
                return Err("Stale tab".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::CloseTab { tab_id, confirmed },
            }
        }
        GuiAction::ResizePane {
            tab_id,
            pane_id,
            other_pane_id,
            dir,
            position,
        } => {
            if position.is_some_and(|p| !p.is_finite() || p < 0.0)
                || frame.active_tab != Some(tab_id)
                || pane_id == other_pane_id
                || ![pane_id, other_pane_id].iter().all(|id| {
                    frame
                        .layouts
                        .iter()
                        .any(|p| p.pane_id == *id && p.tab_id == tab_id)
                })
            {
                return Err("Stale or invalid pane boundary".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::ResizePane {
                    tab_id,
                    pane_id,
                    other_pane_id,
                    dir,
                    position,
                },
            }
        }
        GuiAction::SwapPanes {
            pane_id,
            other_pane_id,
        } => {
            let tab = |pane: u64| {
                frame
                    .layouts
                    .iter()
                    .find(|p| p.pane_id == pane)
                    .map(|p| p.tab_id)
            };
            if pane_id == other_pane_id
                || tab(pane_id).is_none()
                || tab(pane_id) != tab(other_pane_id)
            {
                return Err("Panes are not in the same tab".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::SwapPanes {
                    pane_id,
                    other_pane_id,
                },
            }
        }
        _ => return Err("Invalid action routing".into()),
    })
}

pub(super) fn workspace_message(
    s: &mut Shared,
    frame: &grid::GridFrame,
    id: u64,
    action: GuiAction,
) -> Result<Message, String> {
    Ok(match action {
        GuiAction::RenameTab { tab_id, name } => {
            if !frame.tabs.iter().any(|t| t.tab_id == tab_id) {
                return Err("Stale tab".into());
            }
            if grid::validate_display_name(&name).is_err() {
                return Err("Invalid tab name".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::RenameTab { tab_id, name },
            }
        }
        GuiAction::RenameWorkspace { workspace_id, name } => {
            if !frame
                .workspaces
                .iter()
                .any(|w| w.workspace_id == workspace_id)
            {
                return Err("Stale workspace".into());
            }
            if grid::validate_display_name(&name).is_err() {
                return Err("Invalid workspace name".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::RenameWorkspace { workspace_id, name },
            }
        }
        GuiAction::Layout { name } => {
            if name.len() > 256 {
                return Err("Invalid layout".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::Layout {
                    pane_id: frame.active_pane.ok_or("No active pane")?,
                    name,
                },
            }
        }
        GuiAction::ToggleAutofocus => Message::Action {
            request_id: id,
            daemon_epoch: frame.daemon_epoch.clone(),
            action: GridAction::SetAutoFocus {
                pane_id: frame.active_pane.ok_or("No active pane")?,
                enabled: !frame.focus.autofocus,
            },
        },
        GuiAction::InvokeControl {
            revision,
            id: control_id,
            pane_id,
            confirmed,
        } => {
            let model = s
                .state
                .controls
                .as_ref()
                .ok_or("Desktop controls unavailable")?;
            let control = model
                .control(&control_id)
                .ok_or("Unknown desktop control")?;
            if model.revision != revision
                || control.action != grid::GridControlAction::Core
                || (control.confirmation && !confirmed)
            {
                return Err("Desktop control changed or needs confirmation".into());
            }
            if frame.active_pane != Some(pane_id)
                || !frame.panes.iter().any(|pane| pane.pane_id == pane_id)
            {
                return Err("Stale desktop control target".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::InvokeControl {
                    revision,
                    id: control_id,
                    pane_id,
                    confirmed,
                    input_seq: input_seq(s)?,
                },
            }
        }
        GuiAction::SetCopyBuffer { text } => {
            if text.len() > s.limits.max_text_bytes as usize {
                return Err("Copy text is too large".into());
            }
            Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::SetCopyBuffer { text },
            }
        }
        GuiAction::Resume { id: key, new_tab } => {
            if !s.sessions.iter().any(|entry| entry.row.id == key) {
                return Err("Session unavailable".into());
            }

            let activation_nonce = s.nonce_seed.hash_one((id, &frame.daemon_epoch));
            Message::Resume {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                session_key: key,
                activation_nonce,
                new_tab,
            }
        }
        GuiAction::QuitAll => Message::QuitAll {
            request_id: id,
            expected_epoch: frame.daemon_epoch.clone(),
            explicit_confirmation: true,
        },
        _ => return Err("Invalid action routing".into()),
    })
}
