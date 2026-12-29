//! Puts the window of the Claude desktop app, with the chat that is open in it, on top of the game:
//! see-through, always on top, clickable at any time. Everything is undone when it is hidden.
use crate::{App, Mode};
use crate::win::{focus, monitor_rect};
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR, w};

/// Marks a changed window, so that a crash of this program can be repaired at the next start.
const MARK: windows::core::PCWSTR = w!("ClaudeEverywhere");

/// The window and how it looked before.
pub struct Attached {
    hwnd: isize,
    placement: WINDOWPLACEMENT,
    /// The real place; for windows snapped to a side it differs from `placement`.
    rect: RECT,
    layered: bool,
    alpha: u8,
    shown_alpha: u8,
}

fn handle(raw: isize) -> HWND {
    HWND(raw as _)
}

/// Visible main windows of the Claude app, the most recently used first.
fn find_all() -> Vec<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
        if unsafe { is_claude(hwnd) } {
            out.push(hwnd);
        }
        true.into()
    }
    let mut out: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut out as *mut _ as isize)) };
    out
}

unsafe fn is_claude(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        if String::from_utf16_lossy(&class[..n]) != "Chrome_WidgetWin_1" {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        ok && String::from_utf16_lossy(&path[..len as usize]).to_lowercase().ends_with("\\claude.exe")
    }
}

/// The user is looking at a Claude window right now.
pub fn in_front() -> bool {
    unsafe { is_claude(GetForegroundWindow()) }
}

fn is_attached(app: &App) -> Option<HWND> {
    let mut a = app.attached.lock().unwrap();
    let hwnd = handle(a.as_ref()?.hwnd);
    if unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() } {
        return Some(hwnd);
    }
    // Closed by the user in the meantime.
    if let Some(gone) = a.take() {
        restore(&gone);
    }
    None
}

/// The chat over the game and its place, unless it is minimized.
pub fn shown_rect(app: &App) -> Option<(HWND, RECT)> {
    let hwnd = is_attached(app)?;
    let mut r = RECT::default();
    unsafe { !IsIconic(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok() }.then_some((hwnd, r))
}

/// Main hotkey: show the chat, then switch the keyboard between chat and game.
pub fn toggle_focus(app: &App) {
    let front = unsafe { GetForegroundWindow() };
    let card = {
        let s = app.state.lock().unwrap();
        s.mode == Mode::Notice && s.notices.iter().any(|n| n.can_answer())
    };
    // First the answer line of the card, from there the whole chat.
    if card && !crate::win::overlay_in_front(app) && front.0 as isize != app.last_chat.load(Ordering::Relaxed) {
        remember_game(app, front);
        return crate::win::focus_card(app);
    }
    match is_attached(app) {
        Some(chat) if chat == front => back_to_game(app),
        Some(chat) => {
            remember_game(app, front);
            focus(chat);
        }
        None => show(app, true),
    }
}

/// Second hotkey: hide the chat, or show it without taking the keyboard.
pub fn toggle_visible(app: &App) {
    let cards = !std::mem::take(&mut app.state.lock().unwrap().notices).is_empty();
    if is_attached(app).is_some() {
        hide(app);
    } else if !cards {
        show(app, false);
    }
}

fn remember_game(app: &App, front: HWND) {
    if !front.is_invalid() && front.0 as isize != app.hwnd.load(Ordering::Relaxed) && !unsafe { is_claude(front) } {
        app.game.store(front.0 as isize, Ordering::Relaxed);
    }
}

pub fn back_to_game(app: &App) {
    let game = handle(app.game.load(Ordering::Relaxed));
    if unsafe { IsWindow(Some(game)).as_bool() } {
        focus(game);
    }
}

fn show(app: &App, with_focus: bool) {
    let front = unsafe { GetForegroundWindow() };
    remember_game(app, front);
    let last = handle(app.last_chat.load(Ordering::Relaxed));
    let find = || {
        let all = find_all();
        // A Claude window in use wins, then the one shown last time, then the most recent one.
        [front, last].into_iter().find(|h| all.contains(h)).or(all.first().copied())
    };
    let mut chat = find();
    if chat.is_none() {
        // Closed to the tray or not running: the app opens itself through its own link type.
        unsafe { ShellExecuteW(None, w!("open"), w!("claude://"), None, None, SW_SHOWNORMAL) };
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            chat = find();
            if chat.is_some() {
                break;
            }
        }
    }
    let Some(chat) = chat else {
        app.state.lock().unwrap().notice = Some("No window of the Claude app found.".into());
        return app.repaint();
    };
    let (saved, opacity) = {
        let s = app.state.lock().unwrap();
        (s.cfg.chat_rect, s.cfg.chat_opacity)
    };
    let game = handle(app.game.load(Ordering::Relaxed));
    let rect = saved.filter(on_screen).unwrap_or_else(|| default_rect(game));
    match attach(chat, rect, alpha(opacity)) {
        Ok(a) => {
            app.last_chat.store(a.hwnd, Ordering::Relaxed);
            *app.attached.lock().unwrap() = Some(a);
            if with_focus { focus(chat) } else { back_to_game(app) }
        }
        Err(e) => {
            app.state.lock().unwrap().notice = Some(format!("The Claude window cannot be shown: {e}"));
            app.repaint();
        }
    }
}

/// Lends the window of the Claude app for a moment. If the chat is not shown over the game anyway,
/// it stays practically invisible meanwhile and is given back unchanged.
pub fn with_window<T>(app: &App, work: impl FnOnce(HWND) -> Result<T, String>) -> Result<T, String> {
    if let Some(hwnd) = is_attached(app) {
        return work(hwnd);
    }
    let last = handle(app.last_chat.load(Ordering::Relaxed));
    let all = find_all();
    let hwnd = all.iter().find(|h| **h == last).or(all.first()).copied().ok_or("The Claude app is not open.")?;
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.map_err(|e| e.to_string())?;
    let place = Some([r.left, r.top, r.right - r.left, r.bottom - r.top]).filter(on_screen).unwrap_or([0, 0, 1000, 800]);
    let a = attach(hwnd, place, 1).map_err(|e| e.to_string())?;
    let result = work(hwnd);
    restore(&a);
    result
}

/// Gives the window back exactly as it was, behind the game.
pub fn hide(app: &App) {
    let Some(a) = app.attached.lock().unwrap().take() else { return };
    let hwnd = handle(a.hwnd);
    let mut r = RECT::default();
    if unsafe { !IsIconic(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok() } {
        let mut s = app.state.lock().unwrap();
        s.cfg.chat_rect = Some([r.left, r.top, r.right - r.left, r.bottom - r.top]);
        s.cfg.save();
    }
    let had_focus = unsafe { GetForegroundWindow() } == hwnd;
    restore(&a);
    if had_focus || a.placement.showCmd == SW_SHOWMAXIMIZED.0 as u32 {
        back_to_game(app);
    }
}

/// Regular upkeep: more solid while typing, more see-through while playing.
pub fn tick(app: &App) {
    remember_game(app, unsafe { GetForegroundWindow() });
    let Some(hwnd) = is_attached(app) else { return };
    let opacity = app.state.lock().unwrap().cfg.chat_opacity;
    let front = unsafe { GetForegroundWindow() };
    let wanted = alpha(if front == hwnd { opacity + 0.15 } else { opacity });
    if let Some(a) = app.attached.lock().unwrap().as_mut()
        && a.shown_alpha != wanted
        && unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), wanted, LWA_ALPHA) }.is_ok()
    {
        a.shown_alpha = wanted;
    }
    // Only over the game: the app's own menus and the quick overlay must stay in front of the chat.
    if front.0 as isize == app.game.load(Ordering::Relaxed) && is_above(front, hwnd) {
        crate::win::raise(hwnd);
    }
}

/// A click into a topmost game puts it above the chat.
fn is_above(game: HWND, chat: HWND) -> bool {
    let mut above = unsafe { GetWindow(chat, GW_HWNDPREV) };
    // The limit only guards against a window order that changes while it is read.
    for _ in 0..2000 {
        match above {
            Ok(w) if w == game => return true,
            Ok(w) => above = unsafe { GetWindow(w, GW_HWNDPREV) },
            Err(_) => return false,
        }
    }
    false
}

fn alpha(opacity: f32) -> u8 {
    (opacity.clamp(0.25, 1.0) * 255.0) as u8
}

fn attach(hwnd: HWND, r: [i32; 4], shown_alpha: u8) -> windows::core::Result<Attached> {
    unsafe {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(hwnd, &mut placement)?;
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect)?;
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let layered = style & WS_EX_LAYERED.0 as isize != 0;
        let (mut alpha, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
        if !layered
            || GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_err()
            || flags.0 & LWA_ALPHA.0 == 0
        {
            alpha = 255;
        }
        let a = Attached { hwnd: hwnd.0 as isize, placement, rect, layered, alpha, shown_alpha };
        let _ = SetPropW(hwnd, MARK, Some(HANDLE(1 as _)));
        if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
        let done = SetLayeredWindowAttributes(hwnd, COLORREF(0), shown_alpha, LWA_ALPHA)
            .and_then(|()| SetWindowPos(hwnd, Some(HWND_TOPMOST), r[0], r[1], r[2], r[3], SWP_NOACTIVATE));
        set_topmost(hwnd, true);
        if let Err(e) = done {
            restore(&a);
            return Err(e);
        }
        Ok(a)
    }
}

/// Windows sometimes ignores this without an error, so the result is checked.
fn set_topmost(hwnd: HWND, on: bool) {
    let place = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    for _ in 0..10 {
        unsafe {
            let _ = SetWindowPos(hwnd, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            if (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0) == on {
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn restore(a: &Attached) {
    let hwnd = handle(a.hwnd);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), a.alpha, LWA_ALPHA);
        if !a.layered {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !(WS_EX_LAYERED.0 as isize));
        }
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        set_topmost(hwnd, false);
        if IsWindowVisible(hwnd).as_bool() {
            let mut p = a.placement;
            p.showCmd = match SHOW_WINDOW_CMD(p.showCmd as i32) {
                SW_SHOWMAXIMIZED => SW_SHOWMAXIMIZED.0,
                SW_SHOWMINIMIZED => SW_SHOWMINNOACTIVE.0,
                _ => SW_SHOWNOACTIVATE.0,
            } as u32;
            let _ = SetWindowPlacement(hwnd, &p);
        }
        let size = if a.placement.showCmd == SW_SHOWNORMAL.0 as u32 { SWP_NOACTIVATE } else { keep };
        let r = a.rect;
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), r.left, r.top, r.right - r.left, r.bottom - r.top, size);
        let _ = RemovePropW(hwnd, MARK);
    }
}

/// Repairs windows that a crashed run left see-through and on top.
pub fn repair() {
    for hwnd in find_all() {
        unsafe {
            if GetPropW(hwnd, MARK).is_invalid() {
                continue;
            }
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let _ = RemovePropW(hwnd, MARK);
        }
    }
}

fn on_screen(r: &[i32; 4]) -> bool {
    let rect = RECT { left: r[0], top: r[1], right: r[0] + r[2], bottom: r[1] + r[3] };
    r[2] > 200 && r[3] > 200 && !unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_invalid()
}

/// Right side of the monitor with the game.
fn default_rect(game: HWND) -> [i32; 4] {
    let m = unsafe { monitor_rect(game) }.unwrap_or(RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
    side(m.left, m.top, m.right - m.left, m.bottom - m.top)
}

fn side(x: i32, y: i32, w: i32, h: i32) -> [i32; 4] {
    let width = (w / 4).clamp(640, 900).min(w);
    let height = h * 7 / 10;
    [x + w - width - 16, y + h / 20, width, height]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_place() {
        assert_eq!(side(0, 0, 3440, 1440), [2564, 72, 860, 1008]);
        assert_eq!(side(1920, 0, 1920, 1080), [3184, 54, 640, 756]);
    }

    /// Uses a window that is never shown.
    #[test]
    fn window_is_given_back_unchanged() {
        unsafe {
            for start in [WINDOW_EX_STYLE(0), WS_EX_LAYERED] {
                let hwnd = CreateWindowExW(start, w!("STATIC"), w!("Test"), WS_OVERLAPPEDWINDOW, 50, 60, 700, 500, None, None, None, None).unwrap();
                let state = || {
                    let mut r = RECT::default();
                    GetWindowRect(hwnd, &mut r).unwrap();
                    (r, GetWindowLongPtrW(hwnd, GWL_EXSTYLE))
                };
                let before = state();
                let a = attach(hwnd, [100, 100, 640, 700], 180).unwrap();
                let (r, style) = state();
                assert_eq!((r.left, r.top, r.right, r.bottom), (100, 100, 740, 800));
                assert_ne!(style & WS_EX_TOPMOST.0 as isize, 0);
                assert_eq!(style & WS_EX_TRANSPARENT.0 as isize, 0, "must stay clickable");
                let mut alpha = 0;
                GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), None).unwrap();
                assert_eq!(alpha, 180);
                restore(&a);
                assert_eq!(state(), before);
                assert!(GetPropW(hwnd, MARK).is_invalid());
                DestroyWindow(hwnd).unwrap();
            }
        }
    }
}
