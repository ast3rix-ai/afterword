// Speaker colours, renaming and transcript grouping. Pure, unit-tested.
import type { Meeting, Segment, Transcript } from '../types.ts';

/** Six hues tuned for both themes (CSS vars --spk-0..5); assigned by first appearance. */
export const SPEAKER_HUES = 6;

export function speakerOrder(t: Transcript): string[] {
  const seen: string[] = [];
  for (const s of t.segments) if (!seen.includes(s.speaker)) seen.push(s.speaker);
  for (const id of Object.keys(t.speakers)) if (!seen.includes(id)) seen.push(id);
  return seen;
}

export function speakerIndex(t: Transcript, id: string): number {
  const i = speakerOrder(t).indexOf(id);
  return (i < 0 ? 0 : i) % SPEAKER_HUES;
}

export function speakerName(t: Transcript, id: string): string {
  return t.speakers[id] || id.replace(/^S(\d+)$/, 'Speaker $1');
}

/** Colour index for a participant / owner name as written in the notes. */
export function indexForName(t: Transcript | undefined, name: string): number | null {
  if (!t) return null;
  const id = Object.keys(t.speakers).find((k) => t.speakers[k] === name);
  return id ? speakerIndex(t, id) : null;
}

/**
 * Rename a speaker everywhere: transcript label, notes participants and action item owners
 * that used the old name. Returns a new meeting; the input is not mutated.
 */
export function renameSpeaker(m: Meeting, id: string, name: string): Meeting {
  const t = m.transcript;
  const next = name.trim();
  if (!t || !next) return m;
  const old = speakerName(t, id);
  if (old === next) return m;
  const out: Meeting = { ...m, transcript: { ...t, speakers: { ...t.speakers, [id]: next } } };
  if (m.notes) {
    out.notes = {
      ...m.notes,
      participants: m.notes.participants.map((p) => (p === old ? next : p)),
      actionItems: m.notes.actionItems.map((a) => (a.owner === old ? { ...a, owner: next } : a)),
    };
  }
  return out;
}

export interface Turn { speaker: string; start: number; segments: Segment[] }

/** Consecutive segments of one speaker become one turn (one name header). */
export function groupTurns(segments: Segment[]): Turn[] {
  const turns: Turn[] = [];
  for (const s of segments) {
    const last = turns[turns.length - 1];
    if (last && last.speaker === s.speaker) last.segments.push(s);
    else turns.push({ speaker: s.speaker, start: s.start, segments: [s] });
  }
  return turns;
}

/** The segment playing at time t (or the last one that started before it). */
export function segmentAt(segments: Segment[], time: number): Segment | undefined {
  let lo = 0;
  let hi = segments.length - 1;
  let found: Segment | undefined;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (segments[mid].start <= time) {
      found = segments[mid];
      lo = mid + 1;
    } else hi = mid - 1;
  }
  return found;
}
