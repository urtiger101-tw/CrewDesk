//! Connect `AppLogic` callbacks to the controller. All handlers run on the UI thread.
use super::app::{App, PasteRequest};
use super::bridge;
use super::ui::{AppLogic, AppState, MainWindow};
use crate::desktop_model::GuiAction;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

/// Hand pending clipboard work to the UI. Copies and text pastes go through
/// TerminalInput's hidden fields; an image is saved off the UI thread, then pasted.
fn serve_clipboard(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let (copy, paste) = {
        let mut app = app.borrow_mut();
        (app.copy_request.take(), app.paste_request.take())
    };
    let g = ui.global::<AppState>();
    if let Some(text) = copy {
        g.set_copy_text(text.into());
        g.set_copy_epoch(g.get_copy_epoch().wrapping_add(1));
    }
    match paste {
        Some(PasteRequest::Text) => g.set_paste_epoch(g.get_paste_epoch().wrapping_add(1)),
        Some(PasteRequest::Image(target)) => {
            let weak = ui.as_weak();
            let spawned = std::thread::Builder::new()
                .name("crewdesk-clipboard-image".into())
                .spawn(move || {
                    let result = crate::clipboard::read_image().map_err(|e| format!("{e:#}"));
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        super::with_app(|app| {
                            app.borrow_mut().image_saved(target, result);
                            serve_clipboard(&ui, app);
                            bridge::apply(&ui, &app.borrow());
                        });
                    });
                });
            if let Err(error) = spawned {
                app.borrow_mut().local_notice = Some(format!("clipboard: {error}"));
                bridge::apply(ui, &app.borrow());
            }
        }
        None => {}
    }
}

pub fn connect(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let logic = ui.global::<AppLogic>();
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_key(move |text, ctrl, alt, shift, repeat| {
        let had_selection = a.borrow().selection.is_some();
        let handled = a.borrow_mut().key(&text, ctrl, alt, shift, repeat);
        if let Some(ui) = weak.upgrade() {
            serve_clipboard(&ui, &a);
            if had_selection && a.borrow().selection.is_none() {
                bridge::apply(&ui, &a.borrow());
            }
        }
        handled
    });
    let a = app.clone();
    logic.on_paste_finished(move || a.borrow_mut().paste_finished());
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_text_commit(move |text| {
        let had_selection = a.borrow().selection.is_some();
        a.borrow_mut().text(&text);
        if let Some(ui) = weak.upgrade()
            && had_selection
        {
            bridge::apply(&ui, &a.borrow());
        }
    });
    let a = app.clone();
    let weak = ui.as_weak();
    logic.on_pointer(move |pane, row, col, button, kind, shift| {
        let Some(ui) = weak.upgrade() else { return };
        let changed = {
            let mut app = a.borrow_mut();
            let clicks = app.clicks(pane as u64, row, col, &button, &kind);
            app.pointer(pane as u64, row, col, &button, &kind, shift, clicks)
        };
        serve_clipboard(&ui, &a);
        if changed {
            bridge::apply(&ui, &a.borrow());
        }
    });
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_pointer_move(move |pane, row, col| {
        let Some(ui) = weak.upgrade() else { return };
        if a.borrow_mut().pointer_move(pane as u64, row, col) {
            bridge::apply(&ui, &a.borrow());
        }
    });
    let a = app.clone();
    logic.on_scroll(move |pane, lines| a.borrow_mut().scroll(pane as u64, lines));
    let a = app.clone();
    logic.on_viewport_changed(move |cols, rows| a.borrow_mut().viewport(cols, rows));
    // A cell or area change re-derives the viewport and repaints the pane boxes.
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_cell_changed(move |width, height| {
        let Some(ui) = weak.upgrade() else { return };
        a.borrow_mut().cell_changed(width, height);
        bridge::apply(&ui, &a.borrow());
    });
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_area_changed(move |width, height| {
        let Some(ui) = weak.upgrade() else { return };
        a.borrow_mut().area_changed(width, height);
        bridge::apply(&ui, &a.borrow());
    });
    let simple = |action: fn(i32) -> GuiAction| {
        let a = app.clone();
        move |id: i32| a.borrow_mut().send(action(id))
    };
    logic.on_focus_pane(simple(|id| GuiAction::FocusPane { pane_id: id as u64 }));
    logic.on_switch_tab(simple(|id| GuiAction::SwitchTab { tab_id: id as u64 }));
    let a = app.clone();
    logic.on_new_pane(move || a.borrow_mut().send(GuiAction::NewPane));
    let a = app.clone();
    logic.on_new_tab(move || a.borrow_mut().send(GuiAction::NewTab));
    let a = app.clone();
    logic.on_toggle_autofocus(move || a.borrow_mut().send(GuiAction::ToggleAutofocus));
    let a = app.clone();
    logic.on_layout(move |name| a.borrow_mut().send(GuiAction::Layout { name: name.into() }));
    let a = app.clone();
    logic.on_resume(move |id, new_tab| {
        a.borrow_mut().send(GuiAction::Resume {
            id: id.into(),
            new_tab,
        })
    });
    // Caret blink: the timer flips the phase and repaints; interaction restarts it.
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_caret_tick(move || {
        let Some(ui) = weak.upgrade() else { return };
        if a.borrow_mut().caret_tick() {
            bridge::apply(&ui, &a.borrow());
        }
    });
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_caret_wake(move || {
        let Some(ui) = weak.upgrade() else { return };
        if a.borrow_mut().wake_caret() {
            bridge::apply(&ui, &a.borrow());
        }
    });
    let a = app.clone();
    logic.on_refresh_sessions(move || a.borrow_mut().send(GuiAction::RefreshSessions));
    let a = app.clone();
    logic.on_quit_all(move || {
        a.borrow_mut().send(GuiAction::QuitAll);
        let _ = slint::quit_event_loop();
    });
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_begin_rename(move |tab| {
        let Some(ui) = weak.upgrade() else { return };
        if let Some(title) = a.borrow_mut().begin_rename(tab as u64) {
            let g = ui.global::<AppState>();
            g.set_rename_text(title.into());
            g.set_rename_open(true);
        }
    });
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_submit_rename(move || {
        let Some(ui) = weak.upgrade() else { return };
        let text = ui.global::<AppState>().get_rename_text();
        a.borrow_mut().submit_rename(&text);
        bridge::apply(&ui, &a.borrow());
    });
    let (a, weak) = (app.clone(), ui.as_weak());
    logic.on_toggle_language(move || {
        let Some(ui) = weak.upgrade() else { return };
        let zh = !a.borrow().zh;
        a.borrow_mut().zh = zh;
        bridge::apply(&ui, &a.borrow());
    });
}
