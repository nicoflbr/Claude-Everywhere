//! Sends an answer from a card to its chat in the Claude app, through the accessibility interface
//! of Windows and only what the user typed or clicked. Before Enter is pressed it is checked that
//! the right chat is open, that it still waits for this answer and that the text is in the right field.
use crate::watch::{Ask, Notice};
use crate::{App, chat_window, watch, win};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Text(String),
    /// Position and label of an offered answer.
    Choice(usize, String),
}

impl Answer {
    pub fn label(&self) -> &str {
        match self {
            Answer::Text(t) | Answer::Choice(_, t) => t,
        }
    }
}

struct Item {
    element: IUIAutomationElement,
    kind: UIA_CONTROLTYPE_ID,
    name: String,
    class: String,
    value: String,
}

struct Reader {
    automation: IUIAutomation,
    window: IUIAutomationElement,
}

type Result<T> = std::result::Result<T, String>;

impl Reader {
    fn new(hwnd: HWND) -> windows::core::Result<Self> {
        unsafe {
            let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let window = automation.ElementFromHandle(hwnd)?;
            Ok(Self { automation, window })
        }
    }

    /// Everything the window contains right now, read in one go.
    fn items(&self) -> Vec<Item> {
        let read = || unsafe {
            let cache = self.automation.CreateCacheRequest()?;
            for p in [UIA_NamePropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_ValueValuePropertyId] {
                cache.AddProperty(p)?;
            }
            cache.AddPattern(UIA_ValuePatternId)?;
            let all = self.window.FindAllBuildCache(TreeScope_Descendants, &self.automation.CreateTrueCondition()?, &cache)?;
            let mut out = Vec::new();
            for i in 0..all.Length()? {
                let element = all.GetElement(i)?;
                let value = element
                    .GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .and_then(|p| p.CachedValue())
                    .map(|v| String::from_utf16_lossy(&v))
                    .unwrap_or_default();
                out.push(Item {
                    kind: element.CachedControlType()?,
                    name: element.CachedName().map(|n| String::from_utf16_lossy(&n)).unwrap_or_default(),
                    class: element.CachedClassName().map(|n| String::from_utf16_lossy(&n)).unwrap_or_default(),
                    value,
                    element,
                });
            }
            windows::core::Result::Ok(out)
        };
        read().unwrap_or_default()
    }

    /// Repeats a search, because the app fills its accessibility tree with a delay.
    fn wait<T>(&self, time: Duration, find: impl Fn(&[Item]) -> Option<T>) -> Option<T> {
        let end = Instant::now() + time;
        loop {
            if let Some(hit) = find(&self.items()) {
                return Some(hit);
            }
            if Instant::now() > end {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The address of the page ends with the id of the open chat.
fn shows_chat(items: &[Item], host: &str) -> bool {
    items.iter().any(|i| i.kind == UIA_DocumentControlTypeId && is_address_of(&i.value, host))
}

/// Without an id no chat matches: a wrong chat must never get an answer.
fn is_address_of(url: &str, host: &str) -> bool {
    !host.is_empty() && url.split(['/', '?', '#']).any(|p| p == host)
}

fn is_row_of(name: &str, title: &str) -> bool {
    name.strip_prefix(title).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

pub fn send(app: &Arc<App>, notice: Notice, answer: Answer) {
    {
        let mut s = app.state.lock().unwrap();
        if s.sending {
            return;
        }
        s.sending = true;
        if let Some(n) = s.notices.iter_mut().find(|n| n.session == notice.session) {
            n.error = None;
        }
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let result = deliver(&app, &notice, &answer);
        chat_window::back_to_game(&app);
        {
            let mut s = app.state.lock().unwrap();
            s.sending = false;
            if let Some(n) = s.notices.iter_mut().find(|n| n.session == notice.session) {
                match result {
                    Ok(()) => n.sent = Some((Instant::now(), answer.label().to_string())),
                    Err(e) => n.error = Some(e),
                }
            }
        }
        app.repaint();
    });
}

fn deliver(app: &App, notice: &Notice, answer: &Answer) -> Result<()> {
    if !notice.can_answer() {
        return Err("Dieser Chat geht nur direkt im Fenster.".into());
    }
    if !still_waiting(notice) {
        return Err("Der Chat wartet nicht mehr auf diese Antwort.".into());
    }
    chat_window::with_window(app, |hwnd| {
        win::focus(hwnd);
        let reader = Reader::new(hwnd).map_err(|e| format!("Claude-App nicht lesbar: {e}"))?;
        open_chat(&reader, notice)?;
        match (&notice.ask, answer) {
            (Ask::Question(_), Answer::Choice(index, label)) => choose(&reader, *index, label)?,
            (Ask::Question(_), Answer::Text(text)) => {
                let field = |i: &Item| i.kind == UIA_EditControlTypeId && i.class.contains("question-field");
                write(&reader, hwnd, notice, text, field)?;
            }
            (_, a) => {
                let field = |i: &Item| i.kind == UIA_EditControlTypeId && i.class.contains("ProseMirror");
                write(&reader, hwnd, notice, a.label(), field)?;
            }
        }
        // The chat itself reports whether the answer arrived.
        if arrived(notice, Duration::from_secs(2)) {
            return Ok(());
        }
        let button = reader.items().into_iter().find(|i| i.kind == UIA_ButtonControlTypeId && ["Submit", "Send"].contains(&i.name.as_str()));
        if let Some(b) = button
            && still_waiting(notice)
            && let Ok(p) = unsafe { b.element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
            && unsafe { p.Invoke() }.is_ok()
            && arrived(notice, Duration::from_secs(3))
        {
            return Ok(());
        }
        Err("Nicht bestätigt, bitte im Chat nachsehen.".into())
    })
}

fn still_waiting(n: &Notice) -> bool {
    let wanted = if matches!(n.ask, Ask::Question(_)) { "waiting" } else { "idle" };
    watch::status_of(&n.session).as_deref() == Some(wanted)
}

fn arrived(n: &Notice, time: Duration) -> bool {
    let end = Instant::now() + time;
    while Instant::now() < end {
        if watch::status_of(&n.session).as_deref() == Some("busy") {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn open_chat(reader: &Reader, n: &Notice) -> Result<()> {
    let ready = |items: &[Item]| items.iter().any(|i| i.kind == UIA_DocumentControlTypeId && !i.value.is_empty()).then_some(());
    reader.wait(Duration::from_secs(3), ready).ok_or("Claude-App nicht lesbar.")?;
    if shows_chat(&reader.items(), &n.host) {
        return Ok(());
    }
    let row = reader
        .wait(Duration::from_secs(1), |items| {
            let mut rows = items.iter().filter(|i| i.kind == UIA_HyperlinkControlTypeId && is_row_of(&i.name, &n.title));
            rows.next().map(|i| i.element.clone())
        })
        .ok_or("Chat nicht in der Seitenleiste gefunden, bitte dort öffnen.")?;
    unsafe { row.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).and_then(|p| p.Invoke()) }
        .map_err(|e| format!("Chat lässt sich nicht öffnen: {e}"))?;
    // Two chats can have the same title, the id decides.
    reader
        .wait(Duration::from_secs(5), |items| shows_chat(items, &n.host).then_some(()))
        .ok_or("Der richtige Chat ließ sich nicht öffnen.".into())
}

fn choose(reader: &Reader, index: usize, label: &str) -> Result<()> {
    let row = reader
        .wait(Duration::from_secs(4), |items| {
            let mut rows = items.iter().filter(|i| i.kind == UIA_ButtonControlTypeId && i.class.contains("question-row"));
            rows.nth(index).filter(|i| is_row_of(&i.name, label)).map(|i| i.element.clone())
        })
        .ok_or("Antwort im Chat nicht gefunden.")?;
    unsafe { row.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).and_then(|p| p.Toggle()) }
        .map_err(|e| format!("Antwort lässt sich nicht wählen: {e}"))
}

fn write(reader: &Reader, hwnd: HWND, n: &Notice, text: &str, is_field: impl Fn(&Item) -> bool) -> Result<()> {
    let (field, before) = reader
        .wait(Duration::from_secs(4), |items| items.iter().find(|i| is_field(i)).map(|i| (i.element.clone(), i.value.clone())))
        .ok_or("Eingabefeld im Chat nicht gefunden.")?;
    if !before.trim().is_empty() {
        return Err("Im Chat steht schon ein Entwurf, bitte dort absenden.".into());
    }
    let focused = || unsafe { GetForegroundWindow() == hwnd && field.CurrentHasKeyboardFocus().is_ok_and(|f| f.as_bool()) };
    unsafe { field.SetFocus() }.map_err(|e| e.to_string())?;
    until(Duration::from_secs(1), focused).ok_or("Eingabefeld im Chat bekam keinen Fokus.")?;
    let value = || unsafe {
        let p = field.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?;
        windows::core::Result::Ok(String::from_utf16_lossy(&p.CurrentValue()?))
    };
    // The space at the end closes suggestion lists for "/" and "@", which would catch Enter.
    type_text(&format!("{text} "));
    let complete = until(Duration::from_secs(2), || value().is_ok_and(|v| same_text(&v, text)));
    if complete.is_none() || !focused() || !still_waiting(n) {
        return Err("Text kam nicht vollständig an, nicht abgesendet.".into());
    }
    press(VK_RETURN);
    Ok(())
}

fn until(time: Duration, done: impl Fn() -> bool) -> Option<()> {
    let end = Instant::now() + time;
    loop {
        if done() {
            return Some(());
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Editors return other kinds of spaces than were typed.
fn same_text(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

fn key(vk: VIRTUAL_KEY, unicode: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: vk, wScan: unicode, dwFlags: flags, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

fn type_text(text: &str) {
    let keys: Vec<INPUT> = text
        .encode_utf16()
        .flat_map(|c| [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|f| key(VIRTUAL_KEY(0), c, f)))
        .collect();
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}

fn press(vk: VIRTUAL_KEY) {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    unsafe { SendInput(&[key(vk, scan, KEYBD_EVENT_FLAGS(0)), key(vk, scan, KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_match_whole_titles() {
        assert!(is_row_of("Mein Projekt", "Mein Projekt"));
        assert!(is_row_of("Mein Projekt Awaiting input", "Mein Projekt"));
        assert!(!is_row_of("Mein Projektplan", "Mein Projekt"));
    }

    #[test]
    fn address_needs_the_exact_id() {
        let url = "https://claude.ai/epitaxy/local_1a?x=1";
        assert!(is_address_of(url, "local_1a"));
        assert!(!is_address_of(url, "local_1"));
        assert!(!is_address_of(url, ""));
    }

    #[test]
    fn spaces_do_not_matter() {
        assert!(same_text("ja,\u{a0}mach das \n", "ja, mach das"));
        assert!(!same_text("ja, mach", "ja, mach das"));
    }
}
