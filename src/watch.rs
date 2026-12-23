//! Notices when a chat in the Claude app is done or waits for the user.
//! Only reads the status and transcript files that Claude Code writes itself.
use crate::{App, Mode, chat_window, win};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Enough for the end of a turn, transcripts themselves can have many megabytes.
const TAIL: u64 = 512 * 1024;
const DONE_FOR: Duration = Duration::from_secs(12);
/// After this a question shrinks to one line, but stays until it is answered.
pub const LARGE_FOR: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub session: String,
    pub title: String,
    pub text: String,
    pub question: bool,
    pub since: Instant,
}

#[derive(Clone, Debug, PartialEq)]
struct Session {
    id: String,
    title: String,
    status: String,
}

fn claude_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OVERLAY_CLAUDE_DIR") {
        return dir.into();
    }
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join(".claude")
}

fn sessions(dir: &Path) -> Vec<Session> {
    let own = crate::store::data_dir();
    std::fs::read_dir(dir.join("sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        // A file that is being written right now does not parse and is read again a second later.
        .filter_map(|e| serde_json::from_slice::<Value>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|v| v["kind"] == "interactive" && !Path::new(v["cwd"].as_str().unwrap_or("")).starts_with(&own))
        .filter_map(|v| {
            Some(Session {
                id: v["sessionId"].as_str()?.into(),
                title: v["name"].as_str().unwrap_or("Claude").into(),
                status: v["status"].as_str()?.into(),
            })
        })
        .collect()
}

pub fn run(app: Arc<App>) {
    let dir = claude_dir();
    let mut known: HashMap<String, String> = HashMap::new();
    loop {
        for s in sessions(&dir) {
            let before = known.insert(s.id.clone(), s.status.clone());
            if before.as_deref() == Some(s.status.as_str()) {
                continue;
            }
            // Working again means that it was answered.
            app.state.lock().unwrap().notices.retain(|n| n.session != s.id);
            // The first look only sets the starting point.
            if before.is_some() && s.status != "busy" && !chat_window::in_front() {
                notify(&app, &dir, s);
            }
        }
        upkeep(&app);
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn notify(app: &Arc<App>, dir: &Path, s: Session) {
    let (asks, text) = last_words(&tail(dir, &s.id));
    let question = asks || s.status == "waiting";
    let sound = {
        let mut state = app.state.lock().unwrap();
        state.notices.push(Notice { session: s.id, title: s.title, text, question, since: Instant::now() });
        state.cfg.notify_sound
    };
    if sound {
        win::chime();
    }
    if app.mode() == Mode::Hidden {
        win::show_notices(app);
    }
}

fn upkeep(app: &Arc<App>) {
    let seen = chat_window::in_front();
    let (mode, empty) = {
        let mut s = app.state.lock().unwrap();
        s.notices.retain(|n| !seen && (n.question || n.since.elapsed() < DONE_FOR));
        (s.mode, s.notices.is_empty())
    };
    if mode == Mode::Notice {
        if empty {
            win::close(app, Mode::Hidden);
        } else {
            app.repaint();
        }
    }
}

/// The end of the transcript of a session.
fn tail(dir: &Path, id: &str) -> String {
    let name = format!("{id}.jsonl");
    let file = std::fs::read_dir(dir.join("projects")).into_iter().flatten().flatten().map(|e| e.path().join(&name)).find(|p| p.exists());
    let mut bytes = Vec::new();
    if let Some(mut f) = file.and_then(|p| std::fs::File::open(p).ok()) {
        let len = f.metadata().map_or(0, |m| m.len());
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(TAIL)));
        let _ = f.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What Claude said last in the current turn, and whether it is a question to the user.
fn last_words(transcript: &str) -> (bool, String) {
    let mut text = None;
    for v in transcript.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if v["isSidechain"] == true {
            continue;
        }
        let content = &v["message"]["content"];
        match v["type"].as_str() {
            Some("assistant") => {
                for block in content.as_array().into_iter().flatten().rev() {
                    let (name, input) = (block["name"].as_str().unwrap_or(""), &block["input"]);
                    if name == "AskUserQuestion" && text.is_none() {
                        return (true, short(input["questions"][0]["question"].as_str().unwrap_or("Hat eine Frage")));
                    }
                    if name == "ExitPlanMode" && text.is_none() {
                        return (true, "Der Plan wartet auf deine Freigabe.".into());
                    }
                    if name.ends_with("wrap_up")
                        && let Some(ask) = input["ask"].as_str()
                    {
                        return (true, short(ask));
                    }
                    if text.is_none() {
                        text = block["text"].as_str().map(short);
                    }
                }
            }
            // The user's own message starts the turn; tool results also have this type.
            Some("user") if content.is_string() || content[0]["type"] == "text" => break,
            _ => {}
        }
    }
    (false, text.unwrap_or_default())
}

fn short(text: &str) -> String {
    let clean = text.replace(['*', '`', '#'], "");
    let one_line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = one_line.chars().take(180).collect();
    if out.len() < one_line.len() {
        out.push_str(" ...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = r#"{"type":"user","message":{"content":"Mach mal"}}"#;
    const RESULT: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"x"}]}}"#;

    #[test]
    fn finished_turn() {
        let t = [
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Alte Antwort"}]}}"#,
            USER,
            RESULT,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"**Fertig**,\n alles `gut`."}]}}"#,
            r#"{"type":"last-prompt"}"#,
        ];
        assert_eq!(last_words(&t.join("\n")), (false, "Fertig, alles gut.".into()));
        assert_eq!(last_words(&t[..2].join("\n")), (false, String::new()));
    }

    #[test]
    fn questions() {
        let ask = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"AskUserQuestion","input":{"questions":[{"question":"Rot oder blau?"}]}}]}}"#;
        assert_eq!(last_words(&[USER, ask].join("\n")), (true, "Rot oder blau?".into()));
        let wrap = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__ccd_turn__wrap_up","input":{"recap":"r","ask":"Soll ich committen?"}}]}}"#;
        let text = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Fertig."}]}}"#;
        assert_eq!(last_words(&[USER, wrap, RESULT, text].join("\n")), (true, "Soll ich committen?".into()));
        // An answered question of an earlier turn does not count.
        assert_eq!(last_words(&[ask, RESULT, USER, text].join("\n")), (false, "Fertig.".into()));
    }
}
