<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/logo.svg">
    <img src="assets/readme/logo.svg" alt="Afterword" width="300">
  </picture>
</p>

<h3 align="center">Drop a recording. Get beautiful meeting notes. Talk to them with your own AI.</h3>

<p align="center">
  A calm desktop app for what was said, after the meeting. Speaker-labelled transcript, notes that read
  like a good assistant wrote them, and a chat on the model you already have. Local by default.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-1F63F0?style=flat&labelColor=1D1D1F" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%C2%B7%20macOS%20soon-1F63F0?style=flat&labelColor=1D1D1F" alt="Windows now, macOS soon">
  <img src="https://img.shields.io/badge/100%25%20local-by%20default-1F63F0?style=flat&labelColor=1D1D1F" alt="100% local by default">
</p>

<p align="center">
  <img src="assets/readme/hero.svg" alt="Afterword: a recording drops into the window, becomes a transcript with coloured speaker names, folds into a notes card with summary, decisions and action items, and the chat drafts the follow-up email." width="100%">
</p>

> **Early preview.** Windows first, macOS next. Downloads arrive with the first release; until then you can
> [build it from source](#build-from-source).

## How it works

1. **Drop a recording, or record.** Drag in an M4A, MP3, WAV, MP4, MOV, WebM, OGG or Opus file, or press
   Record (also in the tray / menu bar) to capture your microphone and the sound from your computer.
2. **Get the transcript and the notes.** Afterword transcribes on your machine with whisper.cpp, labels who
   spoke, then writes the notes: summary, key points, decisions, action items and open questions.
3. **Talk to the meeting.** Ask anything about it, or tap a quick action: *Draft the follow-up email*,
   *Turn action items into a task list*, *Translate notes to English*.

<p align="center">
  <img src="assets/readme/meeting-en-light.png" alt="A finished meeting in Afterword: title, date, length, language and participants, a summary, key points and decisions on the left, and the speaker-labelled transcript on the right." width="100%">
  <br><sub>A Slovak meeting with the English interface. The notes stay in the meeting’s language. All names and content are sample data.</sub>
</p>

## Features

- **Drop or record.** One drop zone and one round Record button. The tray / menu-bar icon starts and stops a
  recording of any meeting on your computer (system audio + microphone) with a visible recording indicator.
- **Speaker labels.** Local diarization labels *Speaker 1…N*; click a name once to rename that speaker
  everywhere. Click a transcript line to play from there.
- **Notes that look finished.** Title, date, participants, summary, key points, decisions, checkable action
  items with owner and due date, open questions. Export as Markdown or PDF, or copy as rich text.
- **Any language.** Whisper auto-detects the language (or pick one, or *Mixed* for meetings that switch).
  Notes are written in the meeting’s language, and one click regenerates or translates them into another.
  Tested on Slovak and English meetings. The app itself is in English and Slovak.
- **Chat with your own AI.** Local [Ollama](https://ollama.com) is detected automatically and used first.
  Or bring your own key for Claude, OpenAI, Gemini or OpenRouter, or point it at any OpenAI-compatible
  endpoint such as LM Studio. Keys live in the OS keychain, never in plain files.
- **MCP plugin for Claude.** Claude Desktop, Claude Code and any MCP client can read your meetings and act
  on the action items with their own tools. [Set it up](#use-it-from-claude-mcp).

<table>
  <tr>
    <td width="50%"><img src="assets/readme/home-en-light.png" alt="Afterword home: a large Drop a recording zone, a Record a meeting button with the Ctrl Shift R shortcut, and a list of recent meetings."></td>
    <td width="50%"><img src="assets/readme/ask-chat-en-light.png" alt="The Ask drawer next to the notes: a question about the meeting, a grounded answer, and a drafted follow-up email with next steps."></td>
  </tr>
  <tr>
    <td align="center"><sub>Drop a file or record. Recent meetings below.</sub></td>
    <td align="center"><sub>Ask about the meeting; answers are grounded on the transcript and notes.</sub></td>
  </tr>
</table>

<p align="center">
  <img src="assets/readme/real-pill.png" alt="The small floating recording pill: a red dot, elapsed time, a live waveform, pause and stop." width="296">
  <br><sub>While recording, a small pill shows the time and a live waveform.</sub>
</p>

## Use it from Claude (MCP)

Afterword ships a stdio MCP server, `afterword-mcp`, with five tools:

| Tool | What it does |
|---|---|
| `list_meetings` | Your meetings, newest first, with title, date, duration, language and open action items |
| `get_notes` | A meeting’s notes as Markdown, action items as `- [ ]` / `- [x]` |
| `get_transcript` | The transcript as `[mm:ss] Speaker: text` lines, or raw JSON |
| `search_meetings` | Search all meetings (case-, accent- and word-ending-insensitive) |
| `transcribe_file` | Queue an audio or video file for the app to transcribe |

It only reads meeting files; the one thing it writes is a request file in the app’s inbox folder.

**Claude Desktop.** Edit `claude_desktop_config.json` (Windows `%APPDATA%\Claude\claude_desktop_config.json`,
macOS `~/Library/Application Support/Claude/claude_desktop_config.json`) and restart Claude Desktop:

```json
{
  "mcpServers": {
    "afterword": {
      "command": "C:\\path\\to\\afterword-mcp.exe",
      "args": []
    }
  }
}
```

**Claude Code.**

```sh
claude mcp add afterword -- <path>/afterword-mcp
```

By default it reads the app data dir: Windows `%APPDATA%\app.afterword.desktop`, macOS
`~/Library/Application Support/app.afterword.desktop`, Linux `~/.local/share/app.afterword.desktop`
(or the storage folder you chose in Settings). Full details: [`crates/recap-mcp/README.md`](crates/recap-mcp/README.md).

## Privacy

- **Everything runs on your computer by default.** Transcription (whisper.cpp), speaker labels and, with
  Ollama, the notes and the chat. No account and no cloud sync.
- **Paid models only with your own key.** If you choose Claude, OpenAI, Gemini or OpenRouter, the transcript
  and notes for that request go to that provider under your account. Keys are stored in Windows Credential
  Manager or the macOS Keychain.
- **Your meetings are plain files.** One folder per meeting (`meeting.json`, the audio, `notes.md`) in a
  location you choose.
- **Recording consent is your responsibility.** Tell the people in the meeting that you are recording, and
  follow the law where you and they are. Afterword shows this reminder once and keeps a visible indicator
  on while it records.

## Build from source

You need [Node.js 22](https://nodejs.org), [Rust](https://rustup.rs) (stable) and, on Windows, the
[Tauri prerequisites](https://tauri.app/start/prerequisites/). [Ollama](https://ollama.com) is recommended
for local notes and chat.

From the repository folder:

```powershell
npm install
powershell -File scripts/fetch-binaries.ps1 -Dest src-tauri\binaries
npm run tauri dev
```

The default whisper model is large-v3-turbo (multilingual); base and small can be picked in Settings
for speed.

## Status

Early preview. Windows first, macOS next. Downloads are coming with the first release.

## Roadmap

- macOS build (ScreenCaptureKit system audio + microphone, menu-bar app)
- First signed release for Windows
- Czech and German interface (stubs exist), more languages after
- Not planned for v1: calendar integration, bots that join calls, cloud sync, accounts, team sharing

## FAQ

**Does it need the internet?** Not for transcription, speaker labels or local notes. It needs a connection
to download the models once, and when you choose a paid provider.

**Which local model should I use for notes?** Any chat model you run in Ollama. Pick one that fits your
machine.

**Does it join my calls?** No. It records the sound on your own computer (system audio and microphone), so it
works with any meeting app, and nobody sees a bot.

**What about mixed-language meetings?** Choose *Mixed* and each part keeps its own language, for example a
Slovak meeting with an English-speaking client.

**Can Claude act on my action items?** Yes, through the MCP plugin: Claude reads the notes and uses its own
tools (email, tasks, calendar) to follow up.

## Also by the same author

[Cutword](https://github.com/ast3rix-ai/cutword): edit video by deleting words. Cutword shapes what you
say on camera; Afterword keeps what was said in the meeting.

## Contributing and license

Contributions are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md). Afterword is [MIT licensed](LICENSE).
