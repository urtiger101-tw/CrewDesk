//! Shared headless UI test plumbing. Slint binds its platform and event loop to one thread
//! for the whole process, so every UI test runs its body on one dedicated UI thread and
//! waits for the result. This also serializes the tests.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::rc::Rc;
use std::sync::mpsc;

struct Platform;

thread_local! {
    /// The headless clipboard, so copy and paste run end to end without the host's.
    pub static CLIPBOARD: RefCell<String> = const { RefCell::new(String::new()) };
}

impl slint::platform::Platform for Platform {
    fn set_clipboard_text(&self, text: &str, clipboard: slint::platform::Clipboard) {
        if clipboard == slint::platform::Clipboard::DefaultClipboard {
            CLIPBOARD.with(|c| *c.borrow_mut() = text.to_owned());
        }
    }
    fn clipboard_text(&self, clipboard: slint::platform::Clipboard) -> Option<String> {
        (clipboard == slint::platform::Clipboard::DefaultClipboard)
            .then(|| CLIPBOARD.with(|c| c.borrow().clone()))
    }
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.with(|slot| *slot.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
}

thread_local! {
    /// The window adapter created on the UI thread.
    static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

type Job = Box<dyn FnOnce() + Send>;

/// Runs `body` on the process-wide UI thread and re-raises its panic here.
pub fn on_ui_thread(body: impl FnOnce() + Send + 'static) {
    static JOB: std::sync::Mutex<Option<mpsc::Sender<Job>>> = std::sync::Mutex::new(None);
    let mut slot = JOB.lock().unwrap_or_else(|e| e.into_inner());
    let sender = slot.get_or_insert_with(|| {
        let (sender, receiver) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            slint::platform::set_platform(Box::new(Platform))
                .expect("headless Slint platform must install on the UI thread");
            while let Ok(job) = receiver.recv() {
                job();
            }
        });
        sender
    });
    let sender = sender.clone();
    drop(slot);
    let (done, wait) = mpsc::channel();
    sender
        .send(Box::new(move || {
            // The payload travels back so the UI thread survives a failing test.
            let _ = done.send(std::panic::catch_unwind(AssertUnwindSafe(body)));
        }))
        .expect("the UI thread lives for the whole test process");
    if let Err(payload) = wait.recv().expect("the UI thread reported no result") {
        resume_unwind(payload);
    }
}

/// The window adapter created on the UI thread.
pub fn window() -> Rc<MinimalSoftwareWindow> {
    WINDOW
        .with(|slot| slot.borrow().clone())
        .expect("no window adapter on the UI thread")
}

/// Render one frame so Slint resolves layout and hit tests, then run animations.
pub fn settle(window: &MinimalSoftwareWindow, buffer: &mut [slint::Rgb8Pixel], width: u32) {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(buffer, width as usize);
    });
    slint::platform::update_timers_and_animations();
}
