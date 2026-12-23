# Claude Everywhere

Brings the chat of the Claude desktop app on top of any borderless game: see-through, always on top, clickable. Unofficial Windows tool, not affiliated with Anthropic, written in Rust (eframe/egui).

- `Alt+^` puts the cursor into the answer line of a card. Without a card, or pressed again, it shows the window of the Claude app with the open chat, then switches the keyboard between chat and game. `Alt+Shift+^` hides it and gives the window back unchanged.
- While you play, a card at the top of the screen and a sound tell you when a chat is done or asks something. This only reads the files Claude Code writes itself (`~/.claude/sessions` for the status, `~/.claude/projects` for the text). `OVERLAY_CLAUDE_DIR` overrides the folder for tests.
- Answer right in the card: click the line (or `Alt+^`), type, `Enter`. A number or a button picks an offered answer. The text is typed into the Claude app through UI Automation, only after checking that the right chat is open and still waits. Several questions at once, plans and permissions are answered in the chat itself.
- `Ctrl+Alt+^` opens a small overlay for quick questions in a separate chat, with Shift it attaches a screenshot. `Esc` returns to the game and leaves the answer visible (click-through).
- The quick overlay uses the installed Claude Code CLI with its own login (`claude auth login`). Claude only gets web search and web fetch, no file or command access.
- No injection, no keyboard hook. Exclusive fullscreen is not supported, use borderless.
- The CLI process ends after 5 idle minutes; the chat is resumed with the next question.
- Data: `Documents\Claude-Everywhere` (`config.json`, `chats\`). `OVERLAY_DATA_DIR` overrides it for tests.

Build: `cargo build --release`. Start hidden: `claude-everywhere.exe --background`.
