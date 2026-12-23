//! Talks to the official Claude Code CLI, which uses the user's own login.
//! One process stays open during a chat, so follow-up questions skip the start-up time.
use crate::App;
use crate::store::{Message, Role};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
/// The CLI needs a few hundred MB, so it is closed when nobody is chatting.
const IDLE: Duration = Duration::from_secs(300);

const SYSTEM_PROMPT: &str = "Du bist Claude und antwortest in einem kleinen Overlay, das über einem laufenden Spiel oder Programm liegt. \
Der Nutzer liest nebenbei: Beginne mit der Antwort, bleib bei wenigen kurzen Sätzen oder einer kurzen Liste, außer er will mehr. \
Antworte in der Sprache der Frage. Nutze nur einfaches Markdown (fett, Listen, Code), keine Tabellen und keine Gedankenstriche. \
Bei Fragen zu Spielen, Patches, Builds oder anderem, das sich ändert, suche im Web, statt zu raten. Wenn du etwas nicht sicher weißt, sag es. \
Der Kontextblock am Anfang einer Nachricht kommt vom Overlay, nicht vom Nutzer; erwähne ihn nicht.";

struct Process {
    child: Child,
    stdin: ChildStdin,
    last_used: Instant,
}

#[derive(Default)]
struct Inner {
    process: Option<Process>,
    /// Counts processes, so output of a stopped one is ignored.
    generation: u64,
}

#[derive(Default)]
pub struct Backend {
    inner: Mutex<Inner>,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Session(String),
    TextStart,
    Text(String),
    Tool(String),
    Done(Option<String>),
}

/// Translates one output line of the CLI. Unknown lines are ignored on purpose.
pub fn parse(line: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v["parent_tool_use_id"].is_string() {
        return None;
    }
    match v["type"].as_str()? {
        "system" if v["subtype"] == "init" => Some(Event::Session(v["session_id"].as_str()?.into())),
        "stream_event" => {
            let e = &v["event"];
            match e["type"].as_str()? {
                "content_block_start" => match e["content_block"]["type"].as_str()? {
                    "text" => Some(Event::TextStart),
                    "tool_use" => Some(Event::Tool(e["content_block"]["name"].as_str()?.into())),
                    _ => None,
                },
                "content_block_delta" => Some(Event::Text(e["delta"]["text"].as_str()?.into())),
                _ => None,
            }
        }
        "result" => {
            let failed = v["is_error"] == true || v["subtype"].as_str().is_some_and(|s| s != "success");
            Some(Event::Done(failed.then(|| {
                let first = v["errors"][0].as_str();
                v["result"].as_str().or(first).unwrap_or("Unbekannter Fehler der Claude CLI").to_string()
            })))
        }
        _ => None,
    }
}

fn find_cli(configured: &str) -> PathBuf {
    if !configured.is_empty() {
        return configured.into();
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let native = home.join(".local").join("bin").join("claude.exe");
    if native.exists() { native } else { "claude.exe".into() }
}

fn friendly(error: &str) -> String {
    let e = error.to_lowercase();
    if e.contains("/login") || e.contains("authentication") || e.contains("oauth") || e.contains("api key") {
        format!("Claude ist nicht angemeldet. Im Terminal `claude auth login` ausführen.\n{error}")
    } else {
        error.to_string()
    }
}

/// Starts the CLI ahead of the first question, in the background.
pub fn warm(app: &Arc<App>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut inner = app.backend.inner.lock().unwrap();
        // A failure shows up again, with a message, when a question is sent.
        let _ = ensure(&app, &mut inner);
    });
}

/// Sends a question. The answer arrives in `app.state` while it is being written.
pub fn send(app: &Arc<App>, text: String, context: String, jpeg: Option<Vec<u8>>) {
    {
        let mut s = app.state.lock().unwrap();
        s.chat.messages.push(Message { role: Role::User, text: text.clone(), screenshot: jpeg.is_some() });
        s.chat.save();
        s.busy = true;
        s.answering = false;
        s.status = "denkt nach".into();
    }
    let mut content = Vec::new();
    if let Some(j) = jpeg {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(j);
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": data}}));
    }
    content.push(json!({"type": "text", "text": format!("<kontext>{context}</kontext>\n{text}")}));
    let line = json!({"type": "user", "message": {"role": "user", "content": content}}).to_string();
    let app = app.clone();
    std::thread::spawn(move || write(&app, line));
}

fn write(app: &Arc<App>, line: String) {
    let mut inner = app.backend.inner.lock().unwrap();
    app.state.lock().unwrap().unanswered = Some(line.clone());
    let result = ensure(app, &mut inner).and_then(|()| {
        let p = inner.process.as_mut().expect("process was just started");
        p.last_used = Instant::now();
        writeln!(p.stdin, "{line}").and_then(|()| p.stdin.flush()).map_err(|e| e.to_string())
    });
    drop(inner);
    if let Err(e) = result {
        finish(app, Some(e));
    }
}

/// Stops the current answer.
pub fn stop(app: &Arc<App>) {
    shutdown(app);
    let mut s = app.state.lock().unwrap();
    if s.busy {
        s.busy = false;
        s.unanswered = None;
        s.chat.messages.push(Message { role: Role::Note, text: "Abgebrochen".into(), screenshot: false });
        s.chat.save();
    }
}

/// Ends the CLI process; the next question starts a new one and resumes the session.
pub fn shutdown(app: &Arc<App>) {
    let mut inner = app.backend.inner.lock().unwrap();
    inner.generation += 1;
    if let Some(mut p) = inner.process.take() {
        let _ = p.child.kill();
        let _ = p.child.wait();
    }
}

pub fn idle_loop(app: Arc<App>) {
    loop {
        std::thread::sleep(Duration::from_secs(30));
        let busy = app.state.lock().unwrap().busy;
        let idle = app.backend.inner.lock().unwrap().process.as_ref().is_some_and(|p| p.last_used.elapsed() > IDLE);
        if idle && !busy {
            shutdown(&app);
        }
    }
}

fn ensure(app: &Arc<App>, inner: &mut Inner) -> Result<(), String> {
    if let Some(p) = &mut inner.process {
        if matches!(p.child.try_wait(), Ok(None)) {
            return Ok(());
        }
        inner.process = None;
    }
    let (cfg, session) = {
        let s = app.state.lock().unwrap();
        (s.cfg.clone(), s.chat.session.clone())
    };
    // An empty folder of its own: no project files, no project instructions.
    let dir = crate::store::data_dir().join("work");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let mut cmd = Command::new(find_cli(&cfg.claude_path));
    // Variables of a surrounding Claude session would redirect the login; the user's token stays.
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy().to_uppercase();
        if (k.starts_with("CLAUDE") || k.starts_with("ANTHROPIC")) && k != "CLAUDE_CODE_OAUTH_TOKEN" {
            cmd.env_remove(&key);
        }
    }
    cmd.current_dir(dir)
        .args(["-p", "--input-format", "stream-json", "--output-format", "stream-json"])
        .args(["--include-partial-messages", "--verbose"])
        .args(["--model", &cfg.model, "--effort", &cfg.effort])
        // Web only: neither a web page nor a screenshot can make Claude touch files or run programs.
        .args(["--tools", "WebSearch,WebFetch", "--allowedTools", "WebSearch,WebFetch"])
        .args(["--strict-mcp-config", "--setting-sources", ""])
        .args(["--system-prompt", SYSTEM_PROMPT]);
    if let Some(id) = &session {
        cmd.args(["--resume", id]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .spawn()
        .map_err(|e| format!("Claude Code CLI nicht startbar ({e}). Pfad in config.json unter claude_path eintragen."))?;

    let stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    inner.generation += 1;
    let generation = inner.generation;
    inner.process = Some(Process { child, stdin, last_used: Instant::now() });

    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let app = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(event) = parse(&line) {
                if app.backend.inner.lock().unwrap().generation != generation {
                    return;
                }
                handle(&app, event);
            }
        }
        let errors = errors.join().unwrap_or_default();
        {
            let mut inner = app.backend.inner.lock().unwrap();
            if inner.generation != generation {
                return;
            }
            inner.process = None;
        }
        if app.state.lock().unwrap().busy {
            let e = errors.trim();
            finish(&app, Some(if e.is_empty() { "Die Claude CLI wurde unerwartet beendet.".into() } else { e.into() }));
        }
    });
    Ok(())
}

fn handle(app: &Arc<App>, event: Event) {
    match event {
        Event::Done(error) => return finish(app, error),
        Event::Session(id) => app.state.lock().unwrap().new_session = Some(id),
        Event::Tool(name) => {
            app.state.lock().unwrap().status = match name.as_str() {
                "WebSearch" => "sucht im Web".into(),
                "WebFetch" => "liest eine Webseite".into(),
                _ => "arbeitet".into(),
            }
        }
        Event::TextStart => {
            let mut s = app.state.lock().unwrap();
            if s.busy {
                if !s.answering {
                    s.answering = true;
                    s.chat.messages.push(Message { role: Role::Claude, text: String::new(), screenshot: false });
                } else if let Some(m) = s.chat.messages.last_mut() {
                    m.text.push_str("\n\n");
                }
                s.status = "schreibt".into();
            }
        }
        Event::Text(t) => {
            let mut s = app.state.lock().unwrap();
            if s.busy && s.answering && let Some(m) = s.chat.messages.last_mut() {
                m.text.push_str(&t);
            }
        }
    }
    app.repaint();
}

fn finish(app: &Arc<App>, error: Option<String>) {
    let mut s = app.state.lock().unwrap();
    if !s.busy {
        // For example a failed start ahead of the first question.
        return;
    }
    let line = s.unanswered.take();
    if let Some(e) = &error
        && e.contains("No conversation found")
        && s.chat.session.take().is_some()
        && let Some(line) = line
    {
        s.chat.messages.push(Message {
            role: Role::Note,
            text: "Der alte Verlauf ist bei Claude nicht mehr vorhanden, es geht ohne ihn weiter.".into(),
            screenshot: false,
        });
        drop(s);
        shutdown(app);
        return write(app, line);
    }
    s.busy = false;
    match error {
        Some(e) => s.chat.messages.push(Message { role: Role::Note, text: friendly(&e), screenshot: false }),
        // Only a finished answer proves that the session can be resumed.
        None => {
            if let Some(id) = s.new_session.take() {
                s.chat.session = Some(id);
            }
        }
    }
    s.chat.save();
    drop(s);
    if let Some(p) = &mut app.backend.inner.lock().unwrap().process {
        p.last_used = Instant::now();
    }
    app.repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_lines() {
        assert_eq!(parse(r#"{"type":"system","subtype":"init","session_id":"s1"}"#), Some(Event::Session("s1".into())));
        assert_eq!(
            parse(r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"La"}},"parent_tool_use_id":null}"#),
            Some(Event::Text("La".into()))
        );
        assert_eq!(
            parse(r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","name":"WebSearch"}}}"#),
            Some(Event::Tool("WebSearch".into()))
        );
        assert_eq!(parse(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"x"}}}"#), None);
        assert_eq!(parse("kein json"), None);
    }

    #[test]
    fn results() {
        assert_eq!(parse(r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#), Some(Event::Done(None)));
        assert_eq!(parse(r#"{"type":"result","subtype":"success","is_error":true,"result":"Limit"}"#), Some(Event::Done(Some("Limit".into()))));
        assert_eq!(
            parse(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["No conversation found"]}"#),
            Some(Event::Done(Some("No conversation found".into())))
        );
    }
}
