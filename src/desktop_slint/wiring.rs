//! Connect `AppLogic` callbacks to the controller. All handlers run on the UI thread.
use super::app::App;
use super::bridge;
use super::ui::{AppLogic, AppState, MainWindow};
use crate::desktop_model::GuiAction;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

pub fn connect(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let logic = ui.global::<AppLogic>();
    let a = app.clone();
    logic.on_key(move |text, ctrl, alt, shift, repeat| {
        a.borrow_mut().key(&text, ctrl, alt, shift, repeat)
    });
    let a = app.clone();
    logic.on_text_commit(move |text| a.borrow_mut().text(&text));
    let a = app.clone();
    logic.on_pointer(move |pane, row, col, button, kind| {
        a.borrow_mut()
            .pointer(pane as u64, row, col, &button, &kind)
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
