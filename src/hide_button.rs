//! A small button next to the chat that hides it, for games in which the hotkeys do not arrive.
//! Its clicks never reach the game and never take the keyboard from it.
use crate::{App, chat_window, win};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// Sent to the thread of the button when it was clicked.
pub const MSG_HIDE: u32 = WM_APP + 2;
const GAP: i32 = 6;

pub struct Button {
    hwnd: HWND,
    shown: Option<[i32; 3]>,
}

impl Button {
    /// Hidden at first. Belongs to the calling thread, which has to dispatch its messages.
    pub fn new() -> windows::core::Result<Self> {
        let class = w!("ClaudeEverywhereHide");
        unsafe {
            let info = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_HAND)?,
                ..Default::default()
            };
            RegisterClassW(&info); // fails harmlessly if it is registered already
            let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
            // No title: other instances look for windows by theirs.
            let hwnd = CreateWindowExW(style, class, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, None, None)?;
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 215, LWA_ALPHA)?;
            Ok(Self { hwnd, shown: None })
        }
    }

    /// Follows the chat, and hides together with it.
    pub fn update(&mut self, app: &App, raise: bool) {
        let place = chat_window::shown_rect(app).and_then(|(chat, r)| {
            let m = unsafe { win::monitor_rect(chat) }?;
            Some(place(r, m, size(m.bottom - m.top)))
        });
        if place != self.shown {
            unsafe {
                if let Some([x, y, size]) = place {
                    if self.shown.map(|s| s[2]) != Some(size) {
                        // The window owns the region from here on.
                        SetWindowRgn(self.hwnd, Some(CreateEllipticRgn(0, 0, size + 1, size + 1)), true);
                    }
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, size, size, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                } else {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            self.shown = place;
        } else if raise && place.is_some() {
            win::raise(self.hwnd);
        }
    }
}

impl Drop for Button {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

fn size(screen_height: i32) -> i32 {
    (screen_height / 36).clamp(28, 64)
}

/// [x, y, size]: left of the chat, otherwise right of it, otherwise inside at the top, away from its own buttons.
fn place(chat: RECT, monitor: RECT, size: i32) -> [i32; 3] {
    let y = chat.top.clamp(monitor.top, (monitor.bottom - size).max(monitor.top));
    let x = if chat.left - GAP - size >= monitor.left {
        chat.left - GAP - size
    } else if chat.right + GAP + size <= monitor.right {
        chat.right + GAP
    } else {
        (chat.left + chat.right - size) / 2
    };
    [x, y, size]
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // The game keeps the keyboard.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONUP => {
                let _ = PostThreadMessageW(GetCurrentThreadId(), MSG_HIDE, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// A light cross on the dark blue of the other windows.
unsafe fn paint(hwnd: HWND) {
    let rgb = |r: u32, g: u32, b: u32| COLORREF(r | g << 8 | b << 16);
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        let brush = CreateSolidBrush(rgb(24, 31, 47));
        FillRect(dc, &r, brush);
        let _ = DeleteObject(brush.into());
        let pen = CreatePen(PS_SOLID, (r.right / 12).max(2), rgb(242, 244, 248));
        let old = SelectObject(dc, pen.into());
        let (a, b) = (r.right / 3, r.right - r.right / 3);
        for (from, to) in [(a, b), (b, a)] {
            let _ = MoveToEx(dc, from, a, None);
            let _ = LineTo(dc, to, b);
        }
        SelectObject(dc, old);
        let _ = DeleteObject(pen.into());
        let _ = EndPaint(hwnd, &ps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };

    #[test]
    fn beside_the_chat_and_on_the_screen() {
        let at = |left, top, right, bottom| place(RECT { left, top, right, bottom }, SCREEN, 30);
        assert_eq!(at(1264, 54, 1904, 810), [1228, 54, 30]);
        assert_eq!(at(0, 54, 640, 810), [646, 54, 30]);
        assert_eq!(at(-8, -8, 1928, 1088), [945, 0, 30], "maximized");
        let second = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };
        assert_eq!(place(RECT { left: 1925, top: 10, right: 2600, bottom: 800 }, second, 30), [2606, 10, 30], "not on the screen next to it");
        assert_eq!([size(720), size(1080), size(1440), size(4000)], [28, 30, 40, 64]);
    }

    /// The window is never shown.
    #[test]
    fn click_asks_to_hide_without_taking_the_focus() {
        let b = Button::new().unwrap();
        unsafe {
            assert!(!IsWindowVisible(b.hwnd).as_bool());
            assert_ne!(GetWindowLongPtrW(b.hwnd, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize, 0);
            assert_eq!(SendMessageW(b.hwnd, WM_MOUSEACTIVATE, None, None).0, MA_NOACTIVATE as isize);
            SendMessageW(b.hwnd, WM_LBUTTONUP, None, None);
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, None, MSG_HIDE, MSG_HIDE, PM_REMOVE).as_bool());
        }
    }
}
