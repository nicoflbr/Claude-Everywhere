<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/wordmark-dark.png">
    <img src="assets/wordmark-light.png" alt="Claude Everywhere" width="460">
  </picture>
</h1>

<p align="center"><b>Keep playing while Claude works. Answer without leaving the game.</b><br>
A small overlay for Windows that tells you when a Claude desktop session is done or has a question, and lets you reply right on top of your game.</p>

<p align="center">
  <a href="https://github.com/nicoflbr/Claude-Everywhere/releases/latest"><img src="https://img.shields.io/github/v/release/nicoflbr/Claude-Everywhere?label=download&color=2ea043&cacheSeconds=3600" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011-0078D6" alt="Windows 11">
  <img src="https://img.shields.io/badge/built%20with-Rust-B7410E" alt="Built with Rust">
  <img src="https://img.shields.io/badge/status-early%20version-orange" alt="Early version">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/nicoflbr/Claude-Everywhere" alt="MIT license"></a>
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#hotkeys">Hotkeys</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#faq">FAQ</a> ·
  <a href="#privacy">Privacy</a>
</p>

<p align="center"><img src="docs/images/cards.png" alt="Two cards: Claude has a question, with a line to type the answer, and Claude is done" width="532"></p>

<p align="center"><sub>Cards as they appear at the top of the screen, with demo data.</sub></p>

> [!NOTE]
> Early version. Cards and sound are confirmed in League of Legends (borderless). Answering from the card and showing the chat were tested with the real Claude app over a borderless fullscreen test window. Other games are untested so far, [reports](https://github.com/nicoflbr/Claude-Everywhere/issues) are welcome.

## Features

- **Know when Claude needs you.** A card and a quiet sound appear when a session is done or asks something. The game keeps the keyboard.
- **Answer like in a game chat.** Click the line in the card, type, press Enter, and you are back in the game. Offered answers can be picked with a button or their number.
- **The whole chat over the game.** One hotkey brings the real window of the Claude app to the front: see-through, always on top, clickable. Hiding it gives the window back with its old size, place and opacity.
- **Quick questions.** A separate small window for a question in between, with a screenshot of the game if you like. The answer stays readable while you play and lets clicks through.
- **Light on the game.** One native program, no browser engine of its own. The process for quick questions ends after 5 idle minutes.

## Quick start

1. **Download** `claude-everywhere-<version>-setup.exe` from the [latest release](https://github.com/nicoflbr/Claude-Everywhere/releases/latest) and run it. No admin rights needed.<br>
   Windows may show *Windows protected your PC* because the installer is not code-signed: click **More info**, then **Run anyway**.
2. **Keep "Always run along" ticked.** The program then starts hidden with Windows and is there whenever you use the Claude app. While idle it uses practically no processor time.
3. **Set your game to borderless or windowed mode**, start a session in the Claude app and play.

**Update:** tick *Update automatically* in the options, click *Check for updates* there, or run the setup of the new version. Settings stay.

- Automatic updates are off until you switch them on. They are installed when you click *Quit* or at the next start with Windows, never while you play.
- A new version is only mentioned in the quick question window, never over the game. *Update now* there installs it at once and starts the program again hidden.
- An update is only used if it matches the SHA-256 checksum that GitHub publishes for it.
- The portable version only tells you and links to the download.

**Uninstall:** Windows Settings, *Apps*, *Claude Everywhere*. It removes the program, its start entry and shortcuts, and asks whether to delete your settings and quick chats too. Your chats in the Claude app are never touched.

Every release also has a portable zip without installer.

On a normal start the quick question window opens; its *Options* hold hotkeys, opacity, model, font size, sound, start with Windows, updates and quit. Add `--background` to start hidden. Starting the program again opens that window of the running one.

**Requirements**

- Windows 11 (developed and tested there)
- The [Claude desktop app](https://claude.com/download) with sessions in its **Code** tab
- For quick questions only: [Claude Code](https://code.claude.com/docs) on the command line, signed in with `claude auth login`

## Hotkeys

The defaults suit a German keyboard, where `^` is the key left of `1`. Both can be changed in the options.

| Keys | Action |
|---|---|
| `Alt` + `^` | With a card: into its answer line. Otherwise, or pressed again: show the chat, then switch between chat and game |
| `Alt` + `Shift` + `^` | Hide the chat or dismiss the cards. The small × next to the chat hides it too |
| `Ctrl` + `Alt` + `^` | Quick question |
| `Ctrl` + `Alt` + `Shift` + `^` | Quick question with a screenshot |
| `Enter` / `Esc` | Send / back to the game without sending |

A finished session is shown for 12 seconds. A question stays as a small line until you answer or dismiss it, or open the chat.

## How it works

```mermaid
flowchart LR
    A["Files of Claude Code<br>(~/.claude, read only)"] -->|status and last message| B[Claude Everywhere]
    B --> C[Card over the game]
    C -->|your answer| D{Right chat open<br>and still waiting?}
    D -->|yes| E[Typed into the Claude app]
    D -->|no| F[Nothing is sent,<br>the card says why]
    B -->|hotkey| G[Window of the Claude app<br>over the game]
```

- **Status:** once a second the program reads the session files that Claude Code writes itself. No hooks, no changed settings.
- **Answers** are entered into the window of the Claude app through Windows UI Automation. Before Enter is pressed, the program checks the id of the open chat, that it still waits, and that the text arrived completely. A draft of yours in the chat is never overwritten.
- **Only in the chat itself:** several questions at once, plans and permission requests. Sessions in a terminal get a card, but no answer line.

> [!IMPORTANT]
> The session files and the inner structure of the Claude app are not documented interfaces. An update of the app can break the cards or the answer line until this project is adapted.

## FAQ

<details>
<summary><b>Can I get banned for using it?</b></summary>
<br>
The program does not touch the game: no injection, no access to its memory or files, no keyboard hook, no input sent to it. It uses ordinary windows and registered hotkeys, and types only into the Claude app. No anti-cheat vendor has reviewed or approved it, so use it at your own judgement.
</details>

<details>
<summary><b>I see nothing over my game.</b></summary>
<br>
Set the game to <b>borderless</b> or <b>windowed</b>. Nothing can be shown over exclusive fullscreen without hooking into the game, which this program deliberately does not do.
</details>

<details>
<summary><b>The hotkeys do nothing in one particular game.</b></summary>
<br>
If the game runs as administrator, Windows may keep keys and focus from normal programs. If another program already uses the same keys, choose others in the options.
</details>

<details>
<summary><b>The hotkey shows a different chat than the card.</b></summary>
<br>
The hotkey shows whatever is open in the Claude app; pick the right chat in its sidebar. An answer typed into a card always goes to the chat named there, or is not sent.
</details>

## Privacy

- No telemetry, no server of its own, no account.
- Updates: only if you switch them on or click *Check for updates*, the program asks GitHub for the latest release and loads the setup from there. GitHub sees your IP address and the program name, nothing else is sent.
- Status and messages of your sessions are read on your PC and only shown there. Answers go into the Claude app.
- Quick questions go to Anthropic through your own Claude Code sign-in, together with the title of the fullscreen window and, if you attached one, a screenshot of the whole monitor. Claude can search and read the web there, but has no access to files or commands.
- Settings and quick chats are plain JSON files in `Documents\Claude-Everywhere`. Claude Code keeps its own copy of the quick chats; the uninstaller offers to delete both.

## Development

Needs [Rust](https://rustup.rs) (current stable version); the installer also needs [Inno Setup 6](https://jrsoftware.org/isinfo.php).

```powershell
cargo test
cargo build --release
powershell -ExecutionPolicy Bypass -File installer\build.ps1   # installer, zip and checksums in target\dist
```

| File | Content |
|---|---|
| `src/watch.rs` | Reads the session status, decides about cards |
| `src/reply.rs` | Delivers an answer to the right chat |
| `src/chat_window.rs` | Borrows the window of the Claude app and gives it back |
| `src/win.rs` | Hotkeys, focus, screenshot, start with Windows |
| `src/ui.rs`, `src/markdown.rs` | Cards and quick question window (egui) |
| `src/claude.rs` | Quick questions through the Claude Code CLI |
| `src/update.rs` | New versions: check, download, start of the setup |
| `src/store.rs` | Settings and saved chats |
| `installer/` | Setup, uninstaller and release files |
| `assets/logo.py` | Draws the logo: a speech bubble with two carets as eyes, like the hotkey `Alt` + `^`. Amber asks, mint is done |

Changes are listed in the [changelog](CHANGELOG.md). `cargo test real_release -- --ignored` checks the update against the real release on GitHub.

For tests, `OVERLAY_DATA_DIR` and `OVERLAY_CLAUDE_DIR` replace the data folder and `~/.claude`.

Bug reports and pull requests are welcome in the [issues](https://github.com/nicoflbr/Claude-Everywhere/issues).

## Legal

Unofficial project, not affiliated with or endorsed by Anthropic. Claude is a trademark of Anthropic.

## License

[MIT](LICENSE). Licenses of the included Rust crates and fonts: [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
