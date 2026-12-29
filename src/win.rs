//! Everything that talks to Windows: global hotkeys, window modes, screenshots, autostart.
//! No injection into games and no keyboard hook, only documented window functions.
use crate::{App, Mode, chat_window, hide_button};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

const HK_TOGGLE: i32 = 1;
const HK_SCREENSHOT: i32 = 2;
const HK_CHAT: i32 = 3;
const HK_CHAT_HIDE: i32 = 4;
const MSG_REGISTER: u32 = WM_APP + 1;

fn overlay(app: &App) -> HWND {
    HWND(app.hwnd.load(Ordering::Relaxed) as _)
}

/// Returns false if another instance runs; that one is asked to open its overlay.
/// The handles stay open for the life of the process.
pub fn claim_single_instance() -> Option<HANDLE> {
    unsafe {
        let event = CreateEventW(None, false, false, w!("Local\\ClaudeEverywhereOpen")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = SetEvent(event);
            return None;
        }
        Some(event)
    }
}

/// "Alt+^" to modifiers and virtual key. Single characters follow the active keyboard layout.
pub fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for part in s.split('+').map(str::trim) {
        match part.to_lowercase().as_str() {
            "alt" => mods |= MOD_ALT,
            "strg" | "ctrl" => mods |= MOD_CONTROL,
            "win" => mods |= MOD_WIN,
            "umschalt" | "shift" => mods |= MOD_SHIFT,
            _ if key.is_some() => return None,
            p => key = Some(parse_key(p)?),
        }
    }
    let key = key?;
    // A plain letter as global hotkey would make it impossible to type.
    let function_key = (VK_F1.0 as u32..=VK_F24.0 as u32).contains(&key) || key == VK_PAUSE.0 as u32;
    (function_key || mods.0 & !MOD_SHIFT.0 != 0).then_some((mods, key))
}

fn parse_key(p: &str) -> Option<u32> {
    let vk = match p {
        "leertaste" | "space" => VK_SPACE,
        "tab" => VK_TAB,
        "pause" => VK_PAUSE,
        "einfg" | "insert" => VK_INSERT,
        "pos1" | "home" => VK_HOME,
        "ende" | "end" => VK_END,
        _ => {
            if let Some(n) = p.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
                return (1..=24).contains(&n).then(|| (VK_F1.0 + n - 1) as u32);
            }
            let mut chars = p.encode_utf16();
            let (c, None) = (chars.next()?, chars.next()) else { return None };
            let scan = unsafe { VkKeyScanW(c) };
            return (scan != -1).then_some((scan & 0xff) as u32);
        }
    };
    Some(vk.0 as u32)
}

/// Asks the hotkey thread to use the hotkey from the settings.
pub fn reregister(app: &App) {
    unsafe {
        let _ = PostThreadMessageW(app.hotkey_thread.load(Ordering::Relaxed), MSG_REGISTER, WPARAM(0), LPARAM(0));
    }
}

fn register(app: &App) {
    let (chat, quick) = {
        let s = app.state.lock().unwrap();
        (s.cfg.hotkey.clone(), s.cfg.quick_hotkey.clone())
    };
    let mut errors = Vec::new();
    for (name, id, shift_id) in [(chat, HK_CHAT, HK_CHAT_HIDE), (quick, HK_TOGGLE, HK_SCREENSHOT)] {
        unsafe {
            let _ = UnregisterHotKey(None, id);
            let _ = UnregisterHotKey(None, shift_id);
            let Some((mods, key)) = parse_hotkey(&name) else {
                errors.push(format!("The hotkey \"{name}\" is not valid."));
                continue;
            };
            if RegisterHotKey(None, id, mods | MOD_NOREPEAT, key).is_err() {
                errors.push(format!("\"{name}\" is already in use."));
            }
            if RegisterHotKey(None, shift_id, mods | MOD_SHIFT | MOD_NOREPEAT, key).is_err() {
                errors.push(format!("\"Shift+{name}\" is already in use."));
            }
        }
    }
    app.state.lock().unwrap().hotkey_error = (!errors.is_empty()).then(|| errors.join(" "));
    app.repaint();
}

/// Waits for hotkeys and for a second start of the program.
pub fn hotkey_loop(app: Arc<App>, open_event: isize) {
    let event = HANDLE(open_event as _);
    unsafe {
        app.hotkey_thread.store(GetCurrentThreadId(), Ordering::Relaxed);
        register(&app);
        // Without the button there are still the hotkeys.
        let mut button = hide_button::Button::new().ok();
        let mut raised = std::time::Instant::now();
        loop {
            let interval = if app.attached.lock().unwrap().is_some() || app.mode() == Mode::Notice { 150 } else { 1000 };
            let woke = MsgWaitForMultipleObjects(Some(&[event]), false, interval, QS_ALLINPUT);
            // Once a second, to stay above games that also ask to be topmost.
            let raise_now = raised.elapsed().as_millis() >= 950;
            if raise_now {
                raised = std::time::Instant::now();
            }
            chat_window::tick(&app);
            if woke == WAIT_OBJECT_0 {
                open(&app, false);
            } else if raise_now && app.mode() != Mode::Hidden {
                raise(overlay(&app));
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                match (msg.message, msg.wParam.0 as i32) {
                    (MSG_REGISTER, _) => register(&app),
                    (hide_button::MSG_HIDE, _) => chat_window::hide(&app),
                    (WM_HOTKEY, HK_CHAT) => chat_window::toggle_focus(&app),
                    (WM_HOTKEY, HK_CHAT_HIDE) => chat_window::toggle_visible(&app),
                    (WM_HOTKEY, HK_TOGGLE) => {
                        if app.mode() == Mode::Active && GetForegroundWindow() == overlay(&app) {
                            close(&app, Mode::Hidden);
                        } else {
                            open(&app, false);
                        }
                    }
                    (WM_HOTKEY, HK_SCREENSHOT) => open(&app, true),
                    _ => {
                        DispatchMessageW(&msg);
                    }
                }
            }
            // After the messages, so that it comes and goes together with the chat.
            if let Some(b) = &mut button {
                b.update(&app, raise_now);
            }
        }
    }
}

pub fn raise(hwnd: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
}

/// Gives a window the keyboard and frees the mouse, which games often lock to their window.
pub fn focus(hwnd: HWND) {
    unsafe {
        let front = GetForegroundWindow();
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        // Windows of other programs come to the front with a delay, so wait before trying harder.
        let arrived = || {
            (0..12).any(|_| {
                if GetForegroundWindow() == hwnd {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
                false
            })
        };
        let _ = SetForegroundWindow(hwnd);
        if !arrived() {
            // Windows sometimes refuses; sharing the input queue of the front window for a moment helps.
            let other = GetWindowThreadProcessId(front, None);
            let own = GetCurrentThreadId();
            let _ = AttachThreadInput(own, other, true);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(own, other, false);
            arrived();
        }
        let _ = ClipCursor(None);
    }
}

/// Shows the overlay and gives it the keyboard.
pub fn open(app: &Arc<App>, with_screenshot: bool) {
    let hwnd = overlay(app);
    unsafe {
        let front = GetForegroundWindow();
        if front != hwnd {
            app.previous.store(front.0 as isize, Ordering::Relaxed);
            app.state.lock().unwrap().game = fullscreen_title(front);
        }
        let shot = with_screenshot.then(|| screenshot(app));
        {
            let mut s = app.state.lock().unwrap();
            s.mode = Mode::Active;
            s.focus_input = true;
            match shot {
                Some(Ok(shot)) => s.shot = Some(shot),
                Some(Err(e)) => s.notice = Some(e),
                None => {}
            }
        }
        if let Some([x, y, w, h]) = app.home.lock().unwrap().take() {
            let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        raise(hwnd);
    }
    focus(hwnd);
    app.repaint();
    crate::claude::warm(app);
}

/// Windows draws its own shadow, border and round corners, which would outline the transparent area.
pub fn remove_border(app: &App) {
    let hwnd = overlay(app);
    let (corners, border) = (DWMWCP_DONOTROUND.0, DWMWA_COLOR_NONE);
    let no_shadow = DWMNCRP_DISABLED.0;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_NCRENDERING_POLICY, &no_shadow as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corners as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const _ as _, 4);
    }
}

/// Hides the window once it has painted an empty frame, so old content never flashes up
/// when it is shown the next time. The lock keeps `open` from showing it in between.
pub fn hide_painted(app: &App) {
    let state = app.state.lock().unwrap();
    if state.mode == Mode::Hidden {
        let _ = unsafe { ShowWindow(overlay(app), SW_HIDE) };
    }
}

/// Back to the game: `Hidden` closes the overlay, `Reading` leaves the answer visible.
pub fn close(app: &Arc<App>, mode: Mode) {
    let before = std::mem::replace(&mut app.state.lock().unwrap().mode, mode);
    if before == Mode::Notice {
        if overlay_in_front(app) {
            chat_window::back_to_game(app);
        }
        return app.repaint();
    }
    unsafe {
        let previous = HWND(app.previous.load(Ordering::Relaxed) as _);
        if GetForegroundWindow() == overlay(app) && IsWindow(Some(previous)).as_bool() {
            let _ = SetForegroundWindow(previous);
        }
    }
    app.repaint();
}

/// Shows the cards at the top centre of the screen in use, without taking the focus.
pub fn show_notices(app: &Arc<App>) {
    let hwnd = overlay(app);
    unsafe {
        let mut r = RECT::default();
        if let Some(m) = monitor_rect(GetForegroundWindow())
            && GetWindowRect(hwnd, &mut r).is_ok()
        {
            app.home.lock().unwrap().get_or_insert([r.left, r.top, r.right - r.left, r.bottom - r.top]);
            let x = (m.left + m.right - (r.right - r.left)) / 2;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, m.top + 24, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        }
        app.state.lock().unwrap().mode = Mode::Notice;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    raise(hwnd);
    app.repaint();
}

/// The window is only as high as the cards, so that the game below them stays clickable.
pub fn set_height(app: &App, height: i32) {
    let hwnd = overlay(app);
    let mut r = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut r).is_ok() && r.bottom - r.top != height {
            let _ = SetWindowPos(hwnd, None, 0, 0, r.right - r.left, height, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

pub fn overlay_in_front(app: &App) -> bool {
    unsafe { GetForegroundWindow() == overlay(app) }
}

/// Puts the cursor into the answer line of the card.
pub fn focus_card(app: &App) {
    app.state.lock().unwrap().focus_input = true;
    focus(overlay(app));
    app.repaint();
}

pub fn chime() {
    let _ = unsafe { PlaySoundW(w!("Notification.Default"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
}

/// Title of a window that fills its monitor, which means a game or a fullscreen program.
/// Other titles are not passed on, they could contain private things.
unsafe fn fullscreen_title(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        if ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&class[..n]).as_str()) {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        let m = monitor_rect(hwnd)?;
        if r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom {
            return None;
        }
        let mut title = [0u16; 128];
        let n = GetWindowTextW(hwnd, &mut title) as usize;
        let title = String::from_utf16_lossy(&title[..n]).trim().to_string();
        (!title.is_empty()).then_some(title)
    }
}

pub unsafe fn monitor_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut info).as_bool().then_some(info.rcMonitor)
    }
}

pub struct Shot {
    pub jpeg: Vec<u8>,
    pub preview: image::RgbImage,
}

/// Picture of the monitor with the game, without the overlay itself.
pub fn screenshot(app: &App) -> Result<Shot, String> {
    let hwnd = overlay(app);
    let visible = app.mode() != Mode::Hidden;
    unsafe {
        let target = HWND(app.previous.load(Ordering::Relaxed) as _);
        let m = monitor_rect(target).ok_or("No screen found")?;
        if visible {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        let pixels = capture(m);
        if visible {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
        encode(pixels?)
    }
}

unsafe fn capture(m: RECT) -> Result<image::RgbImage, String> {
    let (w, h) = (m.right - m.left, m.bottom - m.top);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let copied = BitBlt(mem, 0, 0, w, h, Some(screen), m.left, m.top, SRCCOPY);
        SelectObject(mem, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let rows = GetDIBits(mem, bmp, 0, h as u32, Some(bgra.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        copied.map_err(|e| format!("The screenshot failed: {e}"))?;
        if rows == 0 {
            return Err("The screenshot failed".into());
        }
        let rgb = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        image::RgbImage::from_raw(w as u32, h as u32, rgb).ok_or_else(|| "The screenshot failed".into())
    }
}

fn encode(full: image::RgbImage) -> Result<Shot, String> {
    if full.as_raw().iter().all(|&b| b == 0) {
        return Err("The screenshot is black. Please set the game to borderless window mode.".into());
    }
    // Large enough to read game text, small enough to send quickly.
    let shrink = |max: f32| {
        let f = (max / full.width().max(full.height()) as f32).min(1.0);
        let (w, h) = ((full.width() as f32 * f) as u32, (full.height() as f32 * f) as u32);
        image::imageops::resize(&full, w.max(1), h.max(1), image::imageops::FilterType::Triangle)
    };
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88)
        .encode_image(&shrink(1920.0))
        .map_err(|e| e.to_string())?;
    Ok(Shot { jpeg, preview: shrink(240.0) })
}

pub fn date_time() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

/// Ends the program like a click on Quit, also while its window is hidden.
pub fn request_close(app: &App) {
    let _ = unsafe { PostMessageW(Some(overlay(app)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// Windows is signing out or turning off.
pub fn shutting_down() -> bool {
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

/// Asks a running instance to quit, so that it gives a borrowed Claude window back first.
/// If it does not react, it is ended and the window is repaired from here.
pub fn quit_running() {
    unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> windows::core::BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<(HWND, u32)>) };
        let mut title = [0u16; 32];
        let n = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if String::from_utf16_lossy(&title[..n]) == "Claude Everywhere" {
            out.push((hwnd, pid));
        }
        true.into()
    }
    let mut found: Vec<(HWND, u32)> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut found as *mut _ as isize));
        for (hwnd, pid) in found {
            let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
            let Ok(process) = OpenProcess(access, false, pid) else { continue };
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(path.as_mut_ptr()), &mut len).is_ok();
            // Other programs can have the same title, an Explorer window for example.
            if named && String::from_utf16_lossy(&path[..len as usize]).to_lowercase().ends_with("\\claude-everywhere.exe") {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                if WaitForSingleObject(process, 5000) != WAIT_OBJECT_0 {
                    let _ = TerminateProcess(process, 1);
                    WaitForSingleObject(process, 2000);
                }
            }
            let _ = CloseHandle(process);
        }
    }
    chat_window::repair();
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: windows::core::PCWSTR = w!("ClaudeEverywhere");

pub fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else { return };
            let value = HSTRING::from(format!("\"{}\" --background", exe.display()));
            let bytes = (value.len() as u32 + 1) * 2;
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, REG_SZ.0, Some(value.as_ptr() as _), bytes);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("Alt+F10"), Some((MOD_ALT, VK_F10.0 as u32)));
        assert_eq!(parse_hotkey("Strg + Umschalt + Leertaste"), Some((MOD_CONTROL | MOD_SHIFT, VK_SPACE.0 as u32)));
        assert_eq!(parse_hotkey("F9"), Some((HOT_KEY_MODIFIERS(0), VK_F9.0 as u32)));
        assert_eq!(parse_hotkey("alt+c"), Some((MOD_ALT, b'C' as u32)));
        for bad in ["", "Alt", "c", "Shift+c", "Alt+a+b", "Alt+nonsense"] {
            assert_eq!(parse_hotkey(bad), None, "{bad}");
        }
    }
}
