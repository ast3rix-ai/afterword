// In-browser stand-in for the Tauri backend: realistic meetings, simulated processing,
// recording levels and streamed chat, so every screen can be reviewed with `npm run dev`.
// Never plays audio and never touches the file system.
import type { ChatMessage, Meeting, Notes } from '../types.ts';
import type {
  AppInfo, InputDevice, MeetingSummary, ModelInfo, ProgressEvent, ProviderInfo, RecordingState, Settings, Stage, TrayLabels,
} from './appTypes.ts';
import skFixture from './fixtures/meeting-sk.json' with { type: 'json' };
import enFixture from './fixtures/meeting-en.json' with { type: 'json' };
import type { Api, Unlisten } from './api.ts';

type Listener = (payload: unknown) => void;
const listeners = new Map<string, Set<Listener>>();
function emit(event: string, payload: unknown) {
  listeners.get(event)?.forEach((cb) => cb(payload));
}

const params = new URLSearchParams(location.search);
const clone = <T,>(x: T): T => JSON.parse(JSON.stringify(x));
const dayAt = (daysAgo: number, h: number, m: number) => {
  const d = new Date();
  d.setDate(d.getDate() - daysAgo);
  d.setHours(h, m, 0, 0);
  return d.toISOString();
};

function seed(): Meeting[] {
  if (params.get('empty') === '1') return [];
  const sk = clone(skFixture) as Meeting;
  sk.createdAt = dayAt(0, 9, 30);
  sk.notes!.date = sk.createdAt.slice(0, 10);
  const en = clone(enFixture) as Meeting;
  en.createdAt = dayAt(1, 10, 0);
  en.notes!.date = en.createdAt.slice(0, 10);
  const interview = clone(enFixture) as Meeting;
  interview.id = 'mock-interview';
  interview.createdAt = dayAt(3, 15, 0);
  interview.source = { kind: 'file', path: 'C:\\Users\\demo\\Videos\\design-interview.mp4' };
  interview.transcript!.durationSec = 3130;
  interview.transcript!.speakers = { S1: 'Priya Shah', S2: 'Jordan Lee' };
  interview.notes = { ...interview.notes!, title: 'Design interview — Jordan Lee', participants: ['Priya Shah', 'Jordan Lee'], actionItems: interview.notes!.actionItems.map((a) => ({ ...a, done: true })) };
  const standup = clone(skFixture) as Meeting;
  standup.id = 'mock-standup';
  standup.createdAt = dayAt(9, 8, 45);
  standup.source = { kind: 'live' };
  standup.transcript!.durationSec = 905;
  standup.notes = { ...standup.notes!, title: 'Týždenný stand-up vývoja', actionItems: standup.notes!.actionItems.slice(0, 2) };
  const out = [sk, en, interview, standup];
  if (params.get('chat') === '1') {
    const m = params.get('meeting') === 'en' ? en : sk;
    const q = m.notes!.language === 'sk' ? 'Napíš krátky e-mail účastníkom s rozhodnutiami a ďalšími krokmi.' : 'Draft a short follow-up email to the participants with the decisions and next steps.';
    const q2 = m.notes!.language === 'sk' ? 'Prečo sa ročné predplatné posunulo?' : 'Why does the sample workspace ship in December?';
    m.chat = [
      { role: 'user', content: q2, at: m.createdAt },
      { role: 'assistant', content: cannedAnswer(m, q2), at: m.createdAt },
      { role: 'user', content: q, at: m.createdAt },
      { role: 'assistant', content: cannedAnswer(m, q), at: m.createdAt },
    ];
  }
  if (params.get('screen') === 'error') {
    out.push({ id: 'mock-error', createdAt: dayAt(0, 11, 5), source: { kind: 'live' }, audioPath: '', chat: [], status: 'error', error: 'interrupted' });
  }
  return out;
}

const meetings = new Map<string, Meeting>(seed().map((m) => [m.id, m]));
const jobs = new Map<string, { cancel: boolean }>();

const settings: Settings = {
  transcriptionModel: 'large-v3-turbo',
  language: 'auto',
  provider: 'ollama',
  model: 'llama3.1:8b',
  storageDir: null,
  uiLanguage: params.get('lang') ?? 'system',
  shortcut: 'CommandOrControl+Shift+R',
  inputDevice: null,
  captureSystemAudio: true,
  consentAcknowledged: params.get('consent') !== '1',
};
const keys = new Set<string>(['anthropic']);

function summarize(m: Meeting): MeetingSummary {
  return {
    id: m.id,
    createdAt: m.createdAt,
    title: m.notes?.title || null,
    durationSec: m.transcript?.durationSec ?? null,
    speakerCount: m.transcript ? Object.keys(m.transcript.speakers).length : 0,
    openActions: m.notes ? m.notes.actionItems.filter((a) => !a.done).length : 0,
    sourceKind: m.source.kind,
    sourceName: m.source.path ? m.source.path.split(/[\\/]/).pop() : null,
    status: m.status,
    error: m.error ?? null,
  };
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Simulated pipeline. `still` freezes it at a representative moment for screenshots. */
async function runJob(id: string, opts: { still?: boolean } = {}) {
  const job = { cancel: false };
  jobs.set(id, job);
  const m = meetings.get(id)!;
  const progress = (stage: Stage, f: number, eta: number | null) =>
    emit('recap://progress', { meetingId: id, stage, stageFraction: f, etaSec: eta } satisfies ProgressEvent);
  const setStatus = (s: Meeting['status']) => {
    m.status = s;
    emit('recap://meeting', summarize(m));
  };
  if (opts.still) {
    setStatus('diarizing');
    const tick = () => progress('diarizing', 0.42, 138);
    tick();
    setInterval(tick, 500);
    return;
  }
  const steps: [Stage, number, number][] = [['transcribing', 9000, 0], ['diarizing', 2400, 0], ['writing-notes', 3000, 0]];
  const total = steps.reduce((a, s) => a + s[1], 0);
  let elapsed = 0;
  for (const [stage, dur] of steps) {
    setStatus(stage);
    const n = Math.round(dur / 150);
    for (let i = 0; i <= n; i++) {
      if (job.cancel) {
        jobs.delete(id);
        meetings.delete(id);
        emit('recap://meeting-removed', id);
        return;
      }
      const f = i / n;
      const done = elapsed + dur * f;
      const eta = done < 1500 ? null : ((total - done) / 1000) * 14;
      progress(stage, f, eta);
      await sleep(150);
    }
    elapsed += dur;
  }
  const src = (settings.uiLanguage === 'sk' ? skFixture : enFixture) as Meeting;
  m.transcript = clone(src.transcript);
  m.notes = { ...clone(src.notes!), date: m.createdAt.slice(0, 10) };
  jobs.delete(id);
  setStatus('ready');
}

let recording: { state: RecordingState; timer?: number; started: number; pausedTotal: number; pausedAt?: number } | null = null;

function recordingTick() {
  if (!recording) return;
  const now = performance.now();
  const paused = recording.state.paused;
  const end = paused && recording.pausedAt ? recording.pausedAt : now;
  const t = now / 1000;
  const n = Math.random();
  recording.state = {
    ...recording.state,
    elapsedSec: (end - recording.started - recording.pausedTotal) / 1000,
    mic: paused ? 0 : 0.08 + Math.pow(Math.sin(t * 0.7) * 0.5 + 0.5, 2) * 0.65 * n,
    system: paused ? 0 : 0.06 + Math.pow(Math.sin(t * 0.43 + 2) * 0.5 + 0.5, 2) * 0.7 * (1 - n * 0.5),
  };
  emit('recap://recording', recording.state);
}

function startMockRecording(elapsedSec = 0): RecordingState {
  const m: Meeting = { id: `mock-live-${Date.now()}`, createdAt: new Date().toISOString(), source: { kind: 'live' }, audioPath: '', chat: [], status: 'recording' };
  meetings.set(m.id, m);
  recording = {
    state: { active: true, paused: false, elapsedSec, meetingId: m.id, mic: 0, system: 0 },
    started: performance.now() - elapsedSec * 1000,
    pausedTotal: 0,
  };
  recording.timer = window.setInterval(recordingTick, 80);
  emit('recap://meeting', summarize(m));
  return recording.state;
}

function cannedAnswer(m: Meeting, q: string): string {
  const n = m.notes!;
  const sk = n.language === 'sk';
  const lower = q.toLowerCase();
  const owners = (a: Notes['actionItems'][number]) => (a.owner ? ` (${a.owner})` : '');
  if (lower.includes('mail') || lower.includes('e-mail')) {
    return sk
      ? `Predmet: ${n.title} — zhrnutie a ďalšie kroky\n\nAhojte,\n\nďakujem za dnešné stretnutie. Dohodli sme sa, že **dátum spustenia ostáva 15. január**, ročné predplatné pôjde do prvej aktualizácie a cena pri štarte bude 6,99 € mesačne.\n\nĎalšie kroky:\n${n.actionItems.filter((a) => !a.done).map((a) => `- ${a.text}${owners(a)}`).join('\n')}\n\nAk som niečo vynechala, dajte vedieť.\n\nMartina`
      : `Subject: ${n.title} — summary and next steps\n\nHi all,\n\nThanks for today. We agreed that **the skippable bank step and the sample workspace ship in December**, and the full plan picker redesign moves to February.\n\nNext steps:\n${n.actionItems.filter((a) => !a.done).map((a) => `- ${a.text}${owners(a)}`).join('\n')}\n\nLet me know if I missed anything.\n\nPriya`;
  }
  if (lower.includes('task') || lower.includes('úloh')) {
    return n.actionItems.map((a) => `- [${a.done ? 'x' : ' '}] ${a.text}${a.owner ? ` — ${a.owner}` : ''}${a.due ? `, ${a.due}` : ''}`).join('\n');
  }
  return sk
    ? `Podľa prepisu Tomáš povedal, že obnovenie predplatného cez Apple je „reálne tak týždeň práce“. Preto tím rozhodol, že **ročné predplatné pôjde do prvej aktualizácie** a pri spustení bude len mesačný plán.`
    : `Daniel estimated the sample workspace at about a week of work, “maybe a bit more because of the reports”. That's why it's paired with the **December release** while the plan picker waits for February.`;
}

export function createMockApi(): Api {
  if (params.get('view') === 'pill') startMockRecording(754);
  return {
    async appInfo(): Promise<AppInfo> {
      return { version: '0.1.0', platform: params.get('platform') === 'macos' ? 'macos' : 'windows', dataDir: 'C:\\Users\\you\\AppData\\Roaming\\app.afterword.desktop', backend: { engine: false, ai: false } };
    },
    async getSettings() {
      return { ...settings };
    },
    async saveSettings(s) {
      Object.assign(settings, s);
      return { ...settings };
    },
    async acknowledgeConsent() {
      settings.consentAcknowledged = true;
    },
    async setTrayLabels(_l: TrayLabels) {},
    async revealPath() {},
    async writeTextFile() {},
    async mcpInfo() {
      const path = 'C:\Users\you\AppData\Local\Afterword\afterword-mcp.exe';
      return {
        path,
        found: true,
        desktopConfig: JSON.stringify({ mcpServers: { afterword: { command: path, args: [] } } }, null, 2),
        claudeCodeCommand: `claude mcp add afterword --scope user -- "${path}"`,
      };
    },
    async exportNotesMarkdown() {},
    async listMeetings() {
      return [...meetings.values()].filter((m) => m.status !== 'recording').sort((a, b) => b.createdAt.localeCompare(a.createdAt)).map(summarize);
    },
    async getMeeting(id) {
      const m = meetings.get(id);
      if (!m) throw new Error('not-found');
      return clone(m);
    },
    async importRecording(path) {
      const m: Meeting = { id: `mock-${Date.now()}`, createdAt: new Date().toISOString(), source: { kind: 'file', path }, audioPath: path, chat: [], status: 'transcribing' };
      meetings.set(m.id, m);
      void runJob(m.id, { still: params.get('still') === '1' });
      return summarize(m);
    },
    async cancelProcessing(id) {
      const j = jobs.get(id);
      if (j) j.cancel = true;
      return !!j;
    },
    async retryProcessing(id) {
      const m = meetings.get(id);
      if (m) {
        m.error = undefined;
        void runJob(id);
      }
    },
    async updateMeeting(m) {
      meetings.set(m.id, clone(m));
      emit('recap://meeting', summarize(m));
    },
    async deleteMeeting(id) {
      meetings.delete(id);
      emit('recap://meeting-removed', id);
    },
    async translateNotes(id, language) {
      await sleep(1600);
      const m = meetings.get(id)!;
      const src = (language === 'sk' ? skFixture : language === 'en' ? enFixture : null) as Meeting | null;
      const notes: Notes = src && src.notes!.language !== m.notes!.language ? { ...clone(src.notes!), date: m.notes!.date } : { ...m.notes!, language };
      m.notes = notes;
      return clone(notes);
    },
    async chatSend(id, question) {
      const m = meetings.get(id)!;
      const answer = cannedAnswer(m, question);
      let out = '';
      const job = { cancel: false };
      jobs.set(`chat:${id}`, job);
      for (const tok of answer.split(/(?<= )/)) {
        if (job.cancel) break;
        await sleep(22);
        out += tok;
        emit('recap://chat', { meetingId: id, token: tok });
      }
      jobs.delete(`chat:${id}`);
      const now = new Date().toISOString();
      const reply: ChatMessage = { role: 'assistant', content: out, at: now };
      m.chat.push({ role: 'user', content: question, at: now }, reply);
      return reply;
    },
    async chatCancel(id) {
      const j = jobs.get(`chat:${id}`);
      if (j) j.cancel = true;
    },
    async listProviders(): Promise<ProviderInfo[]> {
      const ollama = params.get('ollama') !== '0';
      const cloud = (id: string, name: string, models: string[]): ProviderInfo => ({ id, name, local: false, available: keys.has(id), needsKey: true, hasKey: keys.has(id), models, defaultModel: models[0] });
      return [
        { id: 'ollama', name: 'Ollama', local: true, available: ollama, needsKey: false, hasKey: false, models: ollama ? ['llama3.1:8b', 'qwen2.5:14b', 'gemma2:9b'] : [], defaultModel: 'llama3.1:8b' },
        cloud('anthropic', 'Claude', ['claude-sonnet-4-5', 'claude-haiku-4-5']),
        cloud('openai', 'OpenAI', ['gpt-4.1', 'gpt-4.1-mini']),
        cloud('gemini', 'Gemini', ['gemini-2.5-pro', 'gemini-2.5-flash']),
        cloud('openrouter', 'OpenRouter', ['openrouter/auto']),
      ];
    },
    async setApiKey(p, k) {
      if (!k.trim()) throw new Error('empty-key');
      keys.add(p);
    },
    async deleteApiKey(p) {
      keys.delete(p);
    },
    async transcriptionModels(): Promise<ModelInfo[]> {
      return [
        { id: 'large-v3-turbo', sizeMb: 1620, downloaded: true, multilingual: true },
        { id: 'small', sizeMb: 488, downloaded: false, multilingual: true },
        { id: 'base', sizeMb: 148, downloaded: false, multilingual: true },
      ];
    },
    async downloadModel(id) {
      for (let i = 1; i <= 30; i++) {
        await sleep(100);
        emit('recap://model-download', { id, fraction: i / 30, done: i === 30 });
      }
    },
    async inputDevices(): Promise<InputDevice[]> {
      return [
        { id: 'default', name: 'Microphone (Realtek Audio)', isDefault: true },
        { id: 'usb-1', name: 'Shure MV7', isDefault: false },
      ];
    },
    async startRecording() {
      if (!settings.consentAcknowledged) throw new Error('consent-required');
      if (recording) throw new Error('already-recording');
      return startMockRecording();
    },
    async stopRecording() {
      if (!recording) throw new Error('not-recording');
      window.clearInterval(recording.timer);
      const id = recording.state.meetingId!;
      recording = null;
      emit('recap://recording', { active: false, paused: false, elapsedSec: 0, mic: 0, system: 0 } satisfies RecordingState);
      const m = meetings.get(id)!;
      m.status = 'transcribing';
      void runJob(id);
      return summarize(m);
    },
    async pauseRecording(paused) {
      if (recording) {
        if (paused && !recording.state.paused) recording.pausedAt = performance.now();
        if (!paused && recording.state.paused && recording.pausedAt) recording.pausedTotal += performance.now() - recording.pausedAt;
        recording.state = { ...recording.state, paused };
        recordingTick();
      }
      return recording?.state ?? { active: false, paused: false, elapsedSec: 0, mic: 0, system: 0 };
    },
    async recordingState() {
      return recording?.state ?? { active: false, paused: false, elapsedSec: 0, mic: 0, system: 0 };
    },
    async listen<T>(event: string, cb: (payload: T) => void): Promise<Unlisten> {
      const set = listeners.get(event) ?? new Set();
      listeners.set(event, set);
      // A fresh wrapper per subscription: the same callback may be subscribed twice (StrictMode).
      const l: Listener = (p) => cb(p as T);
      set.add(l);
      return () => set.delete(l);
    },
    async pickRecording() {
      return 'C:\\Users\\you\\Downloads\\Weekly sync.m4a';
    },
    async pickFolder() {
      return 'D:\\Meetings';
    },
    async pickSavePath(name) {
      return `C:\\Users\\you\\Documents\\${name}`;
    },
    audioSrc() {
      return null;
    },
    async openUrl(url) {
      window.open(url, '_blank', 'noopener');
    },
    async onFileDrop() {
      return () => {};
    },
    window: {
      async minimize() {},
      async toggleMaximize() {},
      async close() {},
      async isMaximized() {
        return false;
      },
      async onResized() {
        return () => {};
      },
      async startDragging() {},
    },
    isTauri: false,
  };
}
