//! "Launch subagent": the operator types an exact command line, and CrewDesk runs it with
//! its output in a floating card over the focused pane. It runs on this computer, needs no
//! controller or model, and the card closes when the program really exits.
use super::canvas::{ButtonKind, UiAction};
use super::chrome::{ChromeButton, pick};
use super::dialogs::{DialogPart, Tone};
use super::host::Remote;
use super::model::RenameField;
use super::subagent_float::FloatKey;
use crate::subagent::ChildKey;
use crate::subagent_launch::{Exit, IpcSink, Report, Spec, child_id, run};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// The hub whose daemon this process can reach through the local socket.
const LOCAL_HUB: &str = "local";
const MAX_RUNNING: usize = 8;
/// How long closing the window waits for cancelled children to report their end.
const EXIT_WAIT: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchDialog {
    pub field: RenameField,
    /// The focused pane when the dialog opened; `None` when there is nothing to attach to.
    pub parent: Option<u64>,
    /// Why launching is not possible from this view.
    pub unavailable: bool,
    pub message: String,
}

pub(super) fn opened(parent: Option<u64>, hub: &str) -> LaunchDialog {
    LaunchDialog {
        parent,
        unavailable: hub != LOCAL_HUB,
        ..Default::default()
    }
}

/// Splits a command line into argv: whitespace separates, single or double quotes group,
/// and a backslash is an ordinary character, so Windows paths work. Nothing is expanded.
pub(super) fn parse_argv(text: &str) -> Result<Vec<String>, ()> {
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote = None;
    for c in text.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    argv.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err(());
    }
    if started {
        argv.push(current);
    }
    Ok(argv)
}

pub(super) fn dialog_parts(zh: bool, state: &LaunchDialog) -> Vec<DialogPart> {
    let line = |text: &str, tone| DialogPart::Line(text.to_owned(), tone);
    let mut parts = vec![line(pick(zh, "Launch subagent", "啟動子代理"), Tone::Title)];
    parts.push(line(
        pick(
            zh,
            "Runs this exact program, without a shell. Its output appears over the focused pane.",
            "直接執行此程式，不經 shell。輸出顯示於目前窗格上方。",
        ),
        Tone::Muted,
    ));
    parts.push(line(
        pick(
            zh,
            "For programs that need no typing: input is closed. The card closes when it exits.",
            "僅適用無需輸入的程式：標準輸入已關閉。程式結束時卡片自動關閉。",
        ),
        Tone::Muted,
    ));
    if state.unavailable {
        parts.push(line(
            pick(
                zh,
                "Launch runs on this computer. Switch to the local hub to use it.",
                "啟動僅限本機，請切換到本機 hub。",
            ),
            Tone::Danger,
        ));
    } else if state.parent.is_none() {
        parts.push(line(
            pick(zh, "Open a pane first.", "請先開啟窗格。"),
            Tone::Danger,
        ));
    }
    parts.push(DialogPart::Field(state.field.clone()));
    if !state.message.is_empty() {
        parts.push(line(&state.message, Tone::Danger));
    }
    let mut buttons = vec![ChromeButton::new(
        pick(zh, "Cancel", "取消"),
        ButtonKind::Ghost,
        UiAction::CloseDialog,
    )];
    if !state.unavailable && state.parent.is_some() {
        buttons.push(ChromeButton::new(
            pick(zh, "Launch", "啟動"),
            ButtonKind::Accent,
            UiAction::SubmitLaunch,
        ));
    }
    parts.push(DialogPart::Buttons(buttons));
    parts
}

/// The argv to run, or the message to show in the dialog.
pub(super) fn validate(state: &LaunchDialog, zh: bool) -> Result<Vec<String>, String> {
    if !state.field.preedit.is_empty() {
        return Err(pick(zh, "Finish composing text first.", "請先完成輸入法組字。").into());
    }
    let argv = parse_argv(&state.field.text)
        .map_err(|()| pick(zh, "A quote is not closed.", "引號未成對。").to_owned())?;
    if argv.first().is_none_or(|program| program.trim().is_empty()) {
        return Err(pick(zh, "Enter a program to run.", "請輸入要執行的程式。").into());
    }
    Ok(argv)
}

fn parent_cwd(pane: u64) -> Option<PathBuf> {
    let reply = crate::integrations::query(crate::api::Request::PaneGet {
        pane: usize::try_from(pane).ok()?,
    })
    .ok()?;
    let cwd = reply["pane"]["cwd"].as_str().or(reply["cwd"].as_str())?;
    let path = PathBuf::from(cwd);
    path.is_dir().then_some(path)
}

type Finished = (FloatKey, Result<Report, String>);

/// Launches owned by this window. Each one can be cancelled from its card.
pub(super) struct Launches {
    running: Vec<(FloatKey, Arc<AtomicBool>)>,
    sender: Sender<Finished>,
    receiver: Receiver<Finished>,
    next: u128,
}

impl Default for Launches {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            running: Vec::new(),
            sender,
            receiver,
            next: 0,
        }
    }
}

fn notice(zh: bool, key: &FloatKey, result: &Result<Report, String>) -> Option<String> {
    let name = &key.child;
    match result {
        Err(reason) => Some(if zh {
            format!("無法啟動 {name}：{reason}")
        } else {
            format!("Could not launch {name}: {reason}")
        }),
        Ok(report) => match &report.exit {
            Exit::Success | Exit::Cancelled => None,
            Exit::Failed(Some(code)) => Some(if zh {
                format!("{name} 失敗（結束碼 {code}）")
            } else {
                format!("{name} failed (exit {code})")
            }),
            Exit::Failed(None) => Some(if zh {
                format!("{name} 失敗")
            } else {
                format!("{name} failed")
            }),
            Exit::NotStarted(reason) => Some(if zh {
                format!("無法啟動 {name}：{reason}")
            } else {
                format!("Could not start {name}: {reason}")
            }),
            Exit::Unknown(reason) => Some(if zh {
                format!("{name} 結果不明：{reason}")
            } else {
                format!("{name}: outcome unknown: {reason}")
            }),
        },
    }
}

impl Launches {
    pub(super) fn keys(&self) -> Vec<FloatKey> {
        self.running.iter().map(|(key, _)| key.clone()).collect()
    }

    /// Starts `argv` on a worker thread. Only called from the operator's explicit submit.
    pub(super) fn start(
        &mut self,
        parent: u64,
        argv: Vec<String>,
        remote: Remote,
        zh: bool,
    ) -> Result<(), String> {
        if self.running.len() >= MAX_RUNNING {
            return Err(pick(
                zh,
                "Too many launched programs are running.",
                "已啟動的程式過多。",
            )
            .into());
        }
        let pane = usize::try_from(parent).map_err(|_| "pane id out of range".to_owned())?;
        self.next += 1;
        let source = format!("launch:gui-{}", std::process::id());
        let child = child_id(&argv[0], self.next);
        let key = FloatKey {
            pane_id: parent,
            source: source.clone(),
            child: child.clone(),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let sender = self.sender.clone();
        let finished_key = key.clone();
        let worker = move || {
            let spec = Spec {
                key: ChildKey {
                    pane,
                    source,
                    child,
                },
                agent: None,
                label: None,
                cwd: parent_cwd(parent),
                argv,
            };
            let prepare = |command: &mut std::process::Command| {
                crate::brand::configure_child(command).map_err(|error| format!("{error:#}"))
            };
            let result = run(&spec, &IpcSink, &flag, &prepare);
            let _ = sender.send((finished_key, result));
            remote.wake();
        };
        std::thread::Builder::new()
            .name("crewdesk-launch".into())
            .spawn(worker)
            .map_err(|_| pick(zh, "Could not start the task.", "無法啟動作業。").to_owned())?;
        self.running.push((key, cancel));
        Ok(())
    }

    /// The operator's cancel for a card this window owns.
    pub(super) fn cancel(&self, key: &FloatKey) {
        if let Some((_, flag)) = self.running.iter().find(|(owned, _)| owned == key) {
            flag.store(true, Ordering::Release);
        }
    }

    /// Collects finished launches; returns a status-bar notice for the latest problem.
    pub(super) fn poll(&mut self, zh: bool) -> (bool, Option<String>) {
        let mut changed = false;
        let mut latest = None;
        while let Ok((key, result)) = self.receiver.try_recv() {
            self.running.retain(|(owned, _)| *owned != key);
            changed = true;
            if let Some(text) = notice(zh, &key, &result) {
                latest = Some(text);
            }
        }
        (changed, latest)
    }
}

impl Drop for Launches {
    /// Owned children do not outlive the window, and their cards get a real end.
    fn drop(&mut self) {
        for (_, flag) in &self.running {
            flag.store(true, Ordering::Release);
        }
        let mut left = self.running.len();
        while left > 0 && self.receiver.recv_timeout(EXIT_WAIT).is_ok() {
            left -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog(text: &str) -> LaunchDialog {
        LaunchDialog {
            field: RenameField {
                text: text.into(),
                ..Default::default()
            },
            parent: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn argv_keeps_windows_paths_and_quoted_groups_without_expansion() {
        assert_eq!(
            parse_argv(r#"C:\Tools\agy.exe -p "fix the bug" 'a b' $HOME %PATH%"#).unwrap(),
            [
                r"C:\Tools\agy.exe",
                "-p",
                "fix the bug",
                "a b",
                "$HOME",
                "%PATH%"
            ]
        );
        assert_eq!(parse_argv(r#"x "" y"#).unwrap(), ["x", "", "y"]);
        assert!(parse_argv("  ").unwrap().is_empty());
        assert!(parse_argv(r#"x "open"#).is_err());
    }

    #[test]
    fn shell_operators_stay_ordinary_arguments() {
        assert_eq!(
            parse_argv("a && b | c").unwrap(),
            ["a", "&&", "b", "|", "c"]
        );
    }

    #[test]
    fn validation_refuses_an_empty_program_an_open_quote_and_composition() {
        assert!(validate(&dialog(""), false).is_err());
        assert!(validate(&dialog(r#""" x"#), false).is_err());
        assert!(validate(&dialog(r#"x "y"#), false).is_err());
        let mut composing = dialog("x");
        composing.field.preedit = "ni".into();
        assert!(validate(&composing, false).is_err());
        assert_eq!(
            validate(&dialog("agy -p hi"), false).unwrap(),
            ["agy", "-p", "hi"]
        );
    }

    fn has_launch(parts: &[DialogPart]) -> bool {
        parts.iter().any(|part| match part {
            DialogPart::Buttons(buttons) => {
                buttons.iter().any(|b| b.action == UiAction::SubmitLaunch)
            }
            _ => false,
        })
    }

    #[test]
    fn launch_is_offered_only_with_a_local_parent_pane() {
        assert!(has_launch(&dialog_parts(false, &dialog("x"))));
        let no_pane = LaunchDialog {
            parent: None,
            ..dialog("x")
        };
        assert!(!has_launch(&dialog_parts(false, &no_pane)));
        let remote = LaunchDialog {
            unavailable: true,
            ..dialog("x")
        };
        assert!(!has_launch(&dialog_parts(false, &remote)));
    }

    #[test]
    fn a_failed_exit_is_reported_and_a_clean_one_is_quiet() {
        let key = FloatKey {
            pane_id: 1,
            source: "s".into(),
            child: "agy-1".into(),
        };
        let report = |exit| Ok(Report { exit, closed: true });
        assert_eq!(notice(false, &key, &report(Exit::Success)), None);
        assert_eq!(notice(false, &key, &report(Exit::Cancelled)), None);
        assert!(
            notice(false, &key, &report(Exit::Failed(Some(3))))
                .unwrap()
                .contains("exit 3")
        );
        assert!(
            notice(false, &key, &Err("limit".into()))
                .unwrap()
                .contains("limit")
        );
    }

    #[test]
    fn cancel_only_touches_the_named_launch() {
        let mut launches = Launches::default();
        let key = |child: &str| FloatKey {
            pane_id: 1,
            source: "s".into(),
            child: child.into(),
        };
        let first = Arc::new(AtomicBool::new(false));
        let second = Arc::new(AtomicBool::new(false));
        launches.running.push((key("a"), first.clone()));
        launches.running.push((key("b"), second.clone()));
        launches.cancel(&key("a"));
        assert!(first.load(Ordering::Acquire));
        assert!(!second.load(Ordering::Acquire));
        launches.running.clear();
    }
}
