// Pure formatting helpers (dates, durations, ETA). No DOM, no React: unit-tested.
import type { Lang, T } from '../i18n/index.ts';

const locales: Record<Lang, string> = { en: 'en-GB', sk: 'sk-SK', cs: 'cs-CZ', de: 'de-DE' };
export const localeOf = (lang: Lang) => locales[lang];

/** 0:07, 4:05, 1:02:09 — playback and transcript timestamps. */
export function clock(sec: number): string {
  const s = Math.max(0, Math.floor(sec));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  const mm = h ? String(m).padStart(2, '0') : String(m);
  return `${h ? `${h}:` : ''}${mm}:${String(r).padStart(2, '0')}`;
}

/** Whole minutes for "41 min", never 0 for a real recording. */
export const minutes = (sec: number) => Math.max(1, Math.round(sec / 60));

function parseDay(iso: string): Date {
  // Bare dates are calendar days, not UTC midnights: keep them on the same day everywhere.
  return /^\d{4}-\d{2}-\d{2}$/.test(iso) ? new Date(`${iso}T12:00:00`) : new Date(iso);
}

/** "Thursday 27 November 2026" — the notes header. */
export function longDate(iso: string, lang: Lang): string {
  const d = parseDay(iso);
  if (isNaN(d.getTime())) return iso;
  const s = d.toLocaleDateString(localeOf(lang), { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' });
  return s[0].toLocaleUpperCase() + s.slice(1);
}

/** Recent list: "Today, 14:30", "Yesterday", "Thu 27 Nov", "27 Nov 2025". */
export function shortDate(iso: string, lang: Lang, now = new Date()): string {
  const d = parseDay(iso);
  if (isNaN(d.getTime())) return iso;
  const loc = localeOf(lang);
  const startOf = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((startOf(now) - startOf(d)) / 86_400_000);
  const rtf = new Intl.RelativeTimeFormat(loc, { numeric: 'auto' });
  const time = d.toLocaleTimeString(loc, { hour: '2-digit', minute: '2-digit' });
  if (days === 0 || days === 1) {
    const word = rtf.format(-days, 'day');
    return `${word[0].toLocaleUpperCase()}${word.slice(1)}, ${time}`;
  }
  if (days > 1 && days < 7) return d.toLocaleDateString(loc, { weekday: 'short', day: 'numeric', month: 'short' });
  if (d.getFullYear() === now.getFullYear()) return d.toLocaleDateString(loc, { day: 'numeric', month: 'short' });
  return d.toLocaleDateString(loc, { day: 'numeric', month: 'short', year: 'numeric' });
}

/** Names an untitled live recording: "29 Nov, 23:22". */
export function dayTime(iso: string, lang: Lang): string {
  const d = parseDay(iso);
  if (isNaN(d.getTime())) return iso;
  return d.toLocaleString(localeOf(lang), { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

/** Action item chip: "Mon 2 Dec". */
export function dueDate(iso: string, lang: Lang): string {
  const d = parseDay(iso);
  if (isNaN(d.getTime())) return iso;
  return d.toLocaleDateString(localeOf(lang), { weekday: 'short', day: 'numeric', month: 'short' });
}

export function isOverdue(iso: string, now = new Date()): boolean {
  const d = parseDay(iso);
  if (isNaN(d.getTime())) return false;
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1).getTime() <= now.getTime();
}

/** Honest remaining-time line: nothing invented before the backend has an estimate. */
export function etaText(etaSec: number | null | undefined, t: T): string {
  if (etaSec == null) return t('processing.estimating');
  if (etaSec <= 8) return t('processing.almostDone');
  if (etaSec < 60) return t('processing.lessThanMinute');
  return t('processing.minutesLeft', { count: Math.round(etaSec / 60) });
}

/** Overall 0..1 progress from a stage and its fraction (weights roughly match real run time). */
export const STAGES = ['transcribing', 'diarizing', 'writing-notes'] as const;
const WEIGHTS = { transcribing: 0.7, diarizing: 0.15, 'writing-notes': 0.15 } as const;
export function overallProgress(stage: (typeof STAGES)[number], fraction: number): number {
  let done = 0;
  for (const s of STAGES) {
    if (s === stage) return Math.min(1, done + WEIGHTS[s] * Math.min(1, Math.max(0, fraction)));
    done += WEIGHTS[s];
  }
  return 1;
}

/** Name of a language code in the UI language ("sk" → "Slovak" / "slovenčina"). */
export function languageName(code: string, t: T): string {
  const key = `lang.${code.split(/[-_]/)[0]}`;
  const out = t(key as Parameters<T>[0]);
  return out === key ? code : out;
}

export function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (!parts.length) return '?';
  const digits = name.match(/\d+$/);
  if (digits && parts.length === 2 && /^\D+$/.test(parts[0])) return digits[0];
  return (parts[0][0] + (parts.length > 1 ? parts[parts.length - 1][0] : '')).toUpperCase();
}

export function fileName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}
