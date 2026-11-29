# afterword-mcp (crate `recap-mcp`)

A stdio [MCP](https://modelcontextprotocol.io) server that lets Claude Desktop, Claude Code and
any other MCP client read your Afterword meetings and queue new recordings for transcription.
Built on the official Rust SDK (`rmcp` 3.x). It only reads meeting files; the one thing it
writes is a request file in the inbox (below). The installer puts `afterword-mcp(.exe)` next to
the app; Settings → "Use Afterword in Claude" shows its path and a ready-to-paste config.

## Build

```sh
cargo build --release -p recap-mcp   # → target/release/afterword-mcp(.exe) (workspace root)
```

## Where it looks for meetings

1. `AFTERWORD_DATA_DIR` (or the older `RECAP_DATA_DIR`), if set.
2. Otherwise the `storageDir` from the app's `settings.json` (in the app config dir), if set.
3. Otherwise the app data dir: Windows `%APPDATA%\app.afterword.desktop`, macOS
   `~/Library/Application Support/app.afterword.desktop`, Linux `~/.local/share/app.afterword.desktop`.

Meetings are read through `recap_core::list_meetings` / `load_meeting`
(`<data_dir>/meetings/<id>/meeting.json`). The server prints its data dir to stderr on start.

## Add it to Claude Desktop

Edit `claude_desktop_config.json` (Windows `%APPDATA%\Claude\claude_desktop_config.json`, macOS
`~/Library/Application Support/Claude/claude_desktop_config.json`) and restart Claude Desktop:

```json
{
  "mcpServers": {
    "afterword": {
      "command": "C:\\Users\\YOU\\AppData\\Local\\Afterword\\afterword-mcp.exe",
      "args": []
    }
  }
}
```

macOS: `"command": "/Applications/Afterword.app/Contents/MacOS/afterword-mcp"` (or the cargo build path).
To point at another folder add `"env": { "AFTERWORD_DATA_DIR": "D:\\Meetings" }`.

## Add it to Claude Code

```sh
claude mcp add afterword -- <path>/afterword-mcp
# all projects, custom folder:
claude mcp add afterword --scope user --env AFTERWORD_DATA_DIR=/path/to/data -- <path>/afterword-mcp
```

## Tools

| Tool | Arguments | Returns |
|---|---|---|
| `list_meetings` | `limit?` | JSON array, newest first: `id`, `title`, `date` (createdAt, ISO 8601), `durationSec`, `duration` (`mm:ss`), `status`, `language`, `hasNotes`, `openActionItems` |
| `get_notes` | `id` | Notes as Markdown (headings in the notes' language; action items as `- [ ]`/`- [x]` with owner and due) |
| `get_transcript` | `id`, `format?` = `text` \| `json` | `text`: header + `[mm:ss] Speaker: text` lines (consecutive segments of one speaker merged). `json`: the raw `Transcript` |
| `search_meetings` | `query`, `limit?` (10) | JSON array of `{id, title, date, score, matches[]}`; case-, accent- and word-ending-insensitive; meetings containing all terms first |
| `transcribe_file` | `path` (absolute), `language?`, `title?` | Queues the file for the app (see inbox). Waits up to 8 s for the app's answer: `{"status":"accepted","meetingId"}`, or `{"status":"queued","requestId","expectedMeetingId","requestFile"}` when the app is not running; a rejection or a bad path is a tool error (`isError: true`) |

Unknown or malformed ids are tool errors, never path traversals (ids may contain only
`A–Z a–z 0–9 - _ .` and cannot start with a dot).

## Inbox contract (afterword-mcp → app)

The app's watcher (`src-tauri/src/inbox.rs`) implements the app side; this is the full contract.

**Folder:** `<data_dir>/inbox/` (same data dir as the meetings, so a custom `storageDir` moves it too).

**Request** — afterword-mcp writes `<request-id>.json` atomically (writes `<request-id>.json.tmp`,
then renames). `request-id` = `mcp-<unix-ms>-<4 hex>`. Body (UTF-8 JSON):

```json
{
  "path": "C:\\Users\\me\\Downloads\\call.m4a",
  "meetingId": "2026-11-29-2224-2624",
  "requestedAt": "2026-11-29T22:24:38Z",
  "source": "afterword-mcp",
  "language": "sk",
  "title": "Client call"
}
```

- `path` (required): absolute, canonical path of an existing file with one of the extensions
  `m4a mp3 wav mp4 mov webm ogg opus` (checked by afterword-mcp before writing).
- `meetingId` (always sent): the id afterword-mcp expects, in the app's own `storage::new_id` format
  `YYYY-MM-DD-HHMM-xxxx` (UTC). The app may use it when no meeting with that id exists, or assign
  its own; the id in the `.accepted.json` answer is authoritative.
- `language` (optional): whisper language code to force instead of auto-detect.
- `title` (optional): a title hint.
- `requestedAt`, `source`: informational.

Only files whose names end in `.json` but not `.accepted.json` / `.rejected.json` are requests;
`*.tmp` files must be ignored.

**Answer** — the app processes each request once and replaces it with exactly one of:

- `<request-id>.accepted.json` → `{"path": "...", "meetingId": "<id of the created meeting>"}`;
  the meeting then appears in `list_meetings` with status `transcribing` → … → `ready`.
- `<request-id>.rejected.json` → `{"path": "...", "error": "<human-readable reason>"}`.

afterword-mcp polls for the answer every 250 ms for 8 s (the app's watcher scans every 2 s). Answer
files are left in place for clients that come back later; the app may delete answers older than a
day.

The app honours `meetingId` (when well-formed and free, so the id `transcribe_file` returned stays
final even when the app was not running), `language` (forces the whisper language) and `title`
(replaces the generated notes title).

## Smoke test

```sh
cargo build -p recap-mcp
python crates/recap-mcp/tests/stdio_smoke.py   # from the repo root, or pass the binary path
```

It builds a throwaway data dir from `tests/fixtures/notes-{sk,en}.json` (and the generated notes in
`tests/out/` when present), then sends `initialize`, `notifications/initialized`, `tools/list` and
a `tools/call` for every tool over stdio, including a fake app that accepts an inbox request.
