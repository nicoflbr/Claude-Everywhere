//! Claude Everywhere: chat with Claude on top of a running game.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat_window;
mod claude;
mod hide_button;
mod markdown;
mod reply;
mod store;
mod ui;
mod update;
mod watch;
mod win;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Hidden,
    /// Has the keyboard.
    Active,
    /// Shows the last answer, clicks and keys go to the game.
    Reading,
    /// Shows only cards about chats that need the user, at the top of the screen.
    Notice,
}

pub struct State {
    pub cfg: store::Config,
    pub chat: store::Chat,
    pub mode: Mode,
    pub busy: bool,
    /// The current answer already has a message in the chat.
    pub answering: bool,
    pub status: String,
    /// Raw request, kept until it is answered so that it can be repeated.
    pub unanswered: Option<String>,
    pub new_session: Option<String>,
    pub game: Option<String>,
    pub shot: Option<win::Shot>,
    pub focus_input: bool,
    pub hotkey_error: Option<String>,
    pub notice: Option<String>,
    pub notices: Vec<watch::Notice>,
    /// An answer is on its way to the Claude app, which is in front for a moment.
    pub sending: bool,
}

/// Shared by the window, the hotkey thread and the Claude threads.
/// Lock order: `backend` before `state`.
pub struct App {
    pub state: Mutex<State>,
    pub backend: claude::Backend,
    pub hwnd: AtomicIsize,
    pub previous: AtomicIsize,
    /// Window that gets the keyboard back from the chat.
    pub game: AtomicIsize,
    pub last_chat: AtomicIsize,
    /// Place of the small overlay while it is moved away to show cards.
    pub home: Mutex<Option<[i32; 4]>>,
    pub attached: Mutex<Option<chat_window::Attached>>,
    pub hotkey_thread: AtomicU32,
    pub updates: update::Updater,
    ctx: OnceLock<egui::Context>,
}

impl App {
    pub fn new(cfg: store::Config, chat: store::Chat) -> Self {
        Self {
            state: Mutex::new(State {
                cfg,
                chat,
                mode: Mode::Hidden,
                busy: false,
                answering: false,
                status: String::new(),
                unanswered: None,
                new_session: None,
                game: None,
                shot: None,
                focus_input: false,
                hotkey_error: None,
                notice: None,
            notices: Vec::new(),
            sending: false,
            }),
            backend: claude::Backend::default(),
            hwnd: AtomicIsize::new(0),
            previous: AtomicIsize::new(0),
            game: AtomicIsize::new(0),
            last_chat: AtomicIsize::new(0),
            home: Mutex::new(None),
            attached: Mutex::new(None),
            hotkey_thread: AtomicU32::new(0),
            updates: update::Updater::default(),
            ctx: OnceLock::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.state.lock().unwrap().mode
    }

    pub fn repaint(&self) {
        if let Some(ctx) = self.ctx.get() {
            ctx.request_repaint();
        }
    }
}

fn main() -> eframe::Result {
    // Used by the installer.
    let has = |flag: &str| std::env::args().skip(1).any(|a| a == flag);
    if has("--quit") {
        win::quit_running();
        return Ok(());
    }
    if has("--remove-data") {
        win::quit_running();
        store::remove_data();
        return Ok(());
    }
    let Some(open_event) = win::claim_single_instance() else { return Ok(()) };
    let open_event = open_event.0 as isize;
    chat_window::repair();
    let background = has("--background");

    let cfg = store::Config::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Claude Everywhere")
        .with_inner_size(cfg.size)
        .with_min_inner_size([320.0, 40.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_has_shadow(false)
        .with_always_on_top()
        .with_taskbar(false)
        // eframe always shows the window after its first frame; this way it at least takes no focus.
        // `Overlay::ui` paints nothing then and hides it again.
        .with_active(false);
    if let Some(pos) = cfg.pos {
        viewport = viewport.with_position(pos);
    }
    let auto_update = cfg.auto_update;
    let app = Arc::new(App::new(cfg, store::Chat::load_latest()));
    // Right after signing in nobody is interrupted.
    if background && app.updates.at_start(auto_update) {
        return Ok(());
    }

    let shared = app.clone();
    let result = eframe::run_native(
        "Claude Everywhere",
        eframe::NativeOptions { viewport, ..Default::default() },
        Box::new(move |cc| {
            let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
                return Err("no Windows window".into());
            };
            shared.hwnd.store(handle.hwnd.get(), Ordering::Relaxed);
            win::remove_border(&shared);
            let _ = shared.ctx.set(cc.egui_ctx.clone());
            ui::setup(&cc.egui_ctx);
            let a = shared.clone();
            std::thread::spawn(move || win::hotkey_loop(a, open_event));
            let a = shared.clone();
            std::thread::spawn(move || claude::idle_loop(a));
            let a = shared.clone();
            std::thread::spawn(move || watch::run(a));
            let a = shared.clone();
            std::thread::spawn(move || update::run(a));
            Ok(Box::new(ui::Overlay::new(shared, !background)))
        }),
    );
    chat_window::hide(&app);
    claude::shutdown(&app);
    let auto_update = app.state.lock().unwrap().cfg.auto_update;
    app.updates.at_exit(auto_update);
    result
}
