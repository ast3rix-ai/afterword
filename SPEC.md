# Afterword — spec v1

**One line:** Drop a recording, get beautiful meeting notes, then talk to them with your own AI.
Local by default. Lives in the menu bar / system tray, one click to record any meeting on your computer.

## Why it is different
Existing local meeting tools (meetily, anarlog, yogurt) are feature-heavy call recorders. Afterword is the
Apple-like opposite: one window, one drop zone, one record button, notes that look like a finished
document, and a chat that runs on whatever model the user already has (local Ollama, or their own
Claude / OpenAI / Gemini / OpenRouter key). It also plugs into Claude and other AI apps as an MCP server.

## Design principles (non-negotiable)
- Simple: the whole app is three states: Drop/Record → Processing → Notes (+ chat). No settings needed to start.
- Apple-quality calm: generous whitespace, system font (SF Pro on Mac / Segoe UI Variable on Windows),
  one accent colour, light and dark mode following the OS, subtle motion, native window chrome.
- The notes are the product: they read like minutes a good assistant wrote, not a JSON dump.
- Works for any language whisper supports; must be excellent in Slovak and English (owner's first real
  use: a Slovak meeting with 3 speakers).

## Stack (fixed)
- Tauri 2 (Rust) + React 18 + TypeScript + Vite. Windows first (owner's PC, RTX 4080), macOS second (build and verify on the Mac later).
- Transcription: whisper.cpp sidecar, reused from the sibling Cutword project (its src-tauri/src/{whisper,audio,media,bins,models,gpu,sha256}.rs). Default model large-v3-turbo (multilingual; Slovak needs it); base/small selectable for speed.
- Speaker labels: local diarization with sherpa-onnx (speaker segmentation + embedding models, ONNX, no Python) or an equivalent Rust-callable route; labels "Speaker 1..N", renameable.
- Live capture: Windows WASAPI loopback (system audio) + microphone, mixed; macOS ScreenCaptureKit system audio + mic. Visible recording indicator; the user is responsible for consent (shown once).
- AI providers (one interface): Ollama (local, auto-detected at http://127.0.0.1:11434), OpenAI-compatible
  endpoints (LM Studio, OpenRouter, OpenAI), Anthropic, Google Gemini. Keys stored in the OS keychain
  (Windows Credential Manager / macOS Keychain), never in plain files.
- MCP server (stdio) bundled as `afterword-mcp`: tools `list_meetings`, `get_transcript`, `get_notes`,
  `search_meetings`, `transcribe_file` — so Claude Desktop / Claude Code / any MCP client can use the
  user's meetings and act on action items with its own tools.

## Shared data contract (src/types.ts, mirrored in Rust serde structs)
```ts
export interface Segment { id: string; speaker: string; start: number; end: number; text: string; words?: { text: string; start: number; end: number }[]; language?: string /* per-segment whisper code, mixed meetings */ }
export interface Transcript { language: string; durationSec: number; segments: Segment[]; speakers: Record<string, string> /* id -> display name */ }
export interface ActionItem { id: string; text: string; owner?: string; due?: string; done: boolean }
export interface Notes {
  title: string; date: string; participants: string[];
  summary: string;              // 3-6 sentences
  keyPoints: string[];
  decisions: string[];
  actionItems: ActionItem[];
  openQuestions: string[];
  language: string;             // notes are written in the meeting's language unless the user picks another
  model: string;                // which model wrote them
}
export interface ChatMessage { role: 'user' | 'assistant'; content: string; at: string }
export interface Meeting { id: string; createdAt: string; source: { kind: 'file' | 'live'; path?: string }; audioPath: string; transcript?: Transcript; notes?: Notes; chat: ChatMessage[]; status: 'recording' | 'transcribing' | 'diarizing' | 'writing-notes' | 'ready' | 'error'; error?: string }
```
Storage: one folder per meeting in the app data dir (`meetings/<id>/meeting.json`, `audio.*`, `notes.md`), plus an index. Export notes as Markdown, copy as rich text, and PDF.

## v1 user flow
1. Open app (or click the tray/menu-bar icon): big drop zone "Drop a recording" + a round Record button.
2. Drop file → progress (transcribing → speakers → writing notes) with honest time estimates.
3. Notes page: title, date, participants, summary, key points, decisions, action items (checkable, with owner/due), open questions; transcript in a side panel with speaker colours, click a line to play from there.
4. Chat drawer: "Ask about this meeting" — model picker (local first), answers grounded on transcript + notes; quick actions: "Draft the follow-up email", "Turn action items into a task list", "Translate notes to English".
5. Tray/menu-bar: Start/stop recording (system audio + mic), open last meeting, open app.
6. Settings (one sheet): models, AI providers/keys, language, where meetings are stored.

## Languages (owner request, 29 Nov 22:39)
- Transcription: any whisper language, auto-detected; a language picker overrides it. Mixed-language
  meetings (e.g. Slovak with English terms or an English-speaking client) keep each segment's language;
  detect per ~30 s window when the user picks "Mixed".
- Notes: written in the meeting's language by default; one click to regenerate or translate them into
  any other language (Slovak, Czech, English, German, Spanish, French, Polish, Hungarian, Ukrainian,
  Italian, Portuguese, Japanese, Chinese…). The chat answers in the language it is asked in.
- App UI localized from day one with a tiny i18n layer (strings in src/i18n/<lang>.json): English and
  Slovak complete in v1, Czech and German stubs; follows the OS language, switchable in Settings.

## Non-goals v1
Calendar integration, bots joining calls, cloud sync, accounts, team sharing.
