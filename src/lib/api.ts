// The window's only door to the backend. Inside Tauri it invokes src-tauri commands; in a plain
// browser (`npm run dev`) it falls back to the realistic mock so every screen stays reviewable.
import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import { listen as tauriListen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { open, save } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import type { ChatMessage, Meeting, Notes } from '../types.ts';
import type { AppInfo, InputDevice, McpInfo, MeetingSummary, ModelInfo, ProviderInfo, RecordingState, Settings, TrayLabels } from './appTypes.ts';
import { createMockApi } from './mock.ts';

export type Unlisten = () => void;
export type DropEvent = { type: 'over' } | { type: 'leave' } | { type: 'drop'; paths: string[] };

export const AUDIO_EXTENSIONS = ['m4a', 'mp3', 'wav', 'mp4', 'mov', 'webm', 'ogg', 'opus'];

export interface Api {
  isTauri: boolean;
  appInfo(): Promise<AppInfo>;
  getSettings(): Promise<Settings>;
  saveSettings(s: Settings): Promise<Settings>;
  acknowledgeConsent(): Promise<void>;
  setTrayLabels(labels: TrayLabels): Promise<void>;
  revealPath(path: string): Promise<void>;
  writeTextFile(path: string, contents: string): Promise<void>;
  mcpInfo(): Promise<McpInfo>;
  /** Saves the meeting's notes as Markdown rendered by the Rust side (recap-ai); `fallback` is written when that renderer is not built in. */
  exportNotesMarkdown(id: string, path: string, fallback: string): Promise<void>;
  listMeetings(): Promise<MeetingSummary[]>;
  getMeeting(id: string): Promise<Meeting>;
  importRecording(path: string): Promise<MeetingSummary>;
  cancelProcessing(id: string): Promise<boolean>;
  retryProcessing(id: string): Promise<void>;
  updateMeeting(m: Meeting): Promise<void>;
  deleteMeeting(id: string): Promise<void>;
  translateNotes(id: string, language: string): Promise<Notes>;
  chatSend(id: string, question: string, provider?: string, model?: string): Promise<ChatMessage>;
  chatCancel(id: string): Promise<void>;
  listProviders(): Promise<ProviderInfo[]>;
  setApiKey(provider: string, key: string): Promise<void>;
  deleteApiKey(provider: string): Promise<void>;
  transcriptionModels(): Promise<ModelInfo[]>;
  downloadModel(id: string): Promise<void>;
  inputDevices(): Promise<InputDevice[]>;
  startRecording(): Promise<RecordingState>;
  stopRecording(): Promise<MeetingSummary>;
  pauseRecording(paused: boolean): Promise<RecordingState>;
  recordingState(): Promise<RecordingState>;
  listen<T>(event: string, cb: (payload: T) => void): Promise<Unlisten>;
  pickRecording(): Promise<string | null>;
  pickFolder(): Promise<string | null>;
  pickSavePath(defaultName: string, ext: string): Promise<string | null>;
  audioSrc(path: string): string | null;
  openUrl(url: string): Promise<void>;
  onFileDrop(cb: (e: DropEvent) => void): Promise<Unlisten>;
  window: {
    minimize(): Promise<void>;
    toggleMaximize(): Promise<void>;
    close(): Promise<void>;
    isMaximized(): Promise<boolean>;
    onResized(cb: () => void): Promise<Unlisten>;
    startDragging(): Promise<void>;
  };
}

function createTauriApi(): Api {
  const win = () => getCurrentWindow();
  return {
    isTauri: true,
    appInfo: () => invoke('app_info'),
    getSettings: () => invoke('get_settings'),
    saveSettings: (settings) => invoke('save_settings', { settings }),
    acknowledgeConsent: () => invoke('acknowledge_consent'),
    setTrayLabels: (labels) => invoke('set_tray_labels', { labels }),
    revealPath: (path) => invoke('reveal_path', { path }),
    writeTextFile: (path, contents) => invoke('write_text_file', { path, contents }),
    mcpInfo: () => invoke('mcp_info'),
    exportNotesMarkdown: async (id, path, fallback) => {
      try {
        await invoke('export_notes_markdown', { id, path });
      } catch (e) {
        if (errorCode(e) !== 'no-markdown') throw e;
        await invoke('write_text_file', { path, contents: fallback });
      }
    },
    listMeetings: () => invoke('list_meetings'),
    getMeeting: (id) => invoke('get_meeting', { id }),
    importRecording: (path) => invoke('import_recording', { path }),
    cancelProcessing: (id) => invoke('cancel_processing', { id }),
    retryProcessing: (id) => invoke('retry_processing', { id }),
    updateMeeting: (meeting) => invoke('update_meeting', { meeting }),
    deleteMeeting: (id) => invoke('delete_meeting', { id }),
    translateNotes: (id, language) => invoke('translate_notes', { id, language }),
    chatSend: (id, question, provider, model) => invoke('chat_send', { id, question, provider, model }),
    chatCancel: (id) => invoke('chat_cancel', { id }),
    listProviders: () => invoke('list_providers'),
    setApiKey: (provider, key) => invoke('set_api_key', { provider, key }),
    deleteApiKey: (provider) => invoke('delete_api_key', { provider }),
    transcriptionModels: () => invoke('transcription_models'),
    downloadModel: (id) => invoke('download_model', { id }),
    inputDevices: () => invoke('input_devices'),
    startRecording: () => invoke('start_recording'),
    stopRecording: () => invoke('stop_recording'),
    pauseRecording: (paused) => invoke('pause_recording', { paused }),
    recordingState: () => invoke('recording_state'),
    listen: (event, cb) => tauriListen(event, (e) => cb(e.payload as never)),
    async pickRecording() {
      const r = await open({ multiple: false, directory: false, filters: [{ name: 'Audio and video', extensions: AUDIO_EXTENSIONS }] });
      return typeof r === 'string' ? r : null;
    },
    async pickFolder() {
      const r = await open({ multiple: false, directory: true });
      return typeof r === 'string' ? r : null;
    },
    async pickSavePath(defaultPath, ext) {
      return (await save({ defaultPath, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })) ?? null;
    },
    audioSrc: (path) => (path ? convertFileSrc(path) : null),
    openUrl: (url) => openUrl(url),
    async onFileDrop(cb) {
      return getCurrentWebview().onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === 'enter' || p.type === 'over') cb({ type: 'over' });
        else if (p.type === 'leave') cb({ type: 'leave' });
        else if (p.type === 'drop') cb({ type: 'drop', paths: p.paths });
      });
    },
    window: {
      minimize: () => win().minimize(),
      toggleMaximize: () => win().toggleMaximize(),
      close: () => win().close(),
      isMaximized: () => win().isMaximized(),
      onResized: (cb) => win().onResized(() => cb()),
      startDragging: () => win().startDragging(),
    },
  };
}

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
export const api: Api = isTauri ? createTauriApi() : createMockApi();

/** Errors from commands arrive as strings ("not-found", "unsupported", ...) or Error objects. */
export function errorCode(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

export function hasAudioExtension(name: string): boolean {
  const ext = name.split('.').pop()?.toLowerCase() ?? '';
  return AUDIO_EXTENSIONS.includes(ext);
}

// Development only: lets review scripts drive and inspect the mock backend.
if (import.meta.env?.DEV && typeof window !== 'undefined') (window as unknown as { __recap: Api }).__recap = api;
