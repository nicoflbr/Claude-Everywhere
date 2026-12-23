//! Settings and saved chats, kept as plain JSON in `Documents\Claude-Everywhere`.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub fn data_dir() -> PathBuf {
    // The variable lets tests run without touching the real data.
    if let Some(dir) = std::env::var_os("OVERLAY_DATA_DIR") {
        return dir.into();
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    home.join("Documents").join("Claude-Everywhere")
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Brings the chat of the Claude app over the game; with Shift it is hidden or shown.
    pub hotkey: String,
    /// Opens the small overlay for quick questions; with Shift it attaches a screenshot.
    pub quick_hotkey: String,
    /// Opacity of the Claude app over the game, 0.25 to 1.0.
    pub chat_opacity: f32,
    /// Sound when Claude is done or asks something.
    pub notify_sound: bool,
    /// Last place of the Claude app over the game in pixels: x, y, width, height.
    pub chat_rect: Option<[i32; 4]>,
    pub model: String,
    pub effort: String,
    /// Background opacity while typing, 0.3 to 1.0.
    pub opacity: f32,
    pub font_size: f32,
    /// Window position and size in points; `None` means top right.
    pub pos: Option<[f32; 2]>,
    pub size: [f32; 2],
    /// Path of claude.exe; empty means search the usual places.
    pub claude_path: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Alt+^".into(),
            quick_hotkey: "Strg+Alt+^".into(),
            chat_opacity: 0.75,
            notify_sound: true,
            chat_rect: None,
            model: "sonnet".into(),
            effort: "medium".into(),
            opacity: 0.92,
            font_size: 15.0,
            pos: None,
            size: [460.0, 560.0],
            claude_path: String::new(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        read_json(&data_dir().join("config.json")).unwrap_or_default()
    }

    pub fn save(&self) {
        write_json(&data_dir().join("config.json"), self);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Role {
    User,
    Claude,
    Note,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub text: String,
    #[serde(default)]
    pub screenshot: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Chat {
    /// File name without extension, also sorts the chats by age.
    pub id: String,
    /// Session of the Claude CLI, needed to continue with full context.
    pub session: Option<String>,
    pub messages: Vec<Message>,
}

impl Chat {
    fn dir() -> PathBuf {
        data_dir().join("chats")
    }

    /// The most recent chat, so a restart continues where it stopped.
    pub fn load_latest() -> Self {
        let newest = std::fs::read_dir(Self::dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .max();
        newest.and_then(|p| read_json(&p)).unwrap_or_default()
    }

    pub fn save(&mut self) {
        if self.messages.is_empty() {
            return;
        }
        if self.id.is_empty() {
            let ms = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis());
            self.id = format!("{ms:015}");
        }
        write_json(&Self::dir().join(format!("{}.json", self.id)), self);
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes through a temporary file, so a crash never leaves a half-written one.
fn write_json<T: Serialize>(path: &Path, value: &T) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if let Ok(json) = serde_json::to_vec_pretty(value)
        && std::fs::write(&tmp, json).is_ok()
    {
        let _ = std::fs::rename(&tmp, path);
    }
}
