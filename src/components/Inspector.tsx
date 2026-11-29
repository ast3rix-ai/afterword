import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ArrowUp, Check, ChevronRight, Copy, Languages, ListChecks, Mail, MessageSquareText, Pause, Play, Square } from 'lucide-react';
import type { ChatMessage, Meeting } from '../types.ts';
import type { ChatToken, ProviderInfo } from '../lib/appTypes.ts';
import { api } from '../lib/api.ts';
import { useApp } from '../lib/context.tsx';
import { clock } from '../lib/format.ts';
import { parseBlocks } from '../lib/markdown.ts';
import { groupTurns, segmentAt, speakerIndex, speakerName } from '../lib/speakers.ts';
import { ICON, Select } from './ui.tsx';

export type Panel = 'transcript' | 'ask';

export function Inspector(props: {
  meeting: Meeting;
  panel: Panel;
  onRenameSpeaker(id: string, name: string): void;
  onTranslate(): void;
}) {
  const { t } = useApp();
  return (
    <aside className="inspector" aria-label={props.panel === 'ask' ? t('chat.title') : t('transcript.title')}>
      {props.panel === 'transcript' ? <Transcript meeting={props.meeting} onRename={props.onRenameSpeaker} /> : <Chat meeting={props.meeting} onTranslate={props.onTranslate} />}
    </aside>
  );
}

// ------------------------------------------------------------------ transcript + player

function usePlayer(src: string | null, duration: number) {
  const audio = useRef<HTMLAudioElement | null>(null);
  const [time, setTime] = useState(0);
  const [playing, setPlaying] = useState(false);

  useEffect(() => {
    if (!src) return;
    const a = new Audio(src);
    a.preload = 'metadata';
    a.ontimeupdate = () => setTime(a.currentTime);
    a.onplay = () => setPlaying(true);
    a.onpause = () => setPlaying(false);
    a.onended = () => setPlaying(false);
    audio.current = a;
    return () => {
      a.pause();
      audio.current = null;
    };
  }, [src]);

  // Without an audio file (browser preview) the clock still runs, silently.
  useEffect(() => {
    if (src || !playing) return;
    let last = performance.now();
    let raf = 0;
    const tick = (now: number) => {
      const dt = (now - last) / 1000;
      last = now;
      setTime((x) => {
        const nx = x + dt;
        if (nx >= duration) {
          setPlaying(false);
          return duration;
        }
        return nx;
      });
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [src, playing, duration]);

  const seek = useCallback((t: number, play = true) => {
    setTime(t);
    const a = audio.current;
    if (a) {
      a.currentTime = t;
      if (play) void a.play();
    } else if (play) setPlaying(true);
  }, []);

  const toggle = useCallback(() => {
    const a = audio.current;
    if (a) {
      if (a.paused) void a.play();
      else a.pause();
    } else setPlaying((p) => !p);
  }, []);

  return { time, playing, seek, toggle };
}

function Transcript({ meeting, onRename }: { meeting: Meeting; onRename(id: string, name: string): void }) {
  const { t } = useApp();
  const tr = meeting.transcript;
  const duration = tr?.durationSec ?? 0;
  const player = usePlayer(api.audioSrc(meeting.audioPath), duration);
  const turns = useMemo(() => groupTurns(tr?.segments ?? []), [tr]);
  const current = tr ? segmentAt(tr.segments, player.time) : undefined;
  const currentId = player.time > 0 ? current?.id : undefined;
  const [editing, setEditing] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!player.playing || !currentId) return;
    listRef.current?.querySelector(`[data-seg="${currentId}"]`)?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  }, [currentId, player.playing]);

  if (!tr) return <p className="transcript-hint" style={{ padding: 20 }}>{t('transcript.empty')}</p>;

  return (
    <>
      <div className="transcript selectable" ref={listRef} lang={tr.language}>
        <p className="transcript-hint">{t('transcript.renameHint')}</p>
        {turns.map((turn, i) => {
          const idx = speakerIndex(tr, turn.speaker);
          const name = speakerName(tr, turn.speaker);
          const key = `${turn.speaker}-${i}`;
          return (
            <div className={`turn spk-${idx}`} key={key}>
              <div className="turn-head">
                {editing === key ? (
                  <input
                    className="spk-input"
                    aria-label={t('transcript.renameSpeaker')}
                    defaultValue={name}
                    autoFocus
                    onFocus={(e) => e.currentTarget.select()}
                    onBlur={(e) => {
                      setEditing(null);
                      onRename(turn.speaker, e.currentTarget.value);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') e.currentTarget.blur();
                      if (e.key === 'Escape') {
                        e.currentTarget.value = name;
                        e.currentTarget.blur();
                      }
                    }}
                  />
                ) : (
                  <button type="button" className="spk-name" title={t('transcript.renameSpeaker')} onClick={() => setEditing(key)}>
                    {name}
                  </button>
                )}
                <span className="ts">{clock(turn.start)}</span>
              </div>
              {turn.segments.map((s) => (
                <button type="button" key={s.id} data-seg={s.id} className={`line${s.id === currentId ? ' is-current' : ''}`} onClick={() => player.seek(s.start)}>
                  {s.text}
                </button>
              ))}
            </div>
          );
        })}
      </div>
      <div className="player">
        <button type="button" className="play-btn" aria-label={player.playing ? t('transcript.pause') : t('transcript.play')} onClick={player.toggle}>
          {player.playing ? <Pause size={15} fill="currentColor" strokeWidth={0} /> : <Play size={15} fill="currentColor" strokeWidth={0} style={{ marginLeft: 2 }} />}
        </button>
        <span className="ts">{clock(player.time)}</span>
        <input
          type="range"
          className="scrub"
          min={0}
          max={duration || 1}
          step={0.1}
          value={player.time}
          aria-label={t('transcript.seek')}
          aria-valuetext={clock(player.time)}
          style={{ ['--p' as string]: `${duration ? (player.time / duration) * 100 : 0}%` }}
          onChange={(e) => player.seek(Number(e.target.value), player.playing)}
        />
        <span className="ts">{clock(duration)}</span>
      </div>
    </>
  );
}

// ------------------------------------------------------------------ chat

interface ModelChoice { value: string; label: string; group?: string }

function useModelChoices(): [ModelChoice[], string, (v: string) => void] {
  const { t, settings } = useApp();
  const [providers, setProviders] = useState<ProviderInfo[]>([]);
  const [value, setValue] = useState(`${settings.provider}|${settings.model ?? ''}`);
  useEffect(() => {
    api.listProviders().then(setProviders).catch(() => setProviders([]));
  }, []);
  const choices: ModelChoice[] = [];
  for (const p of providers) {
    if (!p.available) continue;
    for (const m of p.models) choices.push({ value: `${p.id}|${m}`, label: p.local ? `${m}` : `${p.name} · ${m}`, group: p.local ? t('chat.local') : p.name });
  }
  const resolved = choices.some((c) => c.value === value) ? value : (choices[0]?.value ?? '');
  return [choices, resolved, setValue];
}

function Chat({ meeting, onTranslate }: { meeting: Meeting; onTranslate(): void }) {
  const { t, toast } = useApp();
  const [messages, setMessages] = useState<ChatMessage[]>(meeting.chat);
  const [draft, setDraft] = useState('');
  const [streaming, setStreaming] = useState<string | null>(null);
  const [error, setError] = useState(false);
  const [choices, model, setModel] = useModelChoices();
  const scrollRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const busy = streaming !== null;

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight });
  }, [messages, streaming]);

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(140, el.scrollHeight)}px`;
  }, [draft]);

  const send = async (question: string) => {
    const q = question.trim();
    if (!q || busy) return;
    const [provider, m] = model.split('|');
    setDraft('');
    setError(false);
    setMessages((ms) => [...ms, { role: 'user', content: q, at: new Date().toISOString() }]);
    setStreaming('');
    const off = await api.listen<ChatToken>('recap://chat', (p) => {
      if (p.meetingId === meeting.id) setStreaming((s) => (s ?? '') + p.token);
    });
    try {
      const reply = await api.chatSend(meeting.id, q, provider || undefined, m || undefined);
      setMessages((ms) => [...ms, reply]);
    } catch {
      setError(true);
    } finally {
      off();
      setStreaming(null);
    }
  };

  const copy = async (text: string) => {
    await navigator.clipboard.writeText(text).catch(() => {});
    toast(t('chat.copied'));
  };

  return (
    <div className="chat">
      <div className="chat-scroll selectable" ref={scrollRef} aria-live="polite">
        {messages.length === 0 && !busy ? (
          <div className="chat-empty">
            <div className="chat-empty-art" aria-hidden>
              <MessageSquareText size={24} strokeWidth={1.6} />
            </div>
            <h3>{t('chat.title')}</h3>
            <p>{t('chat.subtitle')}</p>
            <div className="quick">
              <button type="button" onClick={() => send(t('chat.quick.emailPrompt'))} disabled={!choices.length}>
                <Mail {...ICON} aria-hidden />
                <span>{t('chat.quick.email')}</span>
                <ChevronRight size={14} aria-hidden />
              </button>
              <button type="button" onClick={() => send(t('chat.quick.tasksPrompt'))} disabled={!choices.length}>
                <ListChecks {...ICON} aria-hidden />
                <span>{t('chat.quick.tasks')}</span>
                <ChevronRight size={14} aria-hidden />
              </button>
              <button type="button" onClick={onTranslate}>
                <Languages {...ICON} aria-hidden />
                <span>{t('chat.quick.translate')}</span>
                <ChevronRight size={14} aria-hidden />
              </button>
            </div>
          </div>
        ) : (
          messages.map((m, i) =>
            m.role === 'user' ? (
              <div className="msg-user" key={i}>
                {m.content}
              </div>
            ) : (
              <div className="msg-ai" key={i}>
                <Rich text={m.content} />
                <div className="msg-actions">
                  <button type="button" className="icon-btn" aria-label={t('chat.copy')} onClick={() => copy(m.content)}>
                    <Copy size={14} strokeWidth={1.75} />
                  </button>
                </div>
              </div>
            ),
          )
        )}
        {busy && (
          <div className="msg-ai">
            {streaming ? <Rich text={streaming} caret /> : <span className="caret" aria-hidden />}
          </div>
        )}
        {error && <p className="chat-error">{t('chat.error')}</p>}
        {!choices.length && <p className="chat-error" style={{ color: 'var(--text-3)' }}>{t('chat.noModel')}</p>}
      </div>
      <form
        className="composer"
        onSubmit={(e) => {
          e.preventDefault();
          void send(draft);
        }}
      >
        <textarea
          ref={inputRef}
          rows={1}
          value={draft}
          placeholder={t('chat.placeholder')}
          aria-label={t('chat.placeholder')}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void send(draft);
            }
          }}
        />
        <div className="composer-row">
          {choices.length > 0 ? <Select ghost label={t('chat.model')} value={model} onChange={setModel} options={choices} /> : <span />}
          {busy ? (
            <button type="button" className="send-btn" aria-label={t('chat.stop')} onClick={() => api.chatCancel(meeting.id)}>
              <Square size={10} fill="currentColor" strokeWidth={0} />
            </button>
          ) : (
            <button type="submit" className="send-btn" aria-label={t('chat.send')} disabled={!draft.trim() || !choices.length}>
              <ArrowUp size={16} strokeWidth={2.4} />
            </button>
          )}
        </div>
      </form>
    </div>
  );
}

/** Chat answers: paragraphs, lists, checkboxes and **bold**, nothing else. */
function Rich({ text, caret }: { text: string; caret?: boolean }) {
  const blocks = parseBlocks(text);
  const inline = (s: string) =>
    s.split(/(\*\*[^*]+\*\*)/g).map((part, i) => (part.startsWith('**') && part.endsWith('**') ? <strong key={i}>{part.slice(2, -2)}</strong> : part));
  return (
    <>
      {blocks.map((b, i) => {
        const last = i === blocks.length - 1;
        if (b.kind === 'p')
          return (
            <p key={i}>
              {inline(b.text)}
              {caret && last && <span className="caret" aria-hidden />}
            </p>
          );
        const Tag = b.kind;
        return (
          <Tag key={i}>
            {b.items.map((it, j) => (
              <li key={j} className={it.check !== undefined ? 'is-check' : undefined}>
                {it.check !== undefined && (it.check ? <Check size={14} strokeWidth={2.2} aria-hidden /> : <Square size={14} strokeWidth={1.8} aria-hidden />)}
                {inline(it.text)}
                {caret && last && j === b.items.length - 1 && <span className="caret" aria-hidden />}
              </li>
            ))}
          </Tag>
        );
      })}
    </>
  );
}
