// App-shell types (commands and events of src-tauri). The shared meeting contract is ../types.ts.
import type { MeetingStatus } from '../types.ts';

export interface MeetingSummary {
  id: string;
  createdAt: string;
  title?: string | null;
  durationSec?: number | null;
  speakerCount: number;
  openActions: number;
  sourceKind: 'file' | 'live';
  sourceName?: string | null;
  status: MeetingStatus;
  error?: string | null;
}

export interface Settings {
  transcriptionModel: string;
  /** 'auto' | 'mixed' | whisper language code */
  language: string;
  provider: string;
  model?: string | null;
  storageDir?: string | null;
  /** 'system' | 'en' | 'sk' | 'cs' | 'de' */
  uiLanguage: string;
  shortcut: string;
  inputDevice?: string | null;
  captureSystemAudio: boolean;
  consentAcknowledged: boolean;
  /** Upper bound on speakers for diarization; unset = automatic. */
  maxSpeakers?: number | null;
}

export interface AppInfo {
  version: string;
  platform: 'windows' | 'macos' | 'linux';
  dataDir: string;
  backend: { engine: boolean; ai: boolean };
}

export interface McpInfo {
  path: string;
  found: boolean;
  desktopConfig: string;
  claudeCodeCommand: string;
}

export type Stage = 'transcribing' | 'diarizing' | 'writing-notes';

export interface ProgressEvent {
  meetingId: string;
  stage: Stage;
  stageFraction: number;
  etaSec?: number | null;
  /** Long meetings: [part, total] the notes writer is reading; part total + 1 is the final write. */
  part?: [number, number] | null;
}

export interface RecordingState {
  active: boolean;
  paused: boolean;
  elapsedSec: number;
  meetingId?: string | null;
  mic: number;
  system: number;
}

export interface ProviderInfo {
  id: string;
  name: string;
  local: boolean;
  available: boolean;
  needsKey: boolean;
  hasKey: boolean;
  models: string[];
  defaultModel?: string | null;
}

export interface ModelInfo {
  id: string;
  sizeMb: number;
  downloaded: boolean;
  multilingual: boolean;
}

export interface InputDevice { id: string; name: string; isDefault: boolean }

export interface ChatToken { meetingId: string; token: string }

export interface ModelDownload { id: string; fraction: number; done: boolean; error?: string | null }

export type NavigateEvent =
  | { view: 'home' }
  | { view: 'consent' }
  | { view: 'processing'; id: string }
  | { view: 'meeting'; id: string };

export interface TrayLabels { start: string; stop: string; open: string; recent: string; untitled: string; quit: string }
