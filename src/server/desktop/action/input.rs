//! Input requests: the bytes a text, key, paste or pointer event writes to a pane.
use crate::commands::Cmd;
use crate::server::desktop::export::modes;
use crate::server::desktop::target::{validate_input_target, validate_target};
use crate::server::desktop::*;
use std::sync::MutexGuard;

pub(super) fn input_request(
    state: &State,
    id: u64,
    message: &GridClientMessage,
    limits: &GridLimits,
    configured: &Option<(usize, Cmd)>,
) -> Result<Option<(usize, u64, Vec<u8>)>, GridError> {
    Ok(match message {
        GridClientMessage::TextCommit {
            target,
            input_seq,
            text,
            ..
        } => {
            let pane = validate_input_target(state, id, target)?;
            Some((pane, *input_seq, grid::committed_text_bytes(text, limits)?))
        }
        GridClientMessage::Paste {
            target,
            input_seq,
            text,
            ..
        } => {
            let pane = validate_input_target(state, id, target)?;
            Some((
                pane,
                *input_seq,
                grid::paste_bytes(
                    text,
                    state.panes[&pane].parser.screen().bracketed_paste(),
                    limits,
                )?,
            ))
        }
        GridClientMessage::Key {
            target,
            input_seq,
            key,
            modifiers,
            ..
        } => {
            let pane = validate_input_target(state, id, target)?;
            Some((
                pane,
                *input_seq,
                grid::key_bytes(
                    *key,
                    *modifiers,
                    state.panes[&pane].parser.screen().application_cursor(),
                )?,
            ))
        }
        GridClientMessage::Pointer {
            target,
            input_seq,
            row,
            col,
            button,
            kind,
            modifiers,
            ..
        } => {
            let pane = validate_target(state, id, target)?;
            let screen = state.panes[&pane].parser.screen();
            let (rows, cols) = screen.size();
            if *row >= rows || *col >= cols {
                return Err(GridError::InvalidGeometry);
            }
            Some((
                pane,
                *input_seq,
                grid::pointer_bytes(*row, *col, *button, *kind, *modifiers, &modes(screen))?,
            ))
        }
        GridClientMessage::Action {
            action: GridAction::InvokeControl { input_seq, .. },
            ..
        } if matches!(
            configured.as_ref(),
            Some((_, crate::commands::Cmd::PasteBuffer))
        ) =>
        {
            let pane = configured.as_ref().unwrap().0;
            let text = state.buffer.as_deref().ok_or(GridError::InvalidRequest)?;
            Some((
                pane,
                *input_seq,
                grid::paste_bytes(
                    text,
                    state.panes[&pane].parser.screen().bracketed_paste(),
                    limits,
                )?,
            ))
        }
        _ => None,
    })
}

/// Accept the input sequence, write the bytes, and reply once the writer has taken them.
pub(super) fn submit(
    mut state: MutexGuard<'_, State>,
    id: u64,
    request: u64,
    message: &GridClientMessage,
    pane: usize,
    sequence: u64,
    bytes: Vec<u8>,
) -> Result<GridServerMessage, GridError> {
    let client = state
        .desktop
        .clients
        .get_mut(&id)
        .ok_or(GridError::StaleTarget)?;
    client.input.accept(sequence)?;
    client.focus.last_input = Some(Instant::now());
    client.scroll.remove(&pane);
    if matches!(message, GridClientMessage::TextCommit { .. }) {
        client.composition = None;
    }
    let has_input = !bytes.is_empty();
    let pane_state = state.panes.get_mut(&pane).ok_or(GridError::StaleTarget)?;
    let receipt = pane_state
        .writer
        .submit(bytes)
        .map_err(|_| GridError::InputUnavailable)?;
    if pane_state.copy.is_some() {
        pane_state.copy = None;
        pane_state.parser.screen_mut().set_scrollback(0);
    }
    if has_input {
        pane_state.restored_shell = false;
    }
    state.mark_dirty();
    state.desktop.invalidate();
    let mut response = reply(&state, id, request, Some(pane as u64), None);
    drop(state);
    if receipt.wait_timeout(Duration::from_secs(2)).is_err() {
        response.status = DeliveryStatus::DeliveryUncertain;
    }
    Ok(GridServerMessage::Reply(response))
}
