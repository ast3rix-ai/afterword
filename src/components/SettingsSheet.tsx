import { useEffect, useState } from 'react';
import { Check, Cpu, Download, ExternalLink } from 'lucide-react';
import type { InputDevice, McpInfo, ModelDownload, ModelInfo, ProviderInfo, Settings } from '../lib/appTypes.ts';
import { api, errorCode } from '../lib/api.ts';
import { useApp } from '../lib/context.tsx';
import { languageName } from '../lib/format.ts';
import { eventToAccelerator } from '../lib/shortcut.ts';
import { capitalize, DICTIONARIES, UI_LANGUAGES, type Key } from '../i18n/index.ts';
import { NOTE_LANGUAGES } from './Dialogs.tsx';
import { Keycaps, Select, Switch, useModal } from './ui.tsx';

const NATIVE_NAMES: Record<string, string> = { en: 'English', sk: 'Slovenčina', cs: 'Čeština', de: 'Deutsch' };

export function SettingsSheet({ onClose }: { onClose(): void }) {
  const { t, lang, info, settings, setSettings } = useApp();
  const ref = useModal(onClose);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [downloads, setDownloads] = useState<Record<string, number>>({});
  const [providers, setProviders] = useState<ProviderInfo[]>([]);
  const [devices, setDevices] = useState<InputDevice[]>([]);
  const [keyFor, setKeyFor] = useState<string | null>(null);
  const [keyDraft, setKeyDraft] = useState('');
  const [capturing, setCapturing] = useState(false);
  const [shortcutError, setShortcutError] = useState(false);
  const [mcp, setMcp] = useState<McpInfo | null>(null);
  const [copied, setCopied] = useState<string | null>(null);

  const reloadProviders = () => api.listProviders().then(setProviders).catch(() => {});
  useEffect(() => {
    api.transcriptionModels().then(setModels).catch(() => {});
    api.inputDevices().then(setDevices).catch(() => {});
    api.mcpInfo().then(setMcp).catch(() => {});
    void reloadProviders();
    let off: (() => void) | undefined;
    api.listen<ModelDownload>('recap://model-download', (d) => {
      setDownloads((x) => {
        const n = { ...x };
        if (d.done) delete n[d.id];
        else n[d.id] = d.fraction;
        return n;
      });
      if (d.done && !d.error) setModels((ms) => ms.map((m) => (m.id === d.id ? { ...m, downloaded: true } : m)));
    }).then((u) => (off = u));
    return () => off?.();
  }, []);

  const update = async (patch: Partial<Settings>) => {
    const next = { ...settings, ...patch };
    setSettings(next);
    try {
      setSettings(await api.saveSettings(next));
      return true;
    } catch (e) {
      setSettings(settings);
      if (errorCode(e).startsWith('shortcut-unavailable')) setShortcutError(true);
      return false;
    }
  };

  // Shortcut capture: the next modifier+key combination becomes the shortcut.
  useEffect(() => {
    if (!capturing) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === 'Escape') return setCapturing(false);
      const accel = eventToAccelerator(e, info.platform);
      if (accel) {
        setCapturing(false);
        setShortcutError(false);
        void update({ shortcut: accel });
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [capturing]); // eslint-disable-line react-hooks/exhaustive-deps

  const ollama = providers.find((p) => p.local);
  const cloud = providers.filter((p) => !p.local);
  const usable = providers.filter((p) => p.available);
  const activeProvider = usable.find((p) => p.id === settings.provider) ?? usable[0];
  const keyStore = info.platform === 'macos' ? t('settings.ai.keyStore.macos') : t('settings.ai.keyStore.windows');

  const saveKey = async (id: string) => {
    try {
      await api.setApiKey(id, keyDraft);
      setKeyFor(null);
      setKeyDraft('');
      await reloadProviders();
    } catch {
      /* empty key: keep the field open */
    }
  };

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="sheet" role="dialog" aria-modal="true" aria-labelledby="settings-title" ref={ref}>
        <div className="sheet-head">
          <h1 id="settings-title">{t('settings.title')}</h1>
          <button type="button" className="btn btn-primary" onClick={onClose} data-autofocus>
            {t('settings.done')}
          </button>
        </div>
        <div className="sheet-body">
          {/* ---------------------------------------------------------- transcription */}
          <h2 className="group-title">{t('settings.transcription')}</h2>
          <div className="group" role="radiogroup" aria-label={t('settings.model')}>
            {models.map((m) => {
              const selected = settings.transcriptionModel === m.id;
              const dl = downloads[m.id];
              return (
                <div
                  key={m.id}
                  className="item is-selectable"
                  role="radio"
                  aria-checked={selected}
                  tabIndex={0}
                  onClick={() => m.downloaded && update({ transcriptionModel: m.id })}
                  onKeyDown={(e) => (e.key === ' ' || e.key === 'Enter') && m.downloaded && update({ transcriptionModel: m.id })}
                  aria-disabled={!m.downloaded}
                >
                  <span className="radio" aria-checked={selected} />
                  <div className="item-main">
                    <div className="item-title">
                      {t(`settings.model.${m.id}` as Key)} <span style={{ color: 'var(--text-3)' }}>· {formatSize(m.sizeMb, lang)}</span>
                    </div>
                    <div className="item-sub">{t(`settings.model.${m.id}.note` as Key)}</div>
                  </div>
                  <div className="item-trail">
                    {m.downloaded ? (
                      <span className="status-ok">
                        <Check size={14} strokeWidth={2.4} />
                        {t('settings.model.ready')}
                      </span>
                    ) : dl !== undefined ? (
                      <span className="tabular">{t('settings.model.downloading', { percent: Math.round(dl * 100) })}</span>
                    ) : (
                      <button
                        type="button"
                        className="btn btn-secondary"
                        onClick={(e) => {
                          e.stopPropagation();
                          setDownloads((x) => ({ ...x, [m.id]: 0 }));
                          void api.downloadModel(m.id);
                        }}
                      >
                        <Download size={14} strokeWidth={1.8} aria-hidden />
                        {t('settings.model.download')}
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
          <div className="group" style={{ marginTop: 10 }}>
            <div className="item">
              <div className="item-main">
                <div className="item-title">{t('settings.language')}</div>
                {settings.language === 'mixed' && <div className="item-sub">{t('settings.language.mixedNote')}</div>}
              </div>
              <Select
                label={t('settings.language')}
                value={settings.language}
                onChange={(v) => update({ language: v })}
                options={[
                  { value: 'auto', label: t('settings.language.auto') },
                  { value: 'mixed', label: t('settings.language.mixed') },
                  ...NOTE_LANGUAGES.map((l) => ({ value: l, label: capitalize(languageName(l, t)) })),
                ]}
              />
            </div>
          </div>

          {/* ---------------------------------------------------------- AI */}
          <h2 className="group-title">{t('settings.ai')}</h2>
          <div className="group">
            <div className="item">
              <div className="item-main">
                <div className="item-title">{t('settings.ai.use')}</div>
              </div>
              <Select
                label={t('settings.ai.use')}
                value={activeProvider ? `${activeProvider.id}|${settings.model ?? activeProvider.defaultModel ?? ''}` : ''}
                onChange={(v) => {
                  const [provider, model] = v.split('|');
                  void update({ provider, model: model || null });
                }}
                options={usable.flatMap((p) => p.models.map((m) => ({ value: `${p.id}|${m}`, label: p.local ? m : `${p.name} · ${m}`, group: p.local ? t('settings.ai.local') : p.name })))}
                disabled={!usable.length}
              />
            </div>
          </div>
          <div className="group" style={{ marginTop: 10 }}>
            {ollama && (
              <div className="item">
                <span className="provider-logo is-local" aria-hidden>
                  <Cpu size={15} strokeWidth={1.8} />
                </span>
                <div className="item-main">
                  <div className="item-title">
                    Ollama <span style={{ color: 'var(--text-3)' }}>· {t('settings.ai.local')}</span>
                  </div>
                  <div className="item-sub">{ollama.available ? t('settings.ai.ollamaRunning', { count: ollama.models.length }) : t('settings.ai.ollamaMissing')}</div>
                </div>
                {!ollama.available && (
                  <button type="button" className="btn btn-secondary" onClick={() => api.openUrl('https://ollama.com/download')}>
                    {t('settings.ai.getOllama')}
                    <ExternalLink size={13} strokeWidth={1.8} aria-hidden />
                  </button>
                )}
              </div>
            )}
            {cloud.map((p) => (
              <div key={p.id}>
                <div className="item">
                  <span className="provider-logo" aria-hidden>
                    {p.name.slice(0, 1)}
                  </span>
                  <div className="item-main">
                    <div className="item-title">{p.name}</div>
                    <div className="item-sub">{p.hasKey ? t('settings.ai.keySaved') : t('settings.ai.noKey')}</div>
                  </div>
                  {p.hasKey ? (
                    <button
                      type="button"
                      className="btn btn-danger"
                      onClick={async () => {
                        await api.deleteApiKey(p.id);
                        await reloadProviders();
                      }}
                    >
                      {t('settings.ai.removeKey')}
                    </button>
                  ) : keyFor !== p.id ? (
                    <button
                      type="button"
                      className="btn btn-secondary"
                      onClick={() => {
                        setKeyFor(p.id);
                        setKeyDraft('');
                      }}
                    >
                      {t('settings.ai.addKey')}
                    </button>
                  ) : null}
                </div>
                {keyFor === p.id && (
                  <form
                    className="key-row"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void saveKey(p.id);
                    }}
                  >
                    <input
                      className="text-input"
                      type="password"
                      autoFocus
                      autoComplete="off"
                      spellCheck={false}
                      placeholder={t('settings.ai.keyPlaceholder', { provider: p.name })}
                      aria-label={t('settings.ai.keyPlaceholder', { provider: p.name })}
                      value={keyDraft}
                      onChange={(e) => setKeyDraft(e.target.value)}
                      onKeyDown={(e) => e.key === 'Escape' && (e.stopPropagation(), setKeyFor(null))}
                    />
                    <button type="button" className="btn btn-secondary" onClick={() => setKeyFor(null)}>
                      {t('translate.cancel')}
                    </button>
                    <button type="submit" className="btn btn-primary" disabled={!keyDraft.trim()}>
                      {t('settings.ai.saveKey')}
                    </button>
                  </form>
                )}
              </div>
            ))}
          </div>
          <p className="group-note">{t('settings.ai.keyNote', { store: keyStore })}</p>

          {/* ---------------------------------------------------------- recording */}
          <h2 className="group-title">{t('settings.recording')}</h2>
          <div className="group">
            <div className="item">
              <div className="item-main">
                <div className="item-title">{t('settings.microphone')}</div>
              </div>
              <Select
                label={t('settings.microphone')}
                value={settings.inputDevice ?? devices.find((d) => d.isDefault)?.id ?? ''}
                onChange={(v) => update({ inputDevice: v })}
                options={devices.map((d) => ({ value: d.id, label: d.name }))}
              />
            </div>
            <div className="item">
              <div className="item-main">
                <div className="item-title">{t('settings.systemAudio')}</div>
                <div className="item-sub">{t('settings.systemAudioNote')}</div>
              </div>
              <Switch label={t('settings.systemAudio')} checked={settings.captureSystemAudio} onChange={(v) => update({ captureSystemAudio: v })} />
            </div>
            <div className="item">
              <div className="item-main">
                <div className="item-title">{t('settings.shortcut')}</div>
                {shortcutError && (
                  <div className="item-sub" style={{ color: 'var(--red-text)' }} role="alert">
                    {t('settings.shortcut.unavailable')}
                  </div>
                )}
              </div>
              {capturing ? <span className="item-trail">{t('settings.shortcut.press')}</span> : <Keycaps accel={settings.shortcut} platform={info.platform} />}
              <button type="button" className="btn btn-secondary" onClick={() => setCapturing((c) => !c)} aria-pressed={capturing}>
                {t('settings.shortcut.change')}
              </button>
            </div>
          </div>

          {/* ---------------------------------------------------------- general */}
          <h2 className="group-title">{t('settings.general')}</h2>
          <div className="group">
            <div className="item">
              <div className="item-main">
                <div className="item-title">{t('settings.uiLanguage')}</div>
              </div>
              <Select
                label={t('settings.uiLanguage')}
                value={settings.uiLanguage}
                onChange={(v) => update({ uiLanguage: v })}
                options={[{ value: 'system', label: t('settings.uiLanguage.system') }, ...UI_LANGUAGES.filter((l) => DICTIONARIES[l]).map((l) => ({ value: l, label: NATIVE_NAMES[l] }))]}
              />
            </div>
            <div className="item">
              <div className="item-main">
                <div className="item-title">{t('settings.storage')}</div>
                <div className="item-sub selectable" style={{ wordBreak: 'break-all' }}>
                  {settings.storageDir ?? info.dataDir}
                </div>
              </div>
              <button type="button" className="btn btn-plain" onClick={() => api.revealPath(settings.storageDir ?? info.dataDir)}>
                {t('settings.storage.show')}
              </button>
              <button
                type="button"
                className="btn btn-secondary"
                onClick={async () => {
                  const dir = await api.pickFolder();
                  if (dir) void update({ storageDir: dir });
                }}
              >
                {t('settings.storage.change')}
              </button>
            </div>
          </div>
          {/* ---------------------------------------------------------- Claude (MCP) */}
          {mcp && (
            <>
              <h2 className="group-title">{t('settings.claude')}</h2>
              <div className="group">
                <div className="item">
                  <div className="item-main">
                    <div className="item-title">{t('settings.claude.server')}</div>
                    <div className="item-sub selectable" style={{ wordBreak: 'break-all' }}>
                      {mcp.path}
                    </div>
                    {!mcp.found && <div className="item-sub">{t('settings.claude.missing')}</div>}
                  </div>
                </div>
                {(
                  [
                    ['desktop', t('settings.claude.desktop'), mcp.desktopConfig],
                    ['code', t('settings.claude.code'), mcp.claudeCodeCommand],
                  ] as const
                ).map(([id, label, text]) => (
                  <div className="item" key={id} style={{ alignItems: 'flex-start' }}>
                    <div className="item-main" style={{ minWidth: 0 }}>
                      <div className="item-title">{label}</div>
                      <pre className="item-sub selectable" style={{ whiteSpace: 'pre-wrap', wordBreak: 'break-all', margin: '6px 0 0', fontFamily: 'ui-monospace, Consolas, monospace', fontSize: 12 }}>
                        {text}
                      </pre>
                    </div>
                    <button
                      type="button"
                      className="btn btn-secondary"
                      onClick={() => {
                        void navigator.clipboard.writeText(text).then(() => {
                          setCopied(id);
                          window.setTimeout(() => setCopied(null), 1600);
                        });
                      }}
                    >
                      {copied === id ? t('settings.claude.copied') : t('settings.claude.copy')}
                    </button>
                  </div>
                ))}
              </div>
              <p className="group-note">{t('settings.claude.note')}</p>
            </>
          )}

          <p className="group-note" style={{ textAlign: 'center', marginTop: 22 }}>
            {t('settings.version', { version: info.version })}
          </p>
        </div>
      </div>
    </div>
  );
}

function formatSize(mb: number, lang: string): string {
  const n = (v: number, d: number) => v.toLocaleString(lang, { maximumFractionDigits: d });
  return mb >= 1000 ? `${n(mb / 1024, 1)} GB` : `${n(mb, 0)} MB`;
}
