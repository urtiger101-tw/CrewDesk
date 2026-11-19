use super::*;

pub fn committed_text_bytes(text: &str, limits: &GridLimits) -> Result<Vec<u8>, GridError> {
    if text.len() > limits.max_text_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    Ok(text.as_bytes().to_vec())
}

/// Removes every bracketed-paste end marker (`ESC [ 201 ~`) from `text` in a
/// single pass. Each output character is checked as it is pushed, so a marker that
/// a deletion splices together from the surrounding bytes is removed too. Without
/// it a payload could end the bracket early and have the rest executed as typed
/// input.
pub fn strip_paste_end(text: &str) -> String {
    const END: &str = "\x1b[201~";
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(c);
        if c == '~' && out.ends_with(END) {
            out.truncate(out.len() - END.len());
        }
    }
    out
}

pub fn paste_bytes(
    text: &str,
    bracketed_paste: bool,
    limits: &GridLimits,
) -> Result<Vec<u8>, GridError> {
    if text.len() > limits.max_text_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    Ok(if bracketed_paste {
        let text = strip_paste_end(&text);
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    })
}

#[derive(Default)]
pub struct InputSequence {
    last: u64,
}

impl InputSequence {
    /// Invoke after target validation and before the checked write. Even uncertain
    /// delivery consumes the sequence; reconnect never replays it automatically.
    pub fn accept(&mut self, seq: u64) -> Result<(), GridError> {
        if seq <= self.last {
            return Err(GridError::WrongSequence);
        }
        self.last = seq;
        Ok(())
    }
}

/// Inclusive cell selection within one acknowledged pane/page. Wide halves expand
/// to their complete pair; only VT wrapped rows join without a newline.
pub fn selection_text(
    pane: &PaneGrid,
    anchor: (u16, u16),
    focus: (u16, u16),
) -> Result<String, GridError> {
    let (start, end) = if anchor <= focus {
        (anchor, focus)
    } else {
        (focus, anchor)
    };
    if end.0 >= pane.rows || start.1 >= pane.cols || end.1 >= pane.cols {
        return Err(GridError::InvalidGeometry);
    }
    let mut text = String::new();
    for row_index in start.0..=end.0 {
        let row = &pane.row_data[usize::from(row_index)];
        let mut left = if row_index == start.0 {
            usize::from(start.1)
        } else {
            0
        };
        let mut right = if row_index == end.0 {
            usize::from(end.1) + 1
        } else {
            usize::from(pane.cols)
        };
        if row.cells[left].width == 0 {
            left -= 1;
        }
        if row.cells[right - 1].width == 2 {
            right += 1;
        }
        for cell in &row.cells[left..right] {
            if cell.width != 0 {
                if cell.text.is_empty() {
                    text.push(' ');
                } else {
                    text.push_str(&cell.text);
                }
            }
        }
        if row_index != end.0 && !row.wrapped {
            text.push('\n');
        }
    }
    Ok(text)
}

/// Same xterm key policy as the retained CLI encoder, with a portable named enum.
pub fn key_bytes(
    key: TerminalKey,
    modifiers: KeyModifiers,
    app_cursor: bool,
) -> Result<Vec<u8>, GridError> {
    let modnum = 1
        + u8::from(modifiers.shift)
        + 2 * u8::from(modifiers.alt)
        + 4 * u8::from(modifiers.control);
    let mut alt_prefix = modifiers.alt;
    let bytes = match key {
        TerminalKey::Character(c) => {
            if modifiers.control {
                match c.to_ascii_lowercase() {
                    'a'..='z' => vec![c.to_ascii_lowercase() as u8 - b'a' + 1],
                    '@' | ' ' | '2' => vec![0],
                    '[' | '3' => vec![27],
                    '\\' | '4' => vec![28],
                    ']' | '5' => vec![29],
                    '^' | '6' => vec![30],
                    '_' | '7' | '/' | '-' => vec![31],
                    '8' | '?' => vec![127],
                    _ => c.to_string().into_bytes(),
                }
            } else {
                c.to_string().into_bytes()
            }
        }
        TerminalKey::Enter => vec![b'\r'],
        TerminalKey::Tab => vec![b'\t'],
        TerminalKey::BackTab => b"\x1b[Z".to_vec(),
        TerminalKey::Backspace => vec![if modifiers.control { 8 } else { 127 }],
        TerminalKey::Escape => vec![27],
        TerminalKey::Up
        | TerminalKey::Down
        | TerminalKey::Left
        | TerminalKey::Right
        | TerminalKey::Home
        | TerminalKey::End => {
            alt_prefix = false;
            let end = match key {
                TerminalKey::Up => 'A',
                TerminalKey::Down => 'B',
                TerminalKey::Right => 'C',
                TerminalKey::Left => 'D',
                TerminalKey::Home => 'H',
                _ => 'F',
            };
            if modnum > 1 {
                format!("\x1b[1;{modnum}{end}").into_bytes()
            } else if app_cursor {
                format!("\x1bO{end}").into_bytes()
            } else {
                format!("\x1b[{end}").into_bytes()
            }
        }
        TerminalKey::Function(1..=4) => {
            alt_prefix = false;
            let TerminalKey::Function(n) = key else {
                unreachable!()
            };
            let end = char::from(b'P' + n - 1);
            if modnum > 1 {
                format!("\x1b[1;{modnum}{end}").into_bytes()
            } else {
                format!("\x1bO{end}").into_bytes()
            }
        }
        TerminalKey::Function(0 | 13..=255) => return Err(GridError::InvalidRequest),
        _ => {
            alt_prefix = false;
            let n = match key {
                TerminalKey::Insert => 2,
                TerminalKey::Delete => 3,
                TerminalKey::PageUp => 5,
                TerminalKey::PageDown => 6,
                TerminalKey::Function(n) => [15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)],
                _ => unreachable!(),
            };
            if modnum > 1 {
                format!("\x1b[{n};{modnum}~").into_bytes()
            } else {
                format!("\x1b[{n}~").into_bytes()
            }
        }
    };
    if alt_prefix {
        let mut result = vec![27];
        result.extend(bytes);
        Ok(result)
    } else {
        Ok(bytes)
    }
}

/// Encode an already target/geometry-checked pane event using its current modes.
/// No-button movement is meaningful only in AnyMotion; unsupported event kinds
/// produce no bytes. Coordinates that the legacy encoding cannot represent reject.
/// Policy follows https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h3-Mouse-Tracking.
pub fn pointer_bytes(
    row: u16,
    col: u16,
    button: PointerButton,
    kind: PointerKind,
    modifiers: KeyModifiers,
    modes: &GridModes,
) -> Result<Vec<u8>, GridError> {
    let wheel = matches!(button, PointerButton::WheelUp | PointerButton::WheelDown);
    if (button == PointerButton::None && kind != PointerKind::Move)
        || (wheel && kind == PointerKind::Move)
    {
        return Err(GridError::InvalidRequest);
    }
    if modes.mouse_protocol == MouseProtocol::None
        || (wheel && kind == PointerKind::Release)
        || (kind == PointerKind::Release && modes.mouse_protocol == MouseProtocol::Press)
        || (kind == PointerKind::Move
            && matches!(
                modes.mouse_protocol,
                MouseProtocol::Press | MouseProtocol::PressRelease
            ))
        || (kind == PointerKind::Move
            && button == PointerButton::None
            && modes.mouse_protocol == MouseProtocol::ButtonMotion)
    {
        return Ok(Vec::new());
    }
    let mut code = match button {
        PointerButton::Left => 0u32,
        PointerButton::Middle => 1,
        PointerButton::Right => 2,
        PointerButton::None => 3,
        PointerButton::WheelUp => 64,
        PointerButton::WheelDown => 65,
    };
    let modifiers = if modes.mouse_protocol == MouseProtocol::Press {
        0
    } else {
        4 * u32::from(modifiers.shift)
            + 8 * u32::from(modifiers.alt)
            + 16 * u32::from(modifiers.control)
    };
    code += modifiers;
    if kind == PointerKind::Move {
        code += 32;
    }
    let x = u32::from(col) + 1;
    let y = u32::from(row) + 1;
    if modes.mouse_encoding == MouseEncoding::Sgr {
        let final_byte = if kind == PointerKind::Release {
            'm'
        } else {
            'M'
        };
        return Ok(format!("\x1b[<{code};{x};{y}{final_byte}").into_bytes());
    }
    if kind == PointerKind::Release {
        code = 3 + modifiers;
    }
    let maximum = if modes.mouse_encoding == MouseEncoding::Utf8 {
        2015
    } else {
        223
    };
    if x > maximum || y > maximum {
        return Err(GridError::InvalidGeometry);
    }
    let mut output = b"\x1b[M".to_vec();
    for value in [code + 32, x + 32, y + 32] {
        if modes.mouse_encoding == MouseEncoding::Utf8 {
            let value = char::from_u32(value).ok_or(GridError::InvalidGeometry)?;
            let mut bytes = [0; 4];
            output.extend_from_slice(value.encode_utf8(&mut bytes).as_bytes());
        } else {
            output.push(value as u8);
        }
    }
    Ok(output)
}
