import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { clock, etaText, initials, isOverdue, minutes, overallProgress, shortDate } from './format.ts';
import { notesToHtml, notesToMarkdown, parseBlocks } from './markdown.ts';
import { groupTurns, renameSpeaker, segmentAt, speakerIndex, speakerName } from './speakers.ts';
import { eventToAccelerator, keyCaps } from './shortcut.ts';
import { makeT } from '../i18n/index.ts';
import type { Meeting } from '../types.ts';

const load = (name: string): Meeting => JSON.parse(readFileSync(new URL(`./fixtures/${name}`, import.meta.url), 'utf8'));
const H = { summary: 'Summary', keyPoints: 'Key points', decisions: 'Decisions', actionItems: 'Action items', openQuestions: 'Open questions', participants: 'Participants' };

test('clock formats playback times', () => {
  assert.equal(clock(7), '0:07');
  assert.equal(clock(245), '4:05');
  assert.equal(clock(3729), '1:02:09');
  assert.equal(clock(-3), '0:00');
  assert.equal(minutes(20), 1);
  assert.equal(minutes(2472), 41);
});

test('eta text never invents a time', () => {
  const t = makeT('en');
  assert.equal(etaText(null, t), 'Estimating time…');
  assert.equal(etaText(5, t), 'Almost done');
  assert.equal(etaText(40, t), 'Less than a minute left');
  assert.equal(etaText(150, t), 'About 3 minutes left');
  assert.equal(etaText(70, makeT('sk')), 'Zostáva asi 1 minúta');
});

test('overall progress is monotonic across stages', () => {
  assert.equal(overallProgress('transcribing', 0), 0);
  assert.ok(Math.abs(overallProgress('transcribing', 1) - 0.7) < 1e-9);
  assert.ok(overallProgress('diarizing', 0.5) > overallProgress('transcribing', 1));
  assert.ok(Math.abs(overallProgress('writing-notes', 1) - 1) < 1e-9);
});

test('relative dates', () => {
  const now = new Date(2026, 10, 29, 18, 0);
  assert.match(shortDate(new Date(2026, 10, 29, 14, 30).toISOString(), 'en', now), /^Today, 14:30$/);
  assert.match(shortDate(new Date(2026, 10, 28, 9, 5).toISOString(), 'en', now), /^Yesterday, 09:05$/);
  assert.match(shortDate(new Date(2026, 10, 28, 9, 5).toISOString(), 'sk', now), /^Včera, 0?9:05$/);
  assert.ok(isOverdue('2026-11-28', now));
  assert.ok(!isOverdue('2026-11-29', now));
});

test('initials', () => {
  assert.equal(initials('Priya Shah'), 'PS');
  assert.equal(initials('Tomáš'), 'T');
  assert.equal(initials('Speaker 3'), '3');
});

test('markdown export has checkboxes and owners', () => {
  const m = load('meeting-sk.json');
  const md = notesToMarkdown(m.notes!, H);
  assert.ok(md.startsWith('# Spustenie aplikácie Fitko\n'));
  assert.ok(md.includes('- [x] Poslať finálne texty pre onboarding — Speaker 3, 2026-11-28'));
  assert.ok(md.includes('- [ ] Získať aspoň 30 beta testerov z komunity na Instagrame — Martina'));
  assert.ok(md.endsWith('\n') && !md.endsWith('\n\n'));
  const html = notesToHtml({ ...m.notes!, title: 'A <b> & "c"' }, H);
  assert.ok(html.includes('<h1>A &lt;b&gt; &amp; &quot;c&quot;</h1>'));
});

test('rename speaker updates transcript, participants and owners', () => {
  const m = load('meeting-sk.json');
  const r = renameSpeaker(m, 'S3', 'Petra');
  assert.equal(r.transcript!.speakers.S3, 'Petra');
  assert.ok(r.notes!.participants.includes('Petra') && !r.notes!.participants.includes('Speaker 3'));
  assert.equal(r.notes!.actionItems.filter((a) => a.owner === 'Petra').length, 2);
  assert.equal(m.transcript!.speakers.S3, 'Speaker 3', 'input not mutated');
  assert.equal(renameSpeaker(m, 'S3', '   '), m);
});

test('turns, colours and playback lookup', () => {
  const t = load('meeting-en.json').transcript!;
  assert.equal(speakerIndex(t, 'S1'), 0);
  assert.equal(speakerIndex(t, 'S3'), 1, 'colours follow first appearance');
  assert.equal(speakerName({ ...t, speakers: {} }, 'S2'), 'Speaker 2');
  assert.equal(groupTurns(t.segments).length, t.segments.length);
  assert.equal(segmentAt(t.segments, 0)?.id, undefined);
  assert.equal(segmentAt(t.segments, 50)?.id, 's3');
  assert.equal(segmentAt(t.segments, 10_000)?.id, 's14');
});

test('chat markdown blocks', () => {
  const b = parseBlocks('Hi all,\n\nNext steps:\n- [ ] One — A\n- [x] Two\n\n1. a\n2. b');
  assert.equal(b[0].kind, 'p');
  assert.equal(b[1].kind, 'p');
  assert.deepEqual(b[2], { kind: 'ul', items: [{ text: 'One — A', check: false }, { text: 'Two', check: true }] });
  assert.equal(b[3].kind, 'ol');
});

test('shortcut caps and capture', () => {
  assert.deepEqual(keyCaps('CommandOrControl+Shift+R', 'windows'), ['Ctrl', 'Shift', 'R']);
  assert.deepEqual(keyCaps('CommandOrControl+Shift+R', 'macos'), ['⌘', '⇧', 'R']);
  const ev = { key: 'r', code: 'KeyR', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false };
  assert.equal(eventToAccelerator(ev, 'windows'), 'CommandOrControl+Shift+R');
  assert.equal(eventToAccelerator({ ...ev, ctrlKey: false, shiftKey: false }, 'windows'), null);
  assert.equal(eventToAccelerator({ ...ev, code: 'ShiftLeft' }, 'windows'), null);
  assert.equal(eventToAccelerator({ ...ev, ctrlKey: false, shiftKey: false, code: 'F9' }, 'windows'), 'F9');
});
