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
/// Like a chat line in a game, the own answer fades soon.
pub const SENT_FOR: Duration = Duration::from_secs(4);
/// After this a question shrinks to one line, but stays until it is answered.
pub const LARGE_FOR: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub session: String,
    pub title: String,
    pub text: String,
    pub ask: Ask,
    /// Id of the chat in the Claude app.
    pub host: String,
    pub since: Instant,
    /// When and what the user answered.
    pub sent: Option<(Instant, String)>,
    pub error: Option<String>,
}

impl Notice {
    /// Only chats of the desktop app have an id there; a session in a terminal has none.
    pub fn can_answer(&self) -> bool {
        self.ask != Ask::InChat && !self.host.is_empty() && self.sent.is_none()
    }
}

/// What the user can do about it.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Finished, a new message can follow.
    Done,
    /// Finished with a question and suggested answers, answered with a normal message.
    Message(Vec<String>),
    /// Open question form with these answers.
    Question(Vec<String>),
    /// Several questions, a plan or a permission: only in the chat itself.
    InChat,
}

#[derive(Clone, Debug, PartialEq)]
struct Session {
    id: String,
    title: String,
    status: String,
    host: String,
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
                host: v["hostSessionId"].as_str().unwrap_or("").into(),
            })
        })
        .collect()
}

pub fn status_of(session: &str) -> Option<String> {
    sessions(&claude_dir()).into_iter().find(|s| s.id == session).map(|s| s.status)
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
            let mut state = app.state.lock().unwrap();
            let app_sending = state.sending;
            state.notices.retain(|n| n.session != s.id || (s.status == "busy" && (n.sent.is_some() || app_sending)));
            drop(state);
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
    let waiting = s.status == "waiting";
    let (mut ask, mut text) = (Ask::Done, String::new());
    // The transcript can be a moment behind the status.
    for _ in 0..8 {
        (ask, text) = last_words(&tail(dir, &s.id), waiting);
        if !waiting || matches!(ask, Ask::Question(_) | Ask::InChat) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if waiting && !matches!(ask, Ask::Question(_) | Ask::InChat) {
        (ask, text) = (Ask::InChat, "Braucht deine Freigabe.".into());
    }
    let sound = {
        let mut state = app.state.lock().unwrap();
        state.notices.push(Notice { session: s.id, title: s.title, text, ask, host: s.host, since: Instant::now(), sent: None, error: None });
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
    let answering = win::overlay_in_front(app);
    let (mode, empty) = {
        let mut s = app.state.lock().unwrap();
        let keep = s.sending || answering;
        s.notices.retain(|n| match &n.sent {
            Some((at, _)) => at.elapsed() < SENT_FOR,
            None => keep || (!seen && (n.ask != Ask::Done || n.since.elapsed() < DONE_FOR)),
        });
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

/// What Claude said last in the current turn, and how the user can answer.
/// A form can only be open while the session waits.
fn last_words(transcript: &str, waiting: bool) -> (Ask, String) {
    let mut text: Option<String> = None;
    let mut answered: Vec<String> = Vec::new();
    for v in transcript.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if v["isSidechain"] == true {
            continue;
        }
        let content = &v["message"]["content"];
        let blocks = content.as_array().into_iter().flatten().rev();
        match v["type"].as_str() {
            Some("assistant") => {
                for block in blocks {
                    let (name, input) = (block["name"].as_str().unwrap_or(""), &block["input"]);
                    let open = waiting && !block["id"].as_str().is_some_and(|id| answered.iter().any(|a| a == id));
                    if name == "AskUserQuestion" && open {
                        let questions = input["questions"].as_array().map_or(&[][..], |q| q);
                        let first = questions.first().unwrap_or(&Value::Null);
                        let single = questions.len() == 1 && first["multiSelect"] != true;
                        let ask = if single { Ask::Question(labels(&first["options"])) } else { Ask::InChat };
                        return (ask, short(first["question"].as_str().unwrap_or("Hat eine Frage")));
                    }
                    if name == "ExitPlanMode" && open {
                        return (Ask::InChat, "Der Plan wartet auf deine Freigabe.".into());
                    }
                    if name.ends_with("wrap_up")
                        && let Some(ask) = input["ask"].as_str()
                    {
                        // Buttons with an action of the app are not answers.
                        return (Ask::Message(labels(&input["actions"])), short(ask));
                    }
                    if text.is_none() {
                        text = block["text"].as_str().map(short);
                    }
                }
            }
            // The user's own message starts the turn; tool results also have this type.
            Some("user") if content.is_string() || content[0]["type"] == "text" => break,
            Some("user") => answered.extend(blocks.filter_map(|b| Some(b["tool_use_id"].as_str()?.to_string()))),
            _ => {}
        }
    }
    (Ask::Done, text.unwrap_or_default())
}

fn labels(options: &Value) -> Vec<String> {
    let options = options.as_array().into_iter().flatten().filter(|o| o["action"].is_null());
    // The app shows this mark as a badge of its own.
    options.filter_map(|o| Some(o["label"].as_str()?.trim_end_matches(" (Recommended)").to_string())).collect()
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
        assert_eq!(last_words(&t.join("\n"), true), (Ask::Done, "Fertig, alles gut.".into()));
        assert_eq!(last_words(&t[..2].join("\n"), true), (Ask::Done, String::new()));
    }

    #[test]
    fn questions() {
        let ask = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{"questions":[{"question":"Rot oder blau?","options":[{"label":"Rot (Recommended)"},{"label":"Blau"}]}]}}]}}"#;
        let question = (Ask::Question(vec!["Rot".into(), "Blau".into()]), "Rot oder blau?".to_string());
        assert_eq!(last_words(&[USER, ask].join("\n"), true), question);
        let several = ask.replace(r#"{"questions":["#, r#"{"questions":[{"question":"Erst das?"},"#);
        assert_eq!(last_words(&[USER, &several].join("\n"), true), (Ask::InChat, "Erst das?".into()));
        // Left open by a turn that is over.
        assert_eq!(last_words(&[USER, ask].join("\n"), false).0, Ask::Done);
        // Answered, and now something else needs a permission.
        let answer = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"Rot"}]}}"#;
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{}}]}}"#;
        assert_eq!(last_words(&[USER, ask, answer, tool].join("\n"), true).0, Ask::Done);
        let wrap = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__ccd_turn__wrap_up","input":{"recap":"r","ask":"Soll ich committen?","actions":[{"action":"commit"},{"label":"Noch nicht"}]}}]}}"#;
        let text = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Fertig."}]}}"#;
        assert_eq!(last_words(&[USER, wrap, RESULT, text].join("\n"), true), (Ask::Message(vec!["Noch nicht".into()]), "Soll ich committen?".into()));
        // An answered question of an earlier turn does not count.
        assert_eq!(last_words(&[ask, RESULT, USER, text].join("\n"), true), (Ask::Done, "Fertig.".into()));
    }
}
