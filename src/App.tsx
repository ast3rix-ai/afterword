import { useCallback, useEffect, useMemo, useState } from 'react';
import { ChevronLeft, Settings2 } from 'lucide-react';
import { api, errorCode, hasAudioExtension } from './lib/api.ts';
import type { AppInfo, MeetingSummary, NavigateEvent, ProgressEvent, RecordingState, Settings } from './lib/appTypes.ts';
import { AppContext, useToast, type AppCtx } from './lib/context.tsx';
import { fileName } from './lib/format.ts';
import { makeT, resolveLang } from './i18n/index.ts';
import { TitleBar } from './components/TitleBar.tsx';
import { Home } from './components/Home.tsx';
import { Processing } from './components/Processing.tsx';
import { MeetingView } from './components/MeetingView.tsx';
import { SettingsSheet } from './components/SettingsSheet.tsx';
import { ConsentDialog } from './components/Dialogs.tsx';
import { ICON } from './components/ui.tsx';
import type { Panel } from './components/Inspector.tsx';

type View = { name: 'home' } | { name: 'processing'; id: string } | { name: 'meeting'; id: string; panel?: Panel | null };

const IDLE: RecordingState = { active: false, paused: false, elapsedSec: 0, mic: 0, system: 0 };
const params = new URLSearchParams(location.search);

export function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);
  useEffect(() => {
    Promise.all([api.appInfo(), api.getSettings()]).then(([i, s]) => {
      setInfo(i);
      setSettings(s);
    });
  }, []);
  if (!info || !settings) return null;
  return <Shell info={info} settings={settings} setSettings={setSettings} />;
}

function Shell({ info, settings, setSettings }: { info: AppInfo; settings: Settings; setSettings(s: Settings): void }) {
  const lang = resolveLang(settings.uiLanguage, navigator.languages ?? [navigator.language]);
  const t = useMemo(() => makeT(lang), [lang]);
  const [toastNode, toast] = useToast();
  const [view, setView] = useState<View>({ name: 'home' });
  const [meetings, setMeetings] = useState<MeetingSummary[]>([]);
  const [progress, setProgress] = useState<Record<string, ProgressEvent>>({});
  const [recording, setRecording] = useState<RecordingState>(IDLE);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [consentOpen, setConsentOpen] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [dropError, setDropError] = useState<string | null>(null);

  const ctx: AppCtx = useMemo(
    () => ({ lang, t, info, settings, setSettings, toast, openSettings: () => setSettingsOpen(true) }),
    [lang, t, info, settings, setSettings, toast],
  );

  useEffect(() => {
    document.documentElement.lang = lang;
    document.documentElement.classList.add(`platform-${info.platform}`);
    const theme = params.get('theme');
    if (theme === 'dark' || theme === 'light') document.documentElement.dataset.theme = theme;
    void api.setTrayLabels({ start: t('tray.start'), stop: t('tray.stop'), open: t('tray.open'), recent: t('tray.recent'), untitled: t('meeting.untitled'), quit: t('tray.quit') }).catch(() => {});
  }, [lang, t, info.platform]);

  const reload = useCallback(() => api.listMeetings().then(setMeetings).catch(() => {}), []);

  // Backend events: meeting changes, progress, recording, navigation from the tray.
  useEffect(() => {
    void reload();
    void api.recordingState().then(setRecording).catch(() => {});
    const offs: Promise<() => void>[] = [
      api.listen<MeetingSummary>('recap://meeting', (m) => {
        setMeetings((list) => {
          const i = list.findIndex((x) => x.id === m.id);
          if (m.status === 'recording') return list;
          if (i < 0) return [m, ...list].sort((a, b) => b.createdAt.localeCompare(a.createdAt));
          const next = list.slice();
          next[i] = m;
          return next;
        });
        if (m.status === 'ready') setView((v) => (v.name === 'processing' && v.id === m.id ? { name: 'meeting', id: m.id } : v));
      }),
      api.listen<string>('recap://meeting-removed', (id) => {
        setMeetings((list) => list.filter((x) => x.id !== id));
        setView((v) => (v.name !== 'home' && v.id === id ? { name: 'home' } : v));
      }),
      api.listen<ProgressEvent>('recap://progress', (p) => setProgress((x) => ({ ...x, [p.meetingId]: p }))),
      api.listen<RecordingState>('recap://recording', setRecording),
      api.listen<NavigateEvent>('recap://navigate', (n) => {
        setSettingsOpen(false);
        if (n.view === 'consent') setConsentOpen(true);
        else if (n.view === 'home') setView({ name: 'home' });
        else setView(n.view === 'meeting' ? { name: 'meeting', id: n.id } : { name: 'processing', id: n.id });
        void reload();
      }),
    ];
    return () => offs.forEach((p) => p.then((off) => off()));
  }, [reload]);

  const importPath = useCallback(
    async (path: string) => {
      setDropError(null);
      if (!hasAudioExtension(path)) {
        setDropError(t('home.drop.unsupported', { name: fileName(path) }));
        return;
      }
      try {
        const m = await api.importRecording(path);
        setMeetings((list) => [m, ...list.filter((x) => x.id !== m.id)]);
        setView({ name: 'processing', id: m.id });
      } catch (e) {
        const code = errorCode(e);
        setDropError(code === 'not-found' ? t('error.notFound') : t('home.drop.unsupported', { name: fileName(path) }));
      }
    },
    [t],
  );

  const choose = useCallback(async () => {
    const p = await api.pickRecording();
    if (p) void importPath(p);
  }, [importPath]);

  // Drag and drop: native paths inside Tauri, File objects in a browser preview.
  useEffect(() => {
    if (api.isTauri) {
      const off = api.onFileDrop((e) => {
        if (e.type === 'over') setDragOver(true);
        else if (e.type === 'leave') setDragOver(false);
        else {
          setDragOver(false);
          if (e.paths.length > 1) setDropError(t('home.drop.many'));
          else if (e.paths[0]) void importPath(e.paths[0]);
        }
      });
      return () => void off.then((u) => u());
    }
    const over = (e: DragEvent) => {
      if (!e.dataTransfer?.types.includes('Files')) return;
      e.preventDefault();
      setDragOver(true);
    };
    const leave = (e: DragEvent) => {
      if (!e.relatedTarget) setDragOver(false);
    };
    const drop = (e: DragEvent) => {
      e.preventDefault();
      setDragOver(false);
      const files = e.dataTransfer?.files;
      if (!files?.length) return;
      if (files.length > 1) setDropError(t('home.drop.many'));
      else void importPath(files[0].name);
    };
    window.addEventListener('dragover', over);
    window.addEventListener('dragleave', leave);
    window.addEventListener('drop', drop);
    return () => {
      window.removeEventListener('dragover', over);
      window.removeEventListener('dragleave', leave);
      window.removeEventListener('drop', drop);
    };
  }, [importPath, t]);

  const startRecording = useCallback(async () => {
    try {
      setRecording(await api.startRecording());
    } catch (e) {
      if (errorCode(e) === 'consent-required') setConsentOpen(true);
    }
  }, []);

  const toggleRecording = useCallback(async () => {
    if (recording.active) {
      const m = await api.stopRecording().catch(() => null);
      setRecording(IDLE);
      if (m) {
        setMeetings((list) => [m, ...list.filter((x) => x.id !== m.id)]);
        setView({ name: 'processing', id: m.id });
      }
      return;
    }
    if (!settings.consentAcknowledged) return setConsentOpen(true);
    await startRecording();
  }, [recording.active, settings.consentAcknowledged, startRecording]);

  // Keyboard: Ctrl/⌘+, settings, Ctrl/⌘+O open a recording.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = info.platform === 'macos' ? e.metaKey : e.ctrlKey;
      if (!mod) return;
      if (e.key === ',') {
        e.preventDefault();
        setSettingsOpen(true);
      } else if (e.key.toLowerCase() === 'o') {
        e.preventDefault();
        void choose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [choose, info.platform]);

  // Review entry points for the browser preview (?screen=...).
  useEffect(() => {
    const screen = params.get('screen');
    if (!screen) return;
    const pick = params.get('meeting') === 'en' ? '2026-11-28-1000-northwind' : '2026-11-27-1430-fitko';
    const panel = params.get('panel');
    if (screen === 'meeting') setView({ name: 'meeting', id: pick, panel: panel === 'none' ? null : panel === 'ask' ? 'ask' : 'transcript' });
    if (screen === 'processing') void importPath('C:\\Users\\you\\Downloads\\Porada tímu 29-11.m4a');
    if (screen === 'error') setView({ name: 'processing', id: 'mock-error' });
    if (screen === 'settings') setSettingsOpen(true);
    if (screen === 'consent') setConsentOpen(true);
    if (screen === 'recording') void startRecording();
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const current = view.name !== 'home' ? meetings.find((m) => m.id === view.id) : undefined;

  return (
    <AppContext.Provider value={ctx}>
      <div className={`app${view.name === 'meeting' ? ' is-meeting' : ''}`}>
        {view.name === 'meeting' ? (
          <MeetingView
            key={view.id}
            id={view.id}
            initialPanel={view.panel}
            onBack={() => {
              setView({ name: 'home' });
              void reload();
            }}
            onDeleted={() => {
              setView({ name: 'home' });
              void reload();
            }}
          />
        ) : (
          <>
            <TitleBar
              left={
                view.name === 'home' ? (
                  <span className="titlebar-brand" data-tauri-drag-region>
                    <img src="/icon.svg" alt="" />
                    {t('app.name')}
                  </span>
                ) : (
                  <button type="button" className="back-btn" onClick={() => setView({ name: 'home' })}>
                    <ChevronLeft size={18} strokeWidth={2} aria-hidden />
                    {t('nav.meetings')}
                  </button>
                )
              }
              tools={
                <button type="button" className="icon-btn" aria-label={t('nav.settings')} title={t('nav.settings')} onClick={() => setSettingsOpen(true)}>
                  <Settings2 {...ICON} />
                </button>
              }
            />
            <div className="view" key={view.name}>
              {view.name === 'home' && (
                <Home
                  meetings={meetings}
                  progress={progress}
                  recording={recording}
                  dragOver={dragOver}
                  dropError={dropError}
                  onChoose={choose}
                  onRecord={toggleRecording}
                  onOpen={(m) => setView(m.status === 'ready' ? { name: 'meeting', id: m.id } : { name: 'processing', id: m.id })}
                  onDelete={async (m) => {
                    await api.deleteMeeting(m.id);
                    void reload();
                  }}
                />
              )}
              {view.name === 'processing' && current && (
                <Processing
                  meeting={current}
                  progress={progress[current.id]}
                  onCancel={() => api.cancelProcessing(current.id)}
                  onRetry={() => api.retryProcessing(current.id)}
                  onBack={() => setView({ name: 'home' })}
                />
              )}
            </div>
          </>
        )}
      </div>
      {settingsOpen && <SettingsSheet onClose={() => setSettingsOpen(false)} />}
      {consentOpen && (
        <ConsentDialog
          onCancel={() => setConsentOpen(false)}
          onConfirm={async () => {
            setConsentOpen(false);
            await api.acknowledgeConsent();
            setSettings({ ...settings, consentAcknowledged: true });
            await startRecording();
          }}
        />
      )}
      {toastNode}
    </AppContext.Provider>
  );
}
