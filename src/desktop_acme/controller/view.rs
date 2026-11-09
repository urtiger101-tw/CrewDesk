//! What the controller dialog shows, built from its panel state. Painting only: every
//! action goes back through `Jobs::run`.
use super::super::canvas::{ButtonKind, UiAction};
use super::super::chrome::{ChromeButton, pick};
use super::super::dialogs::{DialogPart, Tone};
use super::{Action, FieldId, Panel, Phase, Stage};

fn button(label: impl AsRef<str>, kind: ButtonKind, action: Action) -> ChromeButton {
    ChromeButton::new(label.as_ref(), kind, UiAction::Controller(action))
}

fn close_button(zh: bool) -> ChromeButton {
    ChromeButton::new(
        pick(zh, "Close", "關閉"),
        ButtonKind::Ghost,
        UiAction::CloseDialog,
    )
}

fn line(text: impl Into<String>, tone: Tone) -> DialogPart {
    DialogPart::Line(text.into(), tone)
}

/// What the controller will do, and that terminals do not depend on it.
fn banner(zh: bool, panel: &Panel) -> Vec<DialogPart> {
    let mut parts = Vec::new();
    if let Some(reason) = &panel.unavailable {
        parts.push(line(
            format!(
                "{}{reason}",
                pick(zh, "Controller unavailable: ", "中控無法使用：")
            ),
            Tone::Danger,
        ));
    } else if let Some(status) = &panel.status {
        let text = match (status.mode.as_str(), status.adapter_configured) {
            ("local", _) => pick(
                zh,
                "Mode: local rules, offline. No model is called.",
                "模式：本機規則，離線。不呼叫任何模型。",
            )
            .to_owned(),
            ("auto", false) => pick(
                zh,
                "Mode: auto, but no adapter is configured. Local rules will be used.",
                "模式：auto，但未設定 adapter，將使用本機規則。",
            )
            .to_owned(),
            ("auto", true) => pick(
                zh,
                "Mode: auto. If the adapter fails, local rules are used and shown.",
                "模式：auto。adapter 失敗時改用本機規則並明示。",
            )
            .to_owned(),
            _ => pick(
                zh,
                "Mode: luna. An adapter failure stops the proposal.",
                "模式：luna。adapter 失敗時停止提案。",
            )
            .to_owned(),
        };
        parts.push(line(text, Tone::Muted));
    }
    parts.push(line(
        pick(
            zh,
            "Terminals and manual dispatch keep working without this panel.",
            "終端與手動派工不依賴此面板，隨時可用。",
        ),
        Tone::Muted,
    ));
    parts
}

fn status_message(panel: &Panel) -> Option<DialogPart> {
    (!panel.message.is_empty()).then(|| {
        line(
            panel.message.clone(),
            if panel.error {
                Tone::Danger
            } else {
                Tone::Muted
            },
        )
    })
}

fn field_rows(zh: bool, panel: &Panel) -> Vec<DialogPart> {
    let rows = [
        (
            FieldId::Objective,
            pick(zh, "Task", "任務"),
            &panel.objective,
        ),
        (
            FieldId::Cwd,
            pick(zh, "Working folder", "工作資料夾"),
            &panel.cwd,
        ),
        (
            FieldId::Scopes,
            pick(
                zh,
                "Write scopes (comma separated)",
                "寫入範圍（以逗號分隔）",
            ),
            &panel.scopes,
        ),
    ];
    let mut parts = Vec::new();
    for (id, label, field) in rows {
        if id == panel.active && panel.editing() {
            parts.push(line(label, Tone::Muted));
            parts.push(DialogPart::Field(field.clone()));
        } else {
            let shown = if field.text.is_empty() {
                format!("{label}: —")
            } else {
                format!("{label}: {}", field.text)
            };
            parts.push(DialogPart::Device(
                shown,
                button(
                    pick(zh, "Edit", "編輯"),
                    ButtonKind::Ghost,
                    Action::Field(id),
                ),
            ));
        }
    }
    parts
}

fn agent_rows(zh: bool, panel: &Panel) -> Vec<DialogPart> {
    let mut parts = vec![line(pick(zh, "Agents", "代理"), Tone::Muted)];
    match panel.agents_note.as_deref() {
        Some("") => parts.push(line(
            pick(
                zh,
                "No agents defined. Add them to controller/agents.json in the CrewDesk folder.",
                "尚未定義代理。請在 CrewDesk 資料夾的 controller/agents.json 中新增。",
            ),
            Tone::Muted,
        )),
        Some(reason) => parts.push(line(format!("agents.json: {reason}"), Tone::Danger)),
        None => {}
    }
    for (index, agent) in panel.agents.iter().enumerate() {
        let label = if agent.selected {
            pick(zh, "Selected ✓", "已選 ✓")
        } else {
            pick(zh, "Select", "選擇")
        };
        let kind = if agent.selected {
            ButtonKind::Accent
        } else {
            ButtonKind::Ghost
        };
        parts.push(DialogPart::Device(
            format!("{} · {}", agent.id, agent.capabilities.join(", ")),
            button(label, kind, Action::ToggleAgent(index)),
        ));
    }
    parts
}

fn compose_parts(zh: bool, panel: &Panel) -> Vec<DialogPart> {
    let mut parts = vec![line(pick(zh, "Controller", "中控"), Tone::Title)];
    parts.extend(banner(zh, panel));
    if let Some(status) = &panel.status {
        parts.push(DialogPart::Buttons(vec![
            button(
                format!("{}{}", pick(zh, "Model: ", "模型："), status.model),
                ButtonKind::Ghost,
                Action::CycleModel,
            ),
            button(
                format!("{}{}", pick(zh, "Effort: ", "強度："), status.effort),
                ButtonKind::Ghost,
                Action::CycleEffort,
            ),
        ]));
    }
    parts.extend(field_rows(zh, panel));
    parts.extend(agent_rows(zh, panel));
    parts.extend(status_message(panel));
    let mut footer = vec![close_button(zh)];
    if panel.unavailable.is_none() && !panel.busy {
        footer.push(button(
            pick(zh, "Preview plan", "預覽計畫"),
            ButtonKind::Accent,
            Action::Propose,
        ));
    }
    parts.push(DialogPart::Buttons(footer));
    parts
}

fn preview_parts(zh: bool, panel: &Panel) -> Vec<DialogPart> {
    let mut parts = vec![line(pick(zh, "Review plan", "審閱計畫"), Tone::Title)];
    if let Some(plan) = &panel.plan {
        let source = match &plan.model {
            Some(model) if plan.fallback.is_none() => {
                format!(
                    "{}{} ({model})",
                    pick(zh, "Planned by: ", "規劃來源："),
                    plan.source
                )
            }
            _ => format!("{}{}", pick(zh, "Planned by: ", "規劃來源："), plan.source),
        };
        parts.push(line(source, Tone::Muted));
        if let Some(reason) = &plan.fallback {
            parts.push(line(
                format!(
                    "{}{reason}",
                    pick(
                        zh,
                        "Controller unavailable; using local rules. Reason: ",
                        "中控無法使用，改用本機規則。原因：",
                    )
                ),
                Tone::Danger,
            ));
        }
        for task in &plan.tasks {
            let eligible = if task.eligible.is_empty() {
                pick(zh, "no eligible agent", "無符合的代理").to_owned()
            } else {
                task.eligible.join(", ")
            };
            parts.push(line(
                format!("{} · {} → {eligible}", task.id, task.capability),
                Tone::Body,
            ));
            parts.push(line(task.prompt.clone(), Tone::Muted));
            if !task.depends_on.is_empty() {
                parts.push(line(
                    format!(
                        "{}{}",
                        pick(zh, "After: ", "先決："),
                        task.depends_on.join(", ")
                    ),
                    Tone::Muted,
                ));
            }
        }
    }
    parts.extend(status_message(panel));
    let mut footer = vec![button(
        pick(zh, "Back", "返回"),
        ButtonKind::Ghost,
        Action::Back,
    )];
    if panel
        .plan
        .as_ref()
        .is_some_and(|plan| !plan.tasks.is_empty())
    {
        footer.push(button(
            pick(zh, "Start dispatch", "開始派工"),
            ButtonKind::Accent,
            Action::Start,
        ));
    }
    parts.push(DialogPart::Buttons(footer));
    parts
}

fn phase_text(zh: bool, phase: Phase) -> &'static str {
    match phase {
        Phase::Idle => pick(zh, "Not started", "尚未開始"),
        Phase::Running => pick(zh, "Running", "執行中"),
        Phase::Pausing => pick(
            zh,
            "Pausing: no new tasks start; current work finishes",
            "暫停中：不再啟動新任務，進行中的工作會完成",
        ),
        Phase::Stopping => pick(
            zh,
            "Stopping: no new tasks start; current work finishes",
            "停止中：不再啟動新任務，進行中的工作會完成",
        ),
        Phase::Paused => pick(zh, "Paused", "已暫停"),
        Phase::Stopped => pick(zh, "Stopped", "已停止"),
        Phase::Finished => pick(zh, "Finished", "已結束"),
        Phase::Failed => pick(zh, "Stopped by an error", "因錯誤而中止"),
        Phase::Recovered => pick(zh, "Unfinished plan found", "發現未完成的計畫"),
        Phase::Interrupted => pick(
            zh,
            "Interrupted: some tasks have an unknown outcome and will not be retried",
            "已中斷：部分任務結果不明，不會自動重試",
        ),
    }
}

fn run_parts(zh: bool, panel: &Panel) -> Vec<DialogPart> {
    let mut parts = vec![line(pick(zh, "Dispatch", "派工進度"), Tone::Title)];
    let tone = if panel.phase == Phase::Interrupted {
        Tone::Danger
    } else {
        Tone::Body
    };
    parts.push(line(phase_text(zh, panel.phase), tone));
    if let Some(summary) = &panel.summary {
        parts.push(line(
            if zh {
                format!(
                    "完成 {}/{}　執行中 {}　等待 {}　失敗 {}　受阻 {}",
                    summary.succeeded,
                    summary.total,
                    summary.running,
                    summary.pending,
                    summary.failed,
                    summary.blocked
                )
            } else {
                format!(
                    "Done {}/{}  running {}  pending {}  failed {}  blocked {}",
                    summary.succeeded,
                    summary.total,
                    summary.running,
                    summary.pending,
                    summary.failed,
                    summary.blocked
                )
            },
            Tone::Muted,
        ));
        for message in &summary.messages {
            parts.push(line(
                format!(
                    "{} {} → {}: {}",
                    message.task, message.source, message.target, message.summary
                ),
                Tone::Muted,
            ));
        }
    }
    parts.extend(status_message(panel));
    let pause = pick(zh, "Pause", "暫停");
    let stop = pick(zh, "Stop", "停止");
    let resume = pick(zh, "Resume", "繼續");
    let refresh = pick(zh, "Check status", "查核狀態");
    let new_task = pick(zh, "New task", "新任務");
    let mut footer = Vec::new();
    if panel.phase == Phase::Running {
        footer.push(button(pause, ButtonKind::Ghost, Action::Pause));
        footer.push(button(stop, ButtonKind::Ghost, Action::Stop));
    }
    if panel.can_resume() {
        footer.push(button(resume, ButtonKind::Accent, Action::Resume));
    }
    if !panel.phase.live() {
        if panel.phase != Phase::Finished {
            footer.push(button(refresh, ButtonKind::Ghost, Action::Refresh));
        }
        footer.push(button(new_task, ButtonKind::Ghost, Action::NewTask));
    }
    footer.push(close_button(zh));
    parts.push(DialogPart::Buttons(footer));
    parts
}

pub(in super::super) fn parts(zh: bool, panel: &Panel) -> Vec<DialogPart> {
    match panel.stage {
        Stage::Compose => compose_parts(zh, panel),
        Stage::Preview => preview_parts(zh, panel),
        Stage::Run => run_parts(zh, panel),
    }
}
