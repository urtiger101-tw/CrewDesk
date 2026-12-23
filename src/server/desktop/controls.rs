//! Control model: configured commands mapped to native buttons and bindings.
use crate::server::desktop::*;

/// Next/previous pane that needs attention, in exactly the TUI's order: it reuses
/// `commands::attention_items` and `commands::pick_attention`, so the ring scan from
/// the active pane and the `Blocked`-before-`Done` ranking match `next-attention`.
pub(super) fn next_attention_target(origin: usize, backward: bool, state: &State) -> Option<usize> {
    let items = crate::commands::attention_items(state);
    crate::commands::pick_attention(&items, Some(origin), backward).map(|(pane, _)| pane)
}

/// Resolve only configured commands. Native presentation never receives their text.
pub(super) fn control_action(
    line: &str,
) -> (GridControlAction, bool, Option<crate::commands::Cmd>) {
    use crate::commands::{self, Cmd};
    let mut parsed = commands::parse(line);
    let mut confirmation = false;
    for _ in 0..8 {
        if let Ok(Cmd::ConfirmBefore { command, .. }) = parsed {
            confirmation = true;
            parsed = commands::parse(&command);
        } else {
            break;
        }
    }
    let Ok(command) = parsed else {
        return (
            GridControlAction::Unavailable {
                reason: "Configured command is invalid".into(),
            },
            false,
            None,
        );
    };
    let action = match &command {
        Cmd::SplitWindow { .. }
        | Cmd::NewWindow { .. }
        | Cmd::Zoom
        | Cmd::NextPane
        | Cmd::LastPane
        | Cmd::SelectPane(_)
        | Cmd::NextWindow
        | Cmd::PrevWindow
        | Cmd::SelectWindow(_)
        | Cmd::NextAttention { .. }
        | Cmd::SelectLayout(_)
        | Cmd::NextLayout
        | Cmd::ToggleAutoFocus
        | Cmd::ResizePane(..)
        | Cmd::SwapPane { .. }
        | Cmd::MoveWindow { .. }
        | Cmd::PasteBuffer
        | Cmd::KillPane
        | Cmd::KillWindow { target: None }
        | Cmd::SourceFile(_)
        | Cmd::SwitchClient { .. } => GridControlAction::Core,
        // The native client owns the prompt: it prefills the tab/workspace name and
        // sends a validated `RenameTab`/`RenameWorkspace` back. An inline name in the
        // configured binding is therefore not applied here.
        Cmd::RenameWindow(_) => GridControlAction::Rename {
            target: RenameTarget::Window,
        },
        Cmd::RenameSession(_) => GridControlAction::Rename {
            target: RenameTarget::Session,
        },
        // GUI-local overlay over `GridControls::bindings`; no daemon round trip.
        Cmd::ListKeys => GridControlAction::ListKeys,
        // Only the invoking tab is addressable by stable ID; publishing a named
        // `-t SESSION:IDX` target as Core would fail only after the user confirmed.
        Cmd::KillWindow { target: Some(_) } => GridControlAction::Unavailable {
            reason: "kill-window with an explicit target is unavailable in CrewDesk".into(),
        },
        Cmd::CommandPrompt => GridControlAction::Unavailable {
            reason: "CrewDesk does not accept arbitrary commands".into(),
        },
        Cmd::ResumePane => GridControlAction::Unavailable {
            reason: "Use the Recent sidebar to resume a session".into(),
        },
        Cmd::CopyMode { page_up } => GridControlAction::Copy { page_up: *page_up },
        Cmd::ChooseTree => GridControlAction::Choose {
            windows_only: false,
        },
        Cmd::ChooseWindow => GridControlAction::Choose { windows_only: true },
        Cmd::ToggleSidebar => GridControlAction::ToggleSidebar,
        Cmd::Detach => GridControlAction::Detach,
        Cmd::Set(key, value) if key.replace('_', "-") == "toolbar" => match value.as_str() {
            "on" | "true" | "1" => GridControlAction::SetToolbar { visible: true },
            "off" | "false" | "0" => GridControlAction::SetToolbar { visible: false },
            _ => GridControlAction::Unavailable {
                reason: "Unsupported toolbar setting".into(),
            },
        },
        _ => GridControlAction::Unavailable {
            reason: "This configured command is unavailable in CrewDesk".into(),
        },
    };
    // Killing a whole tab always asks first, and so does kill-pane; the binding's
    // own `confirm-before` wrapper is folded into `confirmation` above.
    confirmation |= matches!(command, Cmd::KillPane | Cmd::KillWindow { .. });
    (action, confirmation, Some(command))
}

/// Every value the controls model is built from. `State::cfg` and `State::bindings` are
/// written from many places (config reload, toolbar toggles, `set` commands), so a cached
/// model is invalidated by comparing these values rather than by a hook at each writer.
/// `build` sees nothing else, so no other input can go unnoticed.
struct ControlInputs {
    toolbar: bool,
    toolbar_fkeys: bool,
    prefix: String,
    theme: crate::theme::ThemeCfg,
    toolbar_buttons: Vec<crate::config::ToolbarButton>,
    bindings: BTreeMap<String, String>,
}

impl ControlInputs {
    fn of(state: &State) -> Self {
        Self {
            toolbar: state.cfg.toolbar,
            toolbar_fkeys: state.cfg.toolbar_fkeys,
            prefix: state.cfg.prefix.clone(),
            theme: state.cfg.theme.clone(),
            toolbar_buttons: state.cfg.toolbar_buttons.clone(),
            bindings: state.bindings.clone(),
        }
    }

    /// Whether `state` still holds these values. Compares in place, without cloning.
    fn current(&self, state: &State) -> bool {
        let Self {
            toolbar,
            toolbar_fkeys,
            prefix,
            theme,
            toolbar_buttons,
            bindings,
        } = self;
        *toolbar == state.cfg.toolbar
            && *toolbar_fkeys == state.cfg.toolbar_fkeys
            && *prefix == state.cfg.prefix
            && *theme == state.cfg.theme
            && *toolbar_buttons == state.cfg.toolbar_buttons
            && *bindings == state.bindings
    }
}

/// The published controls model, built once per change of its inputs.
pub(super) struct CachedControls {
    inputs: ControlInputs,
    model: GridControls,
    /// Bytes of the `Controls` frame, checked against each client's frame limit.
    pub(super) wire_bytes: usize,
}

impl CachedControls {
    #[cfg(test)]
    fn model(&self) -> &GridControls {
        &self.model
    }
}

impl std::ops::Deref for CachedControls {
    type Target = GridControls;

    fn deref(&self) -> &GridControls {
        &self.model
    }
}

/// The model for the current configuration, rebuilt only when an input changed.
pub(super) fn cached_controls(state: &mut State) -> Result<Arc<CachedControls>, GridError> {
    if let Some(cached) = &state.desktop.controls
        && cached.inputs.current(state)
    {
        return Ok(cached.clone());
    }
    let inputs = ControlInputs::of(state);
    let model = build(&inputs)?.0;
    let wire = ServerMsg::Grid(Box::new(GridServerMessage::Controls(model.clone())));
    let wire_bytes = serde_json::to_vec(&wire)
        .map_err(|_| GridError::InvalidRequest)?
        .len();
    let cached = Arc::new(CachedControls {
        inputs,
        model,
        wire_bytes,
    });
    state.desktop.controls = Some(cached.clone());
    Ok(cached)
}

pub(super) fn controls(
    state: &State,
) -> Result<(GridControls, BTreeMap<String, crate::commands::Cmd>), GridError> {
    build(&ControlInputs::of(state))
}

fn build(
    inputs: &ControlInputs,
) -> Result<(GridControls, BTreeMap<String, crate::commands::Cmd>), GridError> {
    if inputs.bindings.len() > METADATA_ITEMS {
        return Err(GridError::LimitExceeded);
    }
    // The toolbar and prefix helpers read a `Config`: give them one holding only `inputs`.
    let cfg = crate::config::Config {
        prefix: inputs.prefix.clone(),
        toolbar_buttons: inputs.toolbar_buttons.clone(),
        ..Default::default()
    };
    let ascii = crate::theme::Theme::resolve(&inputs.theme, &Default::default()).ascii;
    let english = crate::render::toolbar_items(&cfg, crate::i18n::Lang::En, ascii);
    let chinese = crate::render::toolbar_items(&cfg, crate::i18n::Lang::ZhTw, ascii);
    let mut model = GridControls {
        next_attention: None,
        revision: 1,
        toolbar_visible: inputs.toolbar,
        toolbar_fkeys: inputs.toolbar_fkeys,
        prefix: cfg.prefix_name(),
        buttons: Vec::with_capacity(english.len()),
        bindings: Vec::with_capacity(inputs.bindings.len()),
    };
    let mut commands = BTreeMap::new();
    let mut fingerprint = Sha256::new();
    for (index, (en, zh)) in english.into_iter().zip(chinese).enumerate() {
        let id = format!("toolbar:{index}");
        let (action, confirmation, command) = control_action(&en.command);
        fingerprint.update((en.command.len() as u64).to_le_bytes());
        fingerprint.update(en.command.as_bytes());
        if let Some(command) = command {
            if matches!(
                command,
                crate::commands::Cmd::NextAttention { backward: false }
            ) {
                model.next_attention.get_or_insert_with(|| id.clone());
            }
            commands.insert(id.clone(), command);
        }
        model.buttons.push(GridControl {
            id,
            key: en.key,
            label: bounded_metadata(&en.label),
            label_zh_tw: bounded_metadata(&zh.label),
            action,
            confirmation,
        });
    }
    for (index, (key, line)) in inputs.bindings.iter().enumerate() {
        let id = format!("binding:{index}");
        let (action, confirmation, command) = control_action(line);
        fingerprint.update((line.len() as u64).to_le_bytes());
        fingerprint.update(line.as_bytes());
        if let Some(command) = command {
            if matches!(
                command,
                crate::commands::Cmd::NextAttention { backward: false }
            ) {
                model.next_attention.get_or_insert_with(|| id.clone());
            }
            commands.insert(id.clone(), command);
        }
        model.bindings.push(GridBinding {
            key: key.clone(),
            control: GridControl {
                id,
                key: key.clone(),
                label: bounded_metadata(key),
                label_zh_tw: bounded_metadata(key),
                action,
                confirmation,
            },
        });
    }
    let mut serialized = Fingerprint(fingerprint);
    serde_json::to_writer(&mut serialized, &model).map_err(|_| GridError::InvalidRequest)?;
    let hash = serialized.0.finalize();
    model.revision = u64::from_le_bytes(hash[..8].try_into().unwrap()).max(1);
    model.validate()?;
    Ok((model, commands))
}

pub(super) fn bounded_metadata(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .scan(0usize, |bytes, c| {
            *bytes += c.len_utf8();
            (*bytes <= METADATA_BYTES).then_some(c)
        })
        .collect()
}

#[cfg(test)]
#[path = "controls_tests.rs"]
mod tests;
