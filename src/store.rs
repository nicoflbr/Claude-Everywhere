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

/// For files that can be loaded again. Not in the documents, which are often synchronized.
pub fn cache_dir() -> PathBuf {
    match std::env::var_os("LOCALAPPDATA") {
        Some(dir) if std::env::var_os("OVERLAY_DATA_DIR").is_none() => PathBuf::from(dir).join("Claude-Everywhere"),
        _ => data_dir(),
    }
}

/// Removes settings and quick chats, also the copies Claude Code keeps of these chats.
/// Files of others in the folder stay.
pub fn remove_data() {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    remove_data_in(&data_dir(), &home.join(".claude").join("projects"));
}

fn remove_data_in(dir: &Path, projects: &Path) {
    // Claude Code names the folder after the working directory, with "-" for everything but letters and digits.
    let work = dir.join("work").display().to_string();
    let name: String = work.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let _ = std::fs::remove_dir_all(projects.join(name));
    let _ = std::fs::remove_file(dir.join("config.json"));
    let _ = std::fs::remove_dir_all(dir.join("chats"));
    let _ = std::fs::remove_dir_all(dir.join("work"));
    let _ = std::fs::remove_dir(dir);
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
    /// Looks for new versions on GitHub and installs them by itself.
    pub auto_update: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Alt+^".into(),
            quick_hotkey: "Ctrl+Alt+^".into(),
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
            auto_update: false,
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let mut cfg: Self = read_json(&data_dir().join("config.json")).unwrap_or_default();
        // Versions before 0.3 wrote German key names.
        for key in [&mut cfg.hotkey, &mut cfg.quick_hotkey] {
            *key = key.replace("Strg", "Ctrl").replace("Umschalt", "Shift");
        }
        cfg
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

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes through a temporary file, so a crash never leaves a half-written one.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> bool {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    serde_json::to_vec_pretty(value).is_ok_and(|json| std::fs::write(&tmp, json).is_ok()) && std::fs::rename(&tmp, path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_are_off_until_the_user_wants_them() {
        let old: Config = serde_json::from_str(r#"{ "model": "opus" }"#).unwrap();
        assert!(!old.auto_update && !Config::default().auto_update);
    }

    #[test]
    fn remove_data_leaves_other_files() {
        let base = std::env::temp_dir().join(format!("claude-everywhere-test-{}", std::process::id()));
        let (dir, projects) = (base.join("Data"), base.join("projects"));
        let name: String = dir.join("work").display().to_string().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        for d in [dir.join("chats"), dir.join("work"), projects.join(name), projects.join("other")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        std::fs::write(dir.join("mine.txt"), "x").unwrap();
        remove_data_in(&dir, &projects);
        let left = |d: &Path| std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
        assert_eq!(left(&dir), ["mine.txt"]);
        assert_eq!(left(&projects), ["other"]);
        std::fs::remove_file(dir.join("mine.txt")).unwrap();
        remove_data_in(&dir, &projects);
        assert!(!dir.exists());
        std::fs::remove_dir_all(base).unwrap();
    }
}
